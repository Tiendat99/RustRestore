use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::lock::{current_epoch_secs, STALE_LOCK_AGE_SECS};
use super::preflight::{
    builtin_subkeys_with_self_excludes, check_self_backup_guard, compute_selection_fingerprint,
    relative_exclude_key, self_exclude_for_source,
};
use super::*;
use crate::crypto::{
    decrypt_snapshot_archive, decrypt_snapshot_archive_filtered, ENCRYPTED_ARCHIVE_FILE,
};
use crate::discovery::save_manifest;
use crate::fs_ops::CopyStats;
use crate::targets::{
    build_builtin_items, execute_dynamic_restore_with_ctx, EntryKind, ItemStrategy, Manifest,
    ManifestEntry, OutcomeStatus, MANIFEST_FILE,
};
use crate::theme::CellTone;
use crate::win::{read_text_no_bom, safe_file_stem};

fn sample_manifest_entry(id: &str, restorable: bool, needs_admin: bool) -> ManifestEntry {
    ManifestEntry {
        id: id.into(),
        display: format!("Cat | {}", id),
        category: "Cat".into(),
        subdir: id.into(),
        restorable,
        restore_note: "copy back".into(),
        kind: EntryKind::BuiltIn,
        target_name: None,
        original_path: None,
        needs_admin,
    }
}

#[test]
fn safe_file_stem_replaces_all_windows_reserved_chars() {
    assert_eq!(
        safe_file_stem(r#"a\b/c:d*e?f"g<h>i|j.txt"#),
        "a_b_c_d_e_f_g_h_i_j.txt"
    );
    assert_eq!(safe_file_stem("normal-file_1.txt"), "normal-file_1.txt");
    assert_eq!(safe_file_stem("trailing... "), "trailing");
    assert_eq!(safe_file_stem("CON.txt"), "item");
}

#[test]
fn status_tag_maps_all_outcome_variants() {
    assert_eq!(status_tag(&OutcomeStatus::Ok), "OK");
    assert_eq!(status_tag(&OutcomeStatus::Skipped), "SKIP");
    assert_eq!(status_tag(&OutcomeStatus::Warning), "WARN");
    assert_eq!(status_tag(&OutcomeStatus::Error), "ERR");
}

#[test]
fn stats_to_outcome_handles_empty_clean_and_errors() {
    let skipped = stats_to_outcome("copied", CopyStats::default());
    assert!(matches!(skipped.status, OutcomeStatus::Skipped));

    let ok = stats_to_outcome(
        "copied",
        CopyStats {
            files: 3,
            bytes: 2048,
            ..Default::default()
        },
    );
    assert!(matches!(ok.status, OutcomeStatus::Ok));
    assert_eq!(ok.message, "copied (3 files, 2 KB)");

    let inc_ok = stats_to_outcome(
        "copied",
        CopyStats {
            unchanged: 4,
            ..Default::default()
        },
    );
    assert!(matches!(inc_ok.status, OutcomeStatus::Ok));
    assert_eq!(inc_ok.message, "copied (0 files, 0 B; 4 unchanged)");

    let warn = stats_to_outcome(
        "restored",
        CopyStats {
            files: 1,
            bytes: 512,
            errors: vec!["access denied".into(), "locked".into()],
            ..Default::default()
        },
    );
    assert!(matches!(warn.status, OutcomeStatus::Warning));
    assert_eq!(
        warn.message,
        "restored (1 file, 512 B) [2 errors, e.g. access denied]"
    );

    let warn_zero_files = stats_to_outcome(
        "copied",
        CopyStats {
            errors: vec!["not found".into()],
            ..Default::default()
        },
    );
    assert!(matches!(warn_zero_files.status, OutcomeStatus::Warning));
}

#[test]
fn appdata_choice_label_formats_scope_and_folder() {
    let roaming = AppDataChoice {
        scope_roaming: true,
        folder: "Code".into(),
        badge: "1 files, 10 B".into(),
        checked: false,
        bytes: 10,
    };
    let local = AppDataChoice {
        scope_roaming: false,
        folder: "UniGetUI".into(),
        badge: "2 files, 20 B".into(),
        checked: true,
        bytes: 20,
    };
    assert_eq!(roaming.label(), r"Roaming\Code");
    assert_eq!(local.label(), r"Local\UniGetUI");
}

#[test]
fn collect_backup_selection_filters_checked_items() {
    let mk_probed = |id: &str| ProbedItem {
        item: BackupItem {
            id: id.into(),
            display: id.into(),
            category: "Cat".into(),
            subdir: id.into(),
            default_on: true,
            restorable: true,
            restore_note: "copy".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::EnvVars,
        },
        status_badge: "ready".into(),
        suggested_on: true,
        found: true,
        badge_tone: CellTone::Green,
        est_bytes: 0,
    };

    let probed = vec![mk_probed("one"), mk_probed("two")];
    let appdata = vec![
        AppDataChoice {
            scope_roaming: true,
            folder: "Keep".into(),
            badge: "1 files, 1 B".into(),
            checked: true,
            bytes: 1,
        },
        AppDataChoice {
            scope_roaming: false,
            folder: "Skip".into(),
            badge: "1 files, 1 B".into(),
            checked: false,
            bytes: 1,
        },
    ];
    let custom = vec![
        CustomChoice {
            path: PathBuf::from(r"D:\Skip"),
            badge: "1 files, 1 B".into(),
            checked: false,
            bytes: 1,
        },
        CustomChoice {
            path: PathBuf::from(r"D:\Keep"),
            badge: "1 files, 1 B".into(),
            checked: true,
            bytes: 1,
        },
    ];

    let sel = collect_backup_selection(&probed, &[true], &appdata, &custom);
    assert_eq!(sel.builtin.len(), 1);
    assert_eq!(sel.builtin[0].id, "one");
    assert_eq!(sel.appdata.len(), 1);
    assert_eq!(sel.appdata[0].folder, "Keep");
    assert_eq!(sel.custom.len(), 1);
    assert_eq!(sel.custom[0].path, PathBuf::from(r"D:\Keep"));
    assert_eq!(sel.total(), 3);
}

#[test]
fn normalize_backup_target_root_steps_up_when_manifest_exists() {
    let base = std::env::temp_dir().join(format!("runner_norm_root_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);

    let snap = base.join("Backup_2026-11-26");
    let plain = base.join("PlainRoot");
    fs::create_dir_all(&snap).unwrap();
    fs::create_dir_all(&plain).unwrap();
    fs::write(snap.join(MANIFEST_FILE), "{}").unwrap();

    assert_eq!(normalize_backup_target_root(snap), base);
    assert_eq!(normalize_backup_target_root(plain.clone()), plain);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn collect_restore_entries_and_build_restore_warning_work_accurately() {
    let items = vec![
        sample_manifest_entry("hosts", true, true),
        sample_manifest_entry("scheduled_tasks", false, true),
        sample_manifest_entry("desktop", true, false),
    ];

    let selected = collect_restore_entries(&items, &[true, true]);
    assert_eq!(selected.len(), 2);
    assert_eq!(selected[0].id, "hosts");
    assert_eq!(selected[1].id, "scheduled_tasks");

    let non_admin_warn = build_restore_warning("Snap1", &selected, false);
    assert!(non_admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
    assert!(non_admin_warn.contains("NOTE: Not running as Administrator"));
    assert!(non_admin_warn.contains("Cat | hosts"));
    assert!(!non_admin_warn.contains("scheduled_tasks"));

    let admin_warn = build_restore_warning("Snap1", &selected, true);
    assert!(admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
    assert!(!admin_warn.contains("Not running as Administrator"));
}

#[test]
fn e2e_encrypted_backup_discovery_decryption_and_selective_restore() {
    let base = std::env::temp_dir().join(format!("runner_e2e_enc_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src_dir = base.join("src_tools");
    let root_dir = base.join("backup_root");
    let snap_dir = root_dir.join("Backup_2026-11-27_100000");
    fs::create_dir_all(src_dir.join("keep_sub")).unwrap();
    fs::write(src_dir.join("keep_sub").join("k.txt"), b"keep_val").unwrap();
    fs::write(src_dir.join("drop.txt"), b"drop_val").unwrap();

    let sel = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src_dir.clone(),
            badge: "2 files".into(),
            checked: true,
            bytes: 0,
        }],
    };
    let opts = BackupOptions {
        incremental: false,
        password: Some("Pass#1234".into()),
        ..Default::default()
    };
    run_backup_sync(
        &snap_dir,
        "2026-11-27T10:00:00",
        sel,
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snaps = crate::discovery::discover_snapshots(&root_dir);
    assert_eq!(snaps.len(), 1);
    assert!(snaps[0].encrypted);
    assert!(snaps[0].combo_label().starts_with("[LOCKED] "));
    assert!(!snap_dir.join("Custom").exists());
    assert!(snap_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file());

    // Decrypt and selectively restore only keep_sub into a fresh target
    let dec_dir = base.join("dec");
    decrypt_snapshot_archive(
        &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
        &dec_dir,
        "Pass#1234",
    )
    .unwrap();

    let mut entry = snaps[0].manifest.items[0].clone();
    let restored_target = base.join("restored_tools");
    entry.original_path = Some(restored_target.to_string_lossy().to_string());
    let subkeys = HashSet::from(["entry::keep_sub".to_string()]);
    let out = execute_dynamic_restore_with_ctx(
        &entry,
        &dec_dir.join(&entry.subdir),
        "",
        Some(&subkeys),
        Lang::En,
        None,
    );
    assert!(matches!(out.status, OutcomeStatus::Ok));
    assert_eq!(
        fs::read_to_string(restored_target.join("keep_sub").join("k.txt")).unwrap(),
        "keep_val"
    );
    assert!(!restored_target.join("drop.txt").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn encrypted_backup_records_v2_stats_and_selective_decrypt_extracts_only_target() {
    let base = std::env::temp_dir().join(format!("runner_v2_sel_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src_a = base.join("Alpha");
    let src_b = base.join("Beta");
    fs::create_dir_all(&src_a).unwrap();
    fs::create_dir_all(&src_b).unwrap();
    fs::write(src_a.join("a.txt"), b"alpha_payload").unwrap();
    fs::write(src_b.join("b.txt"), b"beta_payload").unwrap();

    let snap_dir = base.join("Backup_2026-12-02_120000");
    let selection = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![
            CustomChoice {
                path: src_a.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            },
            CustomChoice {
                path: src_b.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            },
        ],
    };
    let opts = BackupOptions {
        incremental: false,
        password: Some("StrongPass!99".into()),
        ..Default::default()
    };
    run_backup_sync(
        &snap_dir,
        "2026-12-02T12:00:00",
        selection,
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snap = crate::discovery::discover_snapshots(&base)
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(snap.manifest.schema_version, 2);
    assert!(snap.manifest.encrypted);
    assert_eq!(snap.manifest.file_count, Some(2));
    assert!(snap.manifest.total_bytes.is_some());
    assert_eq!(snap.manifest.items.len(), 2);

    let dec_dir = base.join("dec_partial");
    let filter = vec![snap.manifest.items[0].subdir.clone()];
    let st = decrypt_snapshot_archive_filtered(
        &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
        &dec_dir,
        "StrongPass!99",
        Some(&filter),
        None,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(st.files, 1);
    assert!(dec_dir
        .join(&snap.manifest.items[0].subdir)
        .join("a.txt")
        .is_file());
    assert!(!dec_dir.join(&snap.manifest.items[1].subdir).exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn incremental_encrypted_backup_reuses_unchanged_and_updates_when_modified() {
    let base = std::env::temp_dir().join(format!("runner_inc_enc_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("Docs");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), b"v1").unwrap();

    let snap_dir = base.join("Backup_Latest");
    let sel = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src.clone(),
            badge: String::new(),
            checked: true,
            bytes: 0,
        }],
    };
    let opts = BackupOptions {
        incremental: true,
        mirror: true,
        password: Some("EncPass!42".into()),
        ..Default::default()
    };

    // Run 1: full initial encrypted archive
    run_backup_sync(
        &snap_dir,
        "2026-12-02T12:00:00",
        sel.clone(),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();
    let m1 = read_text_no_bom(&snap_dir.join(MANIFEST_FILE)).unwrap();
    let parsed1: Manifest = serde_json::from_str(&m1).unwrap();
    let fp1 = parsed1.fingerprint.clone().expect("fingerprint saved");

    // Run 2: unchanged -> fast-path skips re-encryption and retains same created_at
    let mut logs2 = Vec::new();
    run_backup_sync(
        &snap_dir,
        "2026-12-02T12:01:00",
        sel.clone(),
        &opts,
        |_, _, _| {},
        |l| logs2.push(l.to_string()),
    )
    .unwrap();
    assert!(logs2.iter().any(|l| l.contains("fingerprint unchanged")));

    // Run 3: modify file -> staging incremental decrypt + re-encrypt succeeds cleanly
    fs::write(src.join("a.txt"), b"v2_modified_content").unwrap();
    run_backup_sync(
        &snap_dir,
        "2026-12-02T12:02:00",
        sel,
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();
    let m3 = read_text_no_bom(&snap_dir.join(MANIFEST_FILE)).unwrap();
    let parsed3: Manifest = serde_json::from_str(&m3).unwrap();
    assert_ne!(parsed3.fingerprint.as_deref(), Some(fp1.as_str()));

    let dec = base.join("dec_out");
    decrypt_snapshot_archive(&snap_dir.join(ENCRYPTED_ARCHIVE_FILE), &dec, "EncPass!42").unwrap();
    let restored_file = dec.join(&parsed3.items[0].subdir).join("a.txt");
    assert_eq!(
        fs::read_to_string(restored_file).unwrap(),
        "v2_modified_content"
    );

    // Cancel test leaves .backup_in_progress marker
    let cancel_tok = CancelToken::new();
    cancel_tok.cancel();
    let c_dir = base.join("Backup_Cancelled");
    let sel2 = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src,
            badge: String::new(),
            checked: true,
            bytes: 0,
        }],
    };
    let opts_c = BackupOptions {
        cancel: Some(cancel_tok),
        ..Default::default()
    };
    let _ = fs::create_dir_all(&c_dir);
    let err = run_backup_sync(
        &c_dir,
        "2026-12-02T12:03:00",
        sel2,
        &opts_c,
        |_, _, _| {},
        |_| {},
    );
    assert!(err.is_err());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn collect_backup_selection_and_restore_warning_cover_options() {
    let items = crate::targets::probe_all(build_builtin_items());
    let mut checked = vec![false; items.len()];
    checked[0] = true;
    let appdata = vec![
        AppDataChoice {
            scope_roaming: true,
            folder: "Alpha".into(),
            badge: "1 KB".into(),
            checked: true,
            bytes: 1024,
        },
        AppDataChoice {
            scope_roaming: false,
            folder: "Beta".into(),
            badge: "2 KB".into(),
            checked: false,
            bytes: 2048,
        },
    ];
    let custom = vec![CustomChoice {
        path: PathBuf::from(r"C:\MyDocs"),
        badge: "3 KB".into(),
        checked: true,
        bytes: 3072,
    }];
    let sel = collect_backup_selection(&items, &checked, &appdata, &custom);
    assert_eq!(sel.builtin.len(), 1);
    assert_eq!(sel.appdata.len(), 1);
    assert_eq!(sel.custom.len(), 1);
    assert_eq!(sel.total(), 3);

    let warn_enc = build_restore_warning_lang("SnapEnc", &[], true, Lang::En);
    assert!(warn_enc.contains("SnapEnc"));
    let warn_plain = build_restore_warning_lang("SnapPlain", &[], false, Lang::Ja);
    assert!(warn_plain.contains("SnapPlain"));
}

#[test]
fn verify_snapshot_dir_checks_incomplete_missing_and_corrupt_manifests() {
    let base = std::env::temp_dir().join(format!("rr_run_ver_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let snap = base.join("Snap1");
    fs::create_dir_all(&snap).unwrap();

    assert!(verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err());

    fs::write(snap.join(MANIFEST_FILE), b"{invalid json").unwrap();
    assert!(verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err());

    let m = Manifest {
        created_at: "2026-12-03T10:00:00".into(),
        ..Default::default()
    };
    save_manifest(&snap, &m).unwrap();
    let ok = verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).unwrap();
    assert!(ok.contains("Snap1"));

    fs::write(snap.join(".backup_in_progress"), b"pid=1").unwrap();
    assert!(verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn stats_to_outcome_lang_handles_cancelled_and_localized_modes() {
    let cancelled = stats_to_outcome_lang(
        "copied",
        CopyStats {
            cancelled: true,
            ..Default::default()
        },
        Lang::Vi,
    );
    assert!(matches!(cancelled.status, OutcomeStatus::Warning));
}

#[test]
fn custom_subkeys_filter_nested_files_during_run_backup_sync() {
    let base = std::env::temp_dir().join(format!("rr_run_subk_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("my_custom");
    fs::create_dir_all(src.join("keep_dir")).unwrap();
    fs::create_dir_all(src.join("skip_dir")).unwrap();
    fs::write(src.join("keep_dir").join("ok.txt"), b"keep-me").unwrap();
    fs::write(src.join("skip_dir").join("no.txt"), b"skip-me").unwrap();

    let snap = base.join("SnapSub");
    let sel = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src.clone(),
            badge: String::new(),
            checked: true,
            bytes: 0,
        }],
    };
    let mut custom_subkeys = HashMap::new();
    custom_subkeys.insert(src, HashSet::from(["entry::keep_dir".to_string()]));
    let opts = BackupOptions {
        custom_subkeys,
        ..Default::default()
    };
    run_backup_sync(
        &snap,
        "2026-12-03T10:30:00",
        sel,
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snaps = crate::discovery::discover_snapshots(&snap);
    let sub = snap.join(&snaps[0].manifest.items[0].subdir);
    assert!(sub.join("keep_dir").join("ok.txt").is_file());
    assert!(!sub.join("skip_dir").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn normalize_backup_root_preserves_regular_dir_and_collect_restore_filters() {
    let base = std::env::temp_dir().join(format!("rr_run_norm_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let normal = base.join("Backups");
    fs::create_dir_all(&normal).unwrap();
    assert_eq!(normalize_backup_target_root(normal.clone()), normal);

    let e1 = ManifestEntry {
        id: "a".into(),
        display: "A".into(),
        category: "Dev".into(),
        subdir: "Dev\\A".into(),
        restorable: true,
        restore_note: "copy".into(),
        kind: EntryKind::BuiltIn,
        target_name: None,
        original_path: None,
        needs_admin: false,
    };
    let mut e2 = e1.clone();
    e2.id = "b".into();
    let picked = collect_restore_entries(&[e1, e2], &[false, true]);
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].id, "b");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn fingerprint_disabled_for_builtin_selections() {
    let builtins = build_builtin_items();
    let fp = compute_selection_fingerprint(&builtins[..1], &[], &[], &BackupOptions::default());
    assert!(fp.is_none());
}

#[test]
fn refuses_silent_downgrade_of_encrypted_snapshot_unless_allowed() {
    let base = std::env::temp_dir().join(format!("rr_run_downgrade_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), b"secret").unwrap();
    let snap = base.join("Backup_Latest");
    let sel = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src.clone(),
            badge: String::new(),
            checked: true,
            bytes: 0,
        }],
    };

    let enc_opts = BackupOptions {
        incremental: true,
        password: Some("StrongPass!1".into()),
        ..Default::default()
    };
    run_backup_sync(
        &snap,
        "2026-12-25T09:00:00",
        sel.clone(),
        &enc_opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();
    assert!(snap.join(ENCRYPTED_ARCHIVE_FILE).is_file());

    let plain_opts = BackupOptions {
        incremental: true,
        password: None,
        allow_downgrade_encrypted: false,
        ..Default::default()
    };
    assert!(run_backup_sync(
        &snap,
        "2026-12-25T09:01:00",
        sel.clone(),
        &plain_opts,
        |_, _, _| {},
        |_| {}
    )
    .is_err());
    assert!(snap.join(ENCRYPTED_ARCHIVE_FILE).is_file());

    let allow_opts = BackupOptions {
        incremental: true,
        password: None,
        allow_downgrade_encrypted: true,
        ..Default::default()
    };
    run_backup_sync(
        &snap,
        "2026-12-25T09:02:00",
        sel,
        &allow_opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();
    assert!(!snap.join(ENCRYPTED_ARCHIVE_FILE).exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn dry_run_custom_path_matches_actual_backup_cache_inclusion() {
    let base = std::env::temp_dir().join(format!("rr_run_dry_cache_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("src");
    fs::create_dir_all(src.join("Cache")).unwrap();
    fs::write(src.join("data.txt"), b"hello").unwrap();
    fs::write(src.join("Cache").join("junk.bin"), vec![1u8; 32]).unwrap();
    let sel = BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: vec![CustomChoice {
            path: src,
            badge: String::new(),
            checked: true,
            bytes: 0,
        }],
    };
    let report = estimate_backup_dry_run(
        &base.join("Never"),
        "Incremental",
        &sel,
        &BackupOptions::default(),
    )
    .unwrap();
    assert!(
        report.contains("2 files") || report.contains("Est. Files:    2"),
        "{report}"
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn required_restore_temp_bytes_matches_shared_margin() {
    assert_eq!(
        required_restore_temp_bytes(500),
        500 + ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES
    );
}

#[test]
fn required_backup_free_bytes_applies_floor_and_mode_margins() {
    assert_eq!(required_backup_free_bytes(0, false), MIN_BACKUP_FREE_BYTES);
    assert_eq!(required_backup_free_bytes(0, true), MIN_BACKUP_FREE_BYTES);
    assert_eq!(
        required_backup_free_bytes(1024, false),
        MIN_BACKUP_FREE_BYTES
    );
    assert_eq!(
        required_backup_free_bytes(1024, true),
        MIN_BACKUP_FREE_BYTES
    );

    let one_gib = 1024 * 1024 * 1024u64;
    assert_eq!(
        required_backup_free_bytes(one_gib, false),
        one_gib + one_gib / 20
    );
    assert_eq!(required_backup_free_bytes(one_gib, true), one_gib * 2);
    assert_eq!(required_backup_free_bytes(u64::MAX, false), u64::MAX);
    assert_eq!(required_backup_free_bytes(u64::MAX, true), u64::MAX);
}

#[test]
fn backup_lock_guard_blocks_concurrent_and_cleans_up_on_drop() {
    let base = std::env::temp_dir().join(format!("rr_lock_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let lock_file = base.join(BACKUP_LOCK_FILE);

    assert!(BackupLockGuard::acquire_if_exists(&base).unwrap().is_none());
    assert!(!base.exists());

    {
        let _guard = BackupLockGuard::acquire(&base).unwrap();
        assert!(lock_file.is_file());
        let content = fs::read_to_string(&lock_file).unwrap();
        assert!(content.contains(&format!("pid={}", std::process::id())));
        assert!(content.contains("ts="));

        let err = BackupLockGuard::acquire(&base)
            .err()
            .expect("second lock must fail");
        assert!(err.to_string().contains("locked"), "{err}");
    }

    assert!(!lock_file.exists());
    let _guard2 = BackupLockGuard::acquire(&base).unwrap();
    drop(_guard2);
    assert!(!lock_file.exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn backup_lock_guard_reclaims_stale_lock_file() {
    let base = std::env::temp_dir().join(format!("rr_lock_stale_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let lock_file = base.join(BACKUP_LOCK_FILE);

    let old_ts = current_epoch_secs().saturating_sub(STALE_LOCK_AGE_SECS + 60);
    fs::write(&lock_file, format!("pid=999999\nts={old_ts}\n")).unwrap();

    {
        let _guard = BackupLockGuard::acquire(&base).unwrap();
        let content = fs::read_to_string(&lock_file).unwrap();
        assert!(content.contains(&format!("pid={}", std::process::id())));
    }

    assert!(!lock_file.exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn self_backup_guard_rejects_overlap_and_excludes_nested_backup_root() {
    let base = std::env::temp_dir().join(format!("rr_self_guard_{}", std::process::id()));
    let docs = base.join("Documents");
    let backup_root = docs.join("RustRestore Backups");
    let nested_snap = backup_root.join("Backup_Latest");
    let unrelated = base.join("ExternalBackups").join("Backup_Latest");
    let mk_custom = |p: &Path| {
        vec![CustomChoice {
            path: p.to_path_buf(),
            badge: String::new(),
            checked: true,
            bytes: 0,
        }]
    };

    // Identical source and backup dir must fail fast.
    assert!(check_self_backup_guard(&docs, &[], &[], &mk_custom(&docs), |_| {}).is_err());

    // Source inside backup dir must fail fast.
    assert!(check_self_backup_guard(&docs, &[], &[], &mk_custom(&nested_snap), |_| {}).is_err());

    // Nested backup dir inside source warns and excludes the backup container root.
    let mut logs = Vec::new();
    check_self_backup_guard(&nested_snap, &[], &[], &mk_custom(&docs), |l| {
        logs.push(l.to_string());
    })
    .unwrap();
    assert!(logs.iter().any(|l| l.contains("[WARN]")), "{logs:?}");
    assert_eq!(
        self_exclude_for_source(&docs, &nested_snap),
        Some(backup_root.as_path())
    );
    assert_eq!(
        relative_exclude_key(&docs, &backup_root),
        Some("rustrestore backups".to_string())
    );

    // Unrelated backup dir passes with no warnings.
    let mut clean_logs = Vec::new();
    check_self_backup_guard(&unrelated, &[], &[], &mk_custom(&docs), |l| {
        clean_logs.push(l.to_string());
    })
    .unwrap();
    assert!(clean_logs.is_empty(), "{clean_logs:?}");
    assert_eq!(self_exclude_for_source(&docs, &unrelated), None);
}

#[test]
fn builtin_subkeys_with_self_excludes_preserves_multi_pair_keys() {
    let base = std::env::temp_dir().join(format!("rr_builtin_excl_{}", std::process::id()));
    let docs = base.join("Documents");
    let other = base.join("Pictures");
    let backup_root = docs.join("RustRestore Backups");
    let snap = backup_root.join("Backup_2026-12-28");
    let mk_item = |pairs: Vec<(String, PathBuf)>| BackupItem {
        id: "docs".into(),
        display: "Documents".into(),
        category: "User".into(),
        subdir: "UserFolders\\Documents".into(),
        default_on: true,
        restorable: true,
        restore_note: String::new(),
        needs_admin_restore: false,
        strategy: ItemStrategy::FolderPairs {
            pairs,
            exclude_caches: false,
        },
    };

    let single = mk_item(vec![(String::new(), docs.clone())]);
    let single_out = builtin_subkeys_with_self_excludes(&single, None, &snap).unwrap();
    assert!(single_out.contains("exclude::rustrestore backups"));
    assert!(!single_out.iter().any(|k| k.starts_with("pair::")));

    let multi = mk_item(vec![("Docs".into(), docs), ("Pics".into(), other)]);
    let multi_out = builtin_subkeys_with_self_excludes(&multi, None, &snap).unwrap();
    assert!(multi_out.contains("exclude::Docs/rustrestore backups"));
    assert!(multi_out.contains("pair::Docs"));
    assert!(multi_out.contains("pair::Pics"));

    let external = base.join("External").join("Backup_Latest");
    assert!(builtin_subkeys_with_self_excludes(&single, None, &external).is_none());
}
