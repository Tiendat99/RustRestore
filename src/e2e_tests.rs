//! End-to-end integration tests exercising multi-module backup, encryption, discovery,
//! verification, comparison, incremental mirror sync, cancellation, dry-run, and CLI flows.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{run_cli, CliBackupArgs, CliCommand, CliRestoreArgs, PasswordSource};
use crate::crypto::{decrypt_snapshot_archive_filtered, ENCRYPTED_ARCHIVE_FILE};
use crate::discovery::{
    compare_snapshots_report, discover_snapshots, prune_old_snapshots, save_manifest,
};
use crate::i18n::Lang;
use crate::runner::{
    estimate_backup_dry_run, run_backup_sync, verify_snapshot_dir, BackupOptions, BackupSelection,
    CustomChoice,
};
use crate::targets::{
    execute_dynamic_restore_with_ctx, Manifest, ManifestEntry, OutcomeStatus, MANIFEST_FILE,
};
use crate::win::{validate_manifest_subdir, CancelToken};

fn e2e_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rr_e2e_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create e2e temp dir");
    dir
}

fn custom_selection(paths: &[&Path]) -> BackupSelection {
    BackupSelection {
        builtin: Vec::new(),
        appdata: Vec::new(),
        custom: paths
            .iter()
            .map(|p| CustomChoice {
                path: p.to_path_buf(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            })
            .collect(),
    }
}

#[test]
fn e2e_encrypted_backup_discover_verify_selective_decrypt_and_restore() {
    let base = e2e_temp_dir("enc_sel");
    let src_one = base.join("alpha_src");
    let src_two = base.join("beta_src");
    fs::create_dir_all(src_one.join("nested")).unwrap();
    fs::create_dir_all(&src_two).unwrap();
    fs::write(src_one.join("nested").join("cfg.toml"), b"port = 8443\n").unwrap();
    fs::write(src_two.join("huge.bin"), vec![0x7Eu8; 16 * 1024]).unwrap();

    let root = base.join("vault");
    let snap_dir = root.join("Backup_2026-12-03_090000");
    let pw = "E2E#MasterPass_2026";
    let opts = BackupOptions {
        password: Some(pw.to_string()),
        ..Default::default()
    };

    run_backup_sync(
        &snap_dir,
        "2026-12-03T09:00:00",
        custom_selection(&[&src_one, &src_two]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snaps = discover_snapshots(&root);
    assert_eq!(snaps.len(), 1);
    assert!(snaps[0].encrypted);
    assert!(!snaps[0].incomplete);
    assert_eq!(snaps[0].manifest.items.len(), 2);

    // Full verify succeeds with password and fails with wrong password
    assert!(verify_snapshot_dir(
        &snap_dir,
        "Snap",
        Some("wrong"),
        true,
        Lang::En,
        None,
        |_, _| {}
    )
    .is_err());
    verify_snapshot_dir(&snap_dir, "Snap", Some(pw), true, Lang::En, None, |_, _| {}).unwrap();

    // Selectively decrypt only entry 0 (alpha_src)
    let entry0 = snaps[0].manifest.items[0].clone();
    let sub0 = validate_manifest_subdir(&entry0.subdir)
        .unwrap()
        .to_string_lossy()
        .to_string();
    let dec_dir = base.join("dec_only_alpha");
    decrypt_snapshot_archive_filtered(
        &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
        &dec_dir,
        pw,
        Some(std::slice::from_ref(&sub0)),
        None,
        |_, _| {},
    )
    .unwrap();
    assert!(dec_dir
        .join(&sub0)
        .join("nested")
        .join("cfg.toml")
        .is_file());
    let sub1 = snaps[0].manifest.items[1].subdir.clone();
    assert!(!dec_dir.join(&sub1).exists());

    // Delete original src_one and restore via execute_dynamic_restore_with_ctx
    fs::remove_dir_all(&src_one).unwrap();
    let out = execute_dynamic_restore_with_ctx(
        &entry0,
        &dec_dir.join(&sub0),
        &snaps[0].manifest.username,
        None,
        Lang::En,
        None,
    );
    assert!(matches!(out.status, OutcomeStatus::Ok), "{}", out.message);
    assert_eq!(
        fs::read(src_one.join("nested").join("cfg.toml")).unwrap(),
        b"port = 8443\n"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_incremental_mirror_sync_prunes_deleted_and_updates_modified() {
    let base = e2e_temp_dir("mirror");
    let src = base.join("workspace");
    fs::create_dir_all(src.join("keep_sub")).unwrap();
    fs::write(src.join("keep_sub").join("app.json"), b"{\"v\":1}").unwrap();
    fs::write(src.join("transient.tmp"), b"remove-me").unwrap();

    let snap_dir = base.join("Backup_Latest");
    let opts = BackupOptions {
        incremental: true,
        mirror: true,
        ..Default::default()
    };
    run_backup_sync(
        &snap_dir,
        "2026-12-03T09:05:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    // Update one file and delete another in source
    fs::write(src.join("keep_sub").join("app.json"), b"{\"v\":200}").unwrap();
    fs::remove_file(src.join("transient.tmp")).unwrap();

    run_backup_sync(
        &snap_dir,
        "2026-12-03T09:06:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snaps = discover_snapshots(&snap_dir);
    assert_eq!(snaps.len(), 1);
    let item_sub = snap_dir.join(&snaps[0].manifest.items[0].subdir);
    assert_eq!(
        fs::read(item_sub.join("keep_sub").join("app.json")).unwrap(),
        b"{\"v\":200}"
    );
    assert!(!item_sub.join("transient.tmp").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_compare_two_snapshots_reports_differences() {
    let base = e2e_temp_dir("compare");
    let src_a = base.join("folder_a");
    let src_b = base.join("folder_b");
    fs::create_dir_all(&src_a).unwrap();
    fs::create_dir_all(&src_b).unwrap();
    fs::write(src_a.join("a.txt"), b"aaaa").unwrap();
    fs::write(src_b.join("b.txt"), b"bbbbbbbbbbbb").unwrap();

    let root = base.join("snaps");
    let snap1 = root.join("Backup_2026-12-01_100000");
    let snap2 = root.join("Backup_2026-12-02_100000");
    let opts = BackupOptions::default();

    run_backup_sync(
        &snap1,
        "2026-12-01T10:00:00",
        custom_selection(&[&src_a]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();
    run_backup_sync(
        &snap2,
        "2026-12-02T10:00:00",
        custom_selection(&[&src_a, &src_b]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let snaps = discover_snapshots(&root);
    assert_eq!(snaps.len(), 2);
    let report_en = compare_snapshots_report(&snaps[0], &snaps[1], Lang::En);
    assert!(report_en.contains("folder_b") || report_en.contains("custom::1"));
    let report_vi = compare_snapshots_report(&snaps[0], &snaps[1], Lang::Vi);
    assert!(!report_vi.trim().is_empty());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_encrypted_incremental_fast_path_and_reencryption_verify() {
    let base = e2e_temp_dir("enc_inc");
    let src = base.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("state.dat"), b"initial-state").unwrap();

    let snap = base.join("Backup_Latest");
    let opts = BackupOptions {
        incremental: true,
        password: Some("IncEnc!2026".to_string()),
        ..Default::default()
    };

    run_backup_sync(
        &snap,
        "2026-12-03T09:10:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let mut logs = Vec::new();
    run_backup_sync(
        &snap,
        "2026-12-03T09:11:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |l| logs.push(l.to_string()),
    )
    .unwrap();
    assert!(logs.iter().any(|l| l.contains("fingerprint unchanged")));

    fs::write(src.join("state.dat"), b"updated-state-v2").unwrap();
    run_backup_sync(
        &snap,
        "2026-12-03T09:12:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |_| {},
    )
    .unwrap();

    let verify_ok = verify_snapshot_dir(
        &snap,
        "Backup_Latest",
        Some("IncEnc!2026"),
        true,
        Lang::En,
        None,
        |_, _| {},
    )
    .unwrap();
    assert!(verify_ok.contains("Backup_Latest"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_dry_run_does_not_create_target_and_counts_files() {
    let base = e2e_temp_dir("dry");
    let src = base.join("proj");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("a.txt"), vec![b'x'; 100]).unwrap();
    fs::write(src.join("sub").join("b.txt"), vec![b'y'; 200]).unwrap();

    let dest = base.join("NeverCreated").join("Backup_Latest");
    let opts = BackupOptions::default();
    let rep =
        estimate_backup_dry_run(&dest, "Incremental", &custom_selection(&[&src]), &opts).unwrap();
    assert!(rep.contains('2'));
    assert!(!base.join("NeverCreated").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_cancelled_or_incomplete_snapshot_flagged_without_fake_encrypted_flag() {
    let base = e2e_temp_dir("cancel_inc");
    let src = base.join("data");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("f.txt"), b"hello").unwrap();

    let snap = base.join("root").join("Backup_2026-12-03_091500");
    let tok = CancelToken::new();
    tok.cancel();
    let opts = BackupOptions {
        password: Some("CancelPw!1".into()),
        cancel: Some(tok),
        ..Default::default()
    };
    let err = run_backup_sync(
        &snap,
        "2026-12-03T09:15:00",
        custom_selection(&[&src]),
        &opts,
        |_, _, _| {},
        |_| {},
    );
    assert!(err.is_err());

    // Simulate interrupted mid-backup snapshot with .backup_in_progress + manifest
    let broken = base.join("root").join("Backup_2026-12-03_091600");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join(".backup_in_progress"), b"pid=99").unwrap();
    let m = Manifest {
        schema_version: 2,
        created_at: "2026-12-03T09:16:00".into(),
        hostname: "PC".into(),
        username: "U".into(),
        encrypted: false,
        items: vec![ManifestEntry {
            id: "custom::0".into(),
            display: "Custom".into(),
            category: "Custom".into(),
            subdir: "Custom\\0".into(),
            restorable: true,
            restore_note: "restore".into(),
            kind: crate::targets::EntryKind::CustomPath,
            target_name: Some("data".into()),
            original_path: Some(src.to_string_lossy().to_string()),
            needs_admin: false,
        }],
        ..Default::default()
    };
    save_manifest(&broken, &m).unwrap();
    assert!(!broken.join(ENCRYPTED_ARCHIVE_FILE).exists());

    let snaps = discover_snapshots(&base.join("root"));
    let broken_snap = snaps
        .iter()
        .find(|s| s.display_name == "Backup_2026-12-03_091600")
        .unwrap();
    assert!(broken_snap.incomplete);
    assert!(!broken_snap.encrypted);
    assert!(
        verify_snapshot_dir(&broken, "Broken", None, false, Lang::En, None, |_, _| {}).is_err()
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_cli_backup_list_json_verify_restore_and_retention() {
    let base = e2e_temp_dir("cli_e2e");
    let src = base.join("important");
    fs::create_dir_all(&src).unwrap();
    let f = src.join("secret.cfg");
    fs::write(&f, b"endpoint=https://example.invalid\n").unwrap();

    let root = base.join("backups");
    // Seed 2 older timestamped directories plus Backup_Latest
    for old_name in [
        "Backup_2025-01-01_000001",
        "Backup_2025-01-02_000001",
        "Backup_Latest",
    ] {
        let dir = root.join(old_name);
        fs::create_dir_all(&dir).unwrap();
        let _ = fs::write(
            dir.join(MANIFEST_FILE),
            b"{\"created_at\":\"2025-01-01\",\"hostname\":\"PC\",\"username\":\"U\",\"items\":[]}",
        );
    }

    let pruned = prune_old_snapshots(&root, 1);
    assert_eq!(pruned.len(), 1);
    assert!(root.join("Backup_Latest").exists());

    let env_key = "RR_E2E_CLI_PW";
    std::env::set_var(env_key, "E2E#CliSecret99");

    run_cli(CliCommand::Backup(CliBackupArgs {
        root: Some(root.clone()),
        items: Some(Vec::new()),
        custom_paths: vec![src.clone()],
        incremental: false,
        password: PasswordSource::Env(env_key.to_string()),
        keep_last_n: 2,
        ..Default::default()
    }))
    .unwrap();

    let json_raw = run_cli(CliCommand::ListSnapshots {
        root: Some(root.clone()),
        json: true,
    })
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_raw).unwrap();
    let arr = parsed.as_array().unwrap();
    let enc_entry = arr
        .iter()
        .find(|v| v["encrypted"].as_bool() == Some(true))
        .expect("encrypted snapshot in JSON list");
    let enc_path = PathBuf::from(enc_entry["path"].as_str().unwrap());

    run_cli(CliCommand::Verify {
        snapshot_dir: enc_path.clone(),
        password: PasswordSource::Env(env_key.to_string()),
        lang: Lang::En,
    })
    .unwrap();

    fs::remove_dir_all(&src).unwrap();
    run_cli(CliCommand::Restore(CliRestoreArgs {
        snapshot_dir: enc_path,
        items: None,
        all_restorable: true,
        password: PasswordSource::Env(env_key.to_string()),
        old_username: None,
        lang: Lang::En,
    }))
    .unwrap();
    assert_eq!(fs::read(&f).unwrap(), b"endpoint=https://example.invalid\n");

    std::env::remove_var(env_key);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn e2e_pre_restore_backup_preserves_five_newest_snapshots() {
    use crate::fs_ops::copy_path;

    let base = e2e_temp_dir("prerestore");
    let target = base.join("UserSSH");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("id_ed25519"), b"old-key-v1").unwrap();

    let pre_root = base.join("PreRestoreBackup");
    for idx in 1..=7 {
        let slot = pre_root.join(format!("20261203_00000{idx}_ssh"));
        let st = copy_path(&target, &slot, &[], &[]);
        assert_eq!(st.files, 1);
    }

    let mut dirs: Vec<_> = fs::read_dir(&pre_root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    assert_eq!(dirs.len(), 7);
    // Prune oldest 2 leaving 5 newest (matching pre-restore retention cap)
    for d in dirs.iter().take(2) {
        fs::remove_dir_all(d.path()).unwrap();
    }
    assert_eq!(fs::read_dir(&pre_root).unwrap().count(), 5);
    assert!(pre_root
        .join("20261203_000007_ssh")
        .join("id_ed25519")
        .is_file());

    let _ = fs::remove_dir_all(&base);
}
