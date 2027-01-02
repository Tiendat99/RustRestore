use std::collections::HashSet;
use std::fs;

use crate::fs_ops::CopyMode;
use crate::i18n::Lang;

use super::browsers::{chromium_profile_display_label, detect_chromium_profiles};
use super::common::{create_pre_restore_dir_in, prune_pre_restore_dirs};
use super::packages::{is_winget_already_present, unique_scoop_buckets};
use super::system::{extract_xml_tag, parse_fonts_reg_entries, parse_netsh_profiles_output};
use super::*;
use crate::win::safe_file_stem;

#[test]
fn manifest_round_trip_preserves_dynamic_entries() {
    let m = Manifest {
        schema_version: 2,
        created_at: "2026-11-26T22:00:00".into(),
        hostname: "MYPC".into(),
        username: "Admin".into(),
        encrypted: false,
        total_bytes: None,
        file_count: None,
        fingerprint: None,
        items: vec![
            ManifestEntry {
                id: "apps_list".into(),
                display: "Apps List".into(),
                category: "Apps".into(),
                subdir: "Apps".into(),
                restorable: true,
                restore_note: "winget".into(),
                kind: EntryKind::BuiltIn,
                target_name: None,
                original_path: None,
                needs_admin: false,
            },
            ManifestEntry {
                id: "appdata_roaming::LocalSend".into(),
                display: "AppData| Roaming\\LocalSend".into(),
                category: "AppData".into(),
                subdir: r"AppData_Roaming\LocalSend".into(),
                restorable: true,
                restore_note: "copy back".into(),
                kind: EntryKind::AppDataRoaming,
                target_name: Some("LocalSend".into()),
                original_path: None,
                needs_admin: false,
            },
            ManifestEntry {
                id: "custom::0".into(),
                display: "Custom | C:\\Tools".into(),
                category: "Custom".into(),
                subdir: r"Custom\0_Tools".into(),
                restorable: true,
                restore_note: "restore".into(),
                kind: EntryKind::CustomPath,
                target_name: Some("Tools".into()),
                original_path: Some(r"C:\Tools".into()),
                needs_admin: false,
            },
        ],
    };

    let json = serde_json::to_string_pretty(&m).unwrap();
    let parsed: Manifest = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.items.len(), 3);
    assert!(!parsed.encrypted);
    assert_eq!(parsed.items[1].kind, EntryKind::AppDataRoaming);
    assert_eq!(parsed.items[1].target_name.as_deref(), Some("LocalSend"));
    assert_eq!(parsed.items[2].kind, EntryKind::CustomPath);
    assert_eq!(parsed.items[2].original_path.as_deref(), Some(r"C:\Tools"));
}

#[test]
fn folder_pairs_backup_and_restore_round_trip_and_subkeys() {
    let base = std::env::temp_dir().join(format!("items_roundtrip_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let origin = base.join("origin");
    let backup = base.join("backup");
    fs::create_dir_all(origin.join("keep_dir")).unwrap();
    fs::create_dir_all(origin.join("skip_dir")).unwrap();
    fs::write(origin.join("keep_dir").join("a.txt"), b"keep").unwrap();
    fs::write(origin.join("skip_dir").join("b.txt"), b"skip").unwrap();
    fs::write(origin.join("config.json"), b"{\"theme\":\"dark\"}").unwrap();

    let pairs = vec![("".into(), origin.clone())];
    let sub = HashSet::from([
        "entry::keep_dir".to_string(),
        "entry::config.json".to_string(),
    ]);
    let b_ctx = BackupExecCtx {
        mode: CopyMode::Full,
        mirror: false,
        subkeys: Some(&sub),
        lang: Lang::En,
        cancel: None,
    };
    let b_out = backup_folder_pairs_ctx(&pairs, &backup, false, &b_ctx, &mut |_| {});
    assert!(matches!(b_out.status, OutcomeStatus::Ok));
    assert!(backup.join("config.json").exists());
    assert!(backup.join("keep_dir").join("a.txt").exists());
    assert!(!backup.join("skip_dir").exists());

    fs::remove_dir_all(&origin).unwrap();
    let r_out = restore_folder_pairs_opts(&pairs, &backup, None, Lang::En, None);
    assert!(matches!(r_out.status, OutcomeStatus::Ok));
    assert_eq!(
        fs::read_to_string(origin.join("config.json")).unwrap(),
        "{\"theme\":\"dark\"}"
    );
    assert!(origin.join("keep_dir").join("a.txt").exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn build_builtin_items_has_38_unique_ids_and_valid_subdirs() {
    use std::collections::{HashMap, HashSet};

    let items = build_builtin_items();
    assert_eq!(items.len(), 38);

    let mut ids = HashSet::new();
    let mut by_subdir: HashMap<&str, Vec<&str>> = HashMap::new();
    for item in &items {
        assert!(!item.id.is_empty());
        assert!(!item.subdir.is_empty());
        assert!(ids.insert(item.id.as_str()), "duplicate id: {}", item.id);
        by_subdir
            .entry(item.subdir.as_str())
            .or_default()
            .push(item.id.as_str());
    }
    assert_eq!(ids.len(), 38);

    // `apps_list` and `store_apps` intentionally share `Apps` (writing separate files).
    let shared: Vec<(&str, &Vec<&str>)> = by_subdir
        .iter()
        .filter(|(_, group)| group.len() > 1)
        .map(|(k, v)| (*k, v))
        .collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].0, "Apps");
    assert_eq!(shared[0].1.as_slice(), &["apps_list", "store_apps"]);
}

#[test]
fn execute_restore_handles_missing_source_and_reference_only_items() {
    let base = std::env::temp_dir().join(format!("items_restore_ref_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let items = build_builtin_items();
    let desktop = items.iter().find(|i| i.id == "desktop").unwrap();
    let store_apps = items.iter().find(|i| i.id == "store_apps").unwrap();
    let licenses = items.iter().find(|i| i.id == "licenses").unwrap();
    let mut noop_log = |_: &str| {};

    let missing = execute_restore(desktop, &base.join("missing_dir"), &[], &mut noop_log);
    assert!(matches!(missing.status, OutcomeStatus::Skipped));
    assert_eq!(missing.message, "backup source folder missing");

    let apps_src = base.join("Apps");
    fs::create_dir_all(&apps_src).unwrap();
    let store_out = execute_restore(store_apps, &apps_src, &[], &mut noop_log);
    assert!(matches!(store_out.status, OutcomeStatus::Skipped));
    assert!(store_out.message.starts_with("reference only ("));

    let lic_src = base.join("Licenses");
    fs::create_dir_all(&lic_src).unwrap();
    let lic_out = execute_restore(licenses, &lic_src, &[], &mut noop_log);
    assert!(matches!(lic_out.status, OutcomeStatus::Skipped));
    assert!(lic_out.message.starts_with("reference only ("));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn execute_dynamic_restore_validates_fields_and_missing_sources() {
    let base = std::env::temp_dir().join(format!("items_dynamic_restore_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let existing_src = base.join("src");
    fs::create_dir_all(&existing_src).unwrap();
    fs::write(existing_src.join("sample.txt"), b"data").unwrap();
    let missing_src = base.join("missing_src");

    let mk_entry =
        |kind: EntryKind, target_name: Option<&str>, original_path: Option<&str>| ManifestEntry {
            id: "dyn".into(),
            display: "Dyn".into(),
            category: "Cat".into(),
            subdir: "Dyn".into(),
            restorable: true,
            restore_note: "restore".into(),
            kind,
            target_name: target_name.map(str::to_string),
            original_path: original_path.map(str::to_string),
            needs_admin: false,
        };

    let missing_roaming_target = execute_dynamic_restore(
        &mk_entry(EntryKind::AppDataRoaming, None, None),
        &existing_src,
        "Old",
    );
    assert!(matches!(
        missing_roaming_target.status,
        OutcomeStatus::Error
    ));
    assert_eq!(
        missing_roaming_target.message,
        "missing target_name in manifest"
    );

    let missing_local_target = execute_dynamic_restore(
        &mk_entry(EntryKind::AppDataLocal, None, None),
        &existing_src,
        "Old",
    );
    assert!(matches!(missing_local_target.status, OutcomeStatus::Error));
    assert_eq!(
        missing_local_target.message,
        "missing target_name in manifest"
    );

    let missing_custom_orig = execute_dynamic_restore(
        &mk_entry(EntryKind::CustomPath, Some("Tools"), None),
        &existing_src,
        "Old",
    );
    assert!(matches!(missing_custom_orig.status, OutcomeStatus::Error));
    assert_eq!(
        missing_custom_orig.message,
        "missing original_path in manifest"
    );

    let builtin_err = execute_dynamic_restore(
        &mk_entry(EntryKind::BuiltIn, None, None),
        &existing_src,
        "Old",
    );
    assert!(matches!(builtin_err.status, OutcomeStatus::Error));
    assert_eq!(builtin_err.message, "unexpected BuiltIn kind");

    let roaming_missing_src = execute_dynamic_restore(
        &mk_entry(EntryKind::AppDataRoaming, Some("FakeApp"), None),
        &missing_src,
        "Old",
    );
    assert!(matches!(roaming_missing_src.status, OutcomeStatus::Skipped));
    assert_eq!(roaming_missing_src.message, "backup folder missing");

    let custom_missing_src = execute_dynamic_restore(
        &mk_entry(EntryKind::CustomPath, Some("Tools"), Some(r"D:\Tools")),
        &missing_src,
        "Old",
    );
    assert!(matches!(custom_missing_src.status, OutcomeStatus::Skipped));
    assert_eq!(custom_missing_src.message, "backup folder missing");

    let custom_dst = base.join("custom_restored");
    let custom_ok = execute_dynamic_restore(
        &mk_entry(
            EntryKind::CustomPath,
            Some("custom_restored"),
            Some(&custom_dst.to_string_lossy()),
        ),
        &existing_src,
        "",
    );
    assert!(matches!(custom_ok.status, OutcomeStatus::Ok));
    assert_eq!(
        fs::read_to_string(custom_dst.join("sample.txt")).unwrap(),
        "data"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn nested_subitems_probe_and_filtered_backup_work_for_chromium_and_restore() {
    let base = std::env::temp_dir().join(format!("items_nested_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let user_data = base.join("UserData");
    let prof_def = user_data.join("Default");
    let prof_1 = user_data.join("Profile 1");
    fs::create_dir_all(&prof_def).unwrap();
    fs::create_dir_all(&prof_1).unwrap();
    fs::write(prof_def.join("Bookmarks"), b"bm_def").unwrap();
    fs::write(prof_def.join("Preferences"), b"pref_def").unwrap();
    fs::write(prof_1.join("Bookmarks"), b"bm_p1").unwrap();

    let browser = BackupItem {
        id: "test_browser".into(),
        display: "Web | TestBrowser".into(),
        category: "Browsers".into(),
        subdir: r"Browsers\Test".into(),
        default_on: true,
        restorable: true,
        restore_note: "copy".into(),
        needs_admin_restore: false,
        strategy: ItemStrategy::ChromiumBrowser {
            user_data_dir: user_data.clone(),
            process_exe: "nonexistent.exe",
        },
    };

    let subs = probe_subitems(&browser);
    assert!(subs.iter().any(|s| s.key == "profile::Default"));
    assert!(subs.iter().any(|s| s.key == "profile::Profile 1"));
    assert!(subs.iter().any(|s| s.key == "part::bookmarks"));

    // Back up only Default profile + Bookmarks part
    let bak_dest = base.join("bak");
    let filter = HashSet::from([
        "profile::Default".to_string(),
        "part::bookmarks".to_string(),
    ]);
    let out = execute_backup_with_options(&browser, &bak_dest, CopyMode::Full, Some(&filter));
    assert!(matches!(out.status, OutcomeStatus::Ok));
    assert!(bak_dest.join("Default").join("Bookmarks").is_file());
    assert!(!bak_dest.join("Default").join("Preferences").exists());
    assert!(!bak_dest.join("Profile 1").exists());

    // Check restore sub-item probing on snapshot directory
    let entry = ManifestEntry {
        id: "test_browser".into(),
        display: "Web | TestBrowser".into(),
        category: "Browsers".into(),
        subdir: r"Browsers\Test".into(),
        restorable: true,
        restore_note: "copy".into(),
        kind: EntryKind::BuiltIn,
        target_name: None,
        original_path: None,
        needs_admin: false,
    };
    let restore_subs = probe_restore_subitems(&entry, &bak_dest);
    assert_eq!(restore_subs.len(), 1);
    assert_eq!(restore_subs[0].key, "entry::Default");
    assert!(has_restore_subitems(&entry, &bak_dest, false));
    assert!(!has_restore_subitems(&entry, &bak_dest, true));

    let preview = probe_encrypted_manifest_preview_lang(&entry, "OldUser", Lang::En);
    assert!(preview.len() >= 2);
    assert_eq!(preview[0].key, "preview::subdir");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn five_level_tree_probing_cap_and_deep_filtered_backup_work() {
    let base = std::env::temp_dir().join(format!("items_5level_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root_src = base.join("Docs");
    let deep_5 = root_src
        .join("L1_Work")
        .join("L2_App")
        .join("L3_Src")
        .join("L4_Leaf");
    let deep_skip = root_src.join("L1_Work").join("L2_App").join("L3_Scratch");
    let same_type = root_src.join("L1_Album");
    fs::create_dir_all(&deep_5).unwrap();
    fs::create_dir_all(&deep_skip).unwrap();
    fs::create_dir_all(&same_type).unwrap();
    fs::write(deep_5.join("code.rs"), b"fn ok(){}").unwrap();
    fs::write(deep_skip.join("temp.dat"), b"discard").unwrap();
    fs::write(
        root_src.join("L1_Work").join("L2_App").join("README.md"),
        b"doc",
    )
    .unwrap();
    for i in 0..6 {
        fs::write(same_type.join(format!("pic_{i}.png")), b"img").unwrap();
    }

    let item = BackupItem {
        id: "test_docs".into(),
        display: "User | Docs".into(),
        category: "User Folders".into(),
        subdir: r"UserFolders\Docs".into(),
        default_on: true,
        restorable: true,
        restore_note: "copy back".into(),
        needs_admin_restore: false,
        strategy: ItemStrategy::FolderPairs {
            pairs: vec![("".into(), root_src.clone())],
            exclude_caches: false,
        },
    };

    let mut tree = probe_item_children(&item);
    // L1_Album (only 6 .png files) must stop tracing cleanly (expandable == false)
    let album = tree
        .iter()
        .find(|n| n.key == "entry::L1_Album")
        .expect("album node");
    assert!(!album.expandable);
    assert!(album.detail.contains(".png"));

    // L1_Work (depth 1) -> L2_App (depth 2) -> L3_Src (depth 3) -> L4_Leaf (depth 4 = 5th tier cap)
    let l1 = tree
        .iter_mut()
        .find(|n| n.key == "entry::L1_Work")
        .expect("l1");
    assert!(l1.expandable && expand_tree_node_children(l1));
    let l2 = l1
        .children
        .iter_mut()
        .find(|n| n.label.contains("L2_App"))
        .expect("l2");
    assert_eq!(l2.depth, 2);
    assert!(l2.expandable && expand_tree_node_children(l2));

    let l3_src_idx = l2
        .children
        .iter()
        .position(|n| n.label.contains("L3_Src"))
        .unwrap();
    let l3_scratch_idx = l2
        .children
        .iter()
        .position(|n| n.label.contains("L3_Scratch"))
        .unwrap();
    l2.children[l3_scratch_idx].checked = false;

    assert_eq!(l2.children[l3_src_idx].depth, 3);
    assert!(
        l2.children[l3_src_idx].expandable
            && expand_tree_node_children(&mut l2.children[l3_src_idx])
    );
    let l4 = &mut l2.children[l3_src_idx].children[0];
    assert_eq!(l4.depth, 4);
    assert!(!l4.expandable); // Capped at 5 total levels (depth 0..=4)!
    assert!(!expand_tree_node_children(l4));

    // Backup with depth-3 sibling L3_Scratch unchecked
    let subkeys = collect_tree_selection(&tree).expect("selection filter expected");
    let bak_dest = base.join("bak");
    let out = execute_backup_with_options(&item, &bak_dest, CopyMode::Full, Some(&subkeys));
    assert!(matches!(out.status, OutcomeStatus::Ok));
    assert!(bak_dest
        .join("L1_Work/L2_App/L3_Src/L4_Leaf/code.rs")
        .is_file());
    assert!(!bak_dest.join("L1_Work/L2_App/L3_Scratch").exists());
    assert!(bak_dest.join("L1_Album/pic_0.png").is_file());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn tree_selection_with_over_200_files_never_drops_unshown_entries() {
    let base = std::env::temp_dir().join(format!("items_over200_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("src");
    let dst = base.join("dst");
    fs::create_dir_all(&src).unwrap();
    for i in 0..220 {
        fs::write(src.join(format!("file_{i:03}.txt")), b"payload").unwrap();
    }
    let mut tree = probe_dir_tree_nodes_lang(&src, &[], false, "", 1, Lang::En);
    assert_eq!(tree.len(), 200);
    tree[0].checked = false; // Uncheck file_000.txt

    let subkeys = collect_tree_selection(&tree).expect("selection filter");
    let item = BackupItem {
        id: "many_files".into(),
        display: "Many".into(),
        category: "User".into(),
        subdir: "Many".into(),
        default_on: true,
        restorable: true,
        restore_note: "copy".into(),
        needs_admin_restore: false,
        strategy: ItemStrategy::FolderPairs {
            pairs: vec![("".into(), src.clone())],
            exclude_caches: false,
        },
    };
    let out = execute_backup_with_options(&item, &dst, CopyMode::Full, Some(&subkeys));
    assert!(matches!(out.status, OutcomeStatus::Ok));
    assert!(!dst.join("file_000.txt").exists());
    assert!(dst.join("file_001.txt").is_file());
    // Entry #215 beyond the 200-node preview cap MUST still be backed up!
    assert!(dst.join("file_215.txt").is_file());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn dynamic_restore_rejects_path_traversal_target_name() {
    let base = std::env::temp_dir().join(format!("items_dyn_sec_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let entry = ManifestEntry {
        id: "appdata::Roaming::evil".into(),
        display: "Evil".into(),
        category: "AppData".into(),
        subdir: r"AppData_Roaming\evil".into(),
        restorable: true,
        restore_note: "copy".into(),
        kind: EntryKind::AppDataRoaming,
        target_name: Some(r"..\..\Windows\Temp\pwn".into()),
        original_path: None,
        needs_admin: false,
    };
    let out = execute_dynamic_restore(&entry, &base, "OldUser");
    assert!(matches!(out.status, OutcomeStatus::Error));

    let reserved = ManifestEntry {
        target_name: Some("CON".into()),
        ..entry
    };
    let out2 = execute_dynamic_restore(&reserved, &base, "OldUser");
    assert!(matches!(out2.status, OutcomeStatus::Error));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn detect_chromium_profiles_and_friendly_labels_work() {
    let base = std::env::temp_dir().join(format!("items_chrom_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("Default")).unwrap();
    fs::create_dir_all(base.join("Profile 2")).unwrap();
    fs::create_dir_all(base.join("Profile 10")).unwrap();
    fs::create_dir_all(base.join("Profile 1")).unwrap();
    fs::write(
            base.join("Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Personal"},"Profile 2":{"name":"Work Team"}}}}"#,
        )
        .unwrap();

    let profs = detect_chromium_profiles(&base);
    assert_eq!(
        profs,
        vec!["Default", "Profile 1", "Profile 2", "Profile 10"]
    );
    let lbl = chromium_profile_display_label(&base, "Profile 2", Lang::En);
    assert!(lbl.contains("Profile 2") && lbl.contains("Work Team"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parse_netsh_profiles_is_locale_independent_and_xml_tag_extracts_key() {
    let vi_output = "\nCấu hình trên giao diện Wi-Fi:\n\nHồ sơ chính sách nhóm (chỉ đọc)\n---------------------------------\n    <Không có>\n\nHồ sơ người dùng\n-------------\n    Mọi người dùng     : Nha Rieng\n    Mọi người dùng     : VanPhong 5G\n";
    assert_eq!(
        parse_netsh_profiles_output(vi_output),
        vec!["Nha Rieng", "VanPhong 5G"]
    );
    let ja_output = "\nインターフェイス Wi-Fi のプロファイル:\n\nグループ ポリシー プロファイル (読み取り専用)\n---------------------------------\n    <なし>\n\nユーザー プロファイル\n-------------\n    すべてのユーザー プロファイル     : Cafe_Tokyo\n";
    assert_eq!(parse_netsh_profiles_output(ja_output), vec!["Cafe_Tokyo"]);
    assert!(parse_netsh_profiles_output("No wireless interface").is_empty());

    let xml = "<WLANProfile><MSM><security><sharedKey><keyMaterial>S3cr3tPass!</keyMaterial></sharedKey></security></MSM></WLANProfile>";
    assert_eq!(
        extract_xml_tag(xml, "keyMaterial").as_deref(),
        Some("S3cr3tPass!")
    );
}

#[test]
fn parse_fonts_reg_entries_handles_utf16le_and_utf8_and_prunes_pre_restore() {
    let reg_text = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts]\r\n\"JetBrains Mono (TrueType)\"=\"C:\\\\Users\\\\Alice\\\\AppData\\\\Local\\\\Microsoft\\\\Windows\\\\Fonts\\\\jb.ttf\"\r\n\"Quoted \\\"Font\\\"\"=\"D:\\\\Fonts\\\\q.otf\"\r\n";
    let mut utf16 = vec![0xFFu8, 0xFEu8];
    for u in reg_text.encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    let parsed = parse_fonts_reg_entries(&utf16);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "JetBrains Mono (TrueType)");
    assert_eq!(
        parsed[0].1,
        r"C:\Users\Alice\AppData\Local\Microsoft\Windows\Fonts\jb.ttf"
    );
    assert_eq!(parsed[1].0, "Quoted \"Font\"");
    assert_eq!(parsed[1].1, r"D:\Fonts\q.otf");

    let parsed_utf8 = parse_fonts_reg_entries(reg_text.as_bytes());
    assert_eq!(parsed_utf8, parsed);

    let base = std::env::temp_dir().join(format!("items_pre_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for i in 0..8 {
        let _ = fs::create_dir_all(base.join(format!("20261202_00000{i}_x")));
    }
    prune_pre_restore_dirs(&base, 5);
    assert_eq!(fs::read_dir(&base).unwrap().count(), 5);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn winget_already_present_helper_recognizes_codes_and_text() {
    assert!(is_winget_already_present(Some(-1978335189), "", ""));
    assert!(is_winget_already_present(
        Some(1),
        "Found an existing package already installed.",
        ""
    ));
    assert!(!is_winget_already_present(Some(1), "Network error", ""));
}

#[test]
fn unique_scoop_buckets_deduplicates_and_filters_safely() {
    use crate::win::{AppPackage, PackageSource};

    let mk = |source, id: &str, extra: Option<&str>| AppPackage {
        source,
        id: id.into(),
        version: None,
        extra: extra.map(str::to_string),
    };

    let selected = vec![
        mk(PackageSource::Scoop, "rg", Some("main")),
        mk(PackageSource::Scoop, "git", Some(" MAIN ")),
        mk(PackageSource::Scoop, "jq", Some("")),
        mk(PackageSource::Scoop, "fd", Some("   ")),
        mk(PackageSource::Scoop, "bat", None),
        mk(PackageSource::Scoop, "vscode", Some("extras")),
        mk(PackageSource::Scoop, "obsidian", Some("EXTRAS")),
        mk(PackageSource::Scoop, "cascadia", Some(" nerd-fonts ")),
        mk(PackageSource::Scoop, "pwsh", Some("versions")),
        mk(PackageSource::Scoop, "evil1", Some("extras & calc")),
        mk(PackageSource::Scoop, "evil2", Some("-flag")),
        mk(PackageSource::Scoop, "evil3", Some("../evil")),
        mk(PackageSource::Scoop, "evil4", Some("bad|pipe")),
        mk(PackageSource::Scoop, "evil5", Some("%COMSPEC%")),
        mk(PackageSource::Winget, "Git.Git", Some("winget-extra")),
        mk(PackageSource::Chocolatey, "7zip", Some("choco-extra")),
    ];

    assert_eq!(
        unique_scoop_buckets(&selected),
        vec!["extras", "nerd-fonts", "versions"]
    );
    assert!(unique_scoop_buckets(&[]).is_empty());
}

#[test]
fn detect_chromium_profiles_without_default_profile() {
    let base = std::env::temp_dir().join(format!("items_chrom_nodef_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("Profile 3")).unwrap();
    fs::create_dir_all(base.join("Profile 1")).unwrap();
    fs::create_dir_all(base.join("ShaderCache")).unwrap();
    fs::write(
        base.join("Local State"),
        r#"{"profile":{"info_cache":{"Profile 1":{"name":"Alt1"}}}}"#,
    )
    .unwrap();

    let profs = detect_chromium_profiles(&base);
    assert_eq!(profs, vec!["Profile 1", "Profile 3"]);
    let lbl = chromium_profile_display_label(&base, "Profile 1", Lang::En);
    assert!(lbl.contains("Alt1"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn safe_file_stem_and_pre_restore_dir_creation_work() {
    let base = std::env::temp_dir().join(format!("items_pre_dir_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let created = create_pre_restore_dir_in(&base, "ssh").unwrap();
    assert!(created.is_dir());
    assert_eq!(safe_file_stem(r#"Corp\Task:Name?"#), "Corp_Task_Name_");
    assert_eq!(safe_file_stem("///"), "___");
    assert_eq!(safe_file_stem("..."), "item");
    assert_eq!(safe_file_stem(""), "item");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn execute_dynamic_restore_restores_custom_path_to_original_location() {
    let base = std::env::temp_dir().join(format!("items_dyn_ok_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src_snap_sub = base.join("snap_Custom");
    let restore_dst = base.join("restored_target");
    fs::create_dir_all(src_snap_sub.join("sub")).unwrap();
    fs::write(src_snap_sub.join("sub").join("data.txt"), b"custom-ok").unwrap();

    let entry = ManifestEntry {
        id: "custom::0".into(),
        display: "Custom".into(),
        category: "Custom".into(),
        subdir: "Custom\\0".into(),
        restorable: true,
        restore_note: "restore".into(),
        kind: EntryKind::CustomPath,
        target_name: Some("target".into()),
        original_path: Some(restore_dst.to_string_lossy().to_string()),
        needs_admin: false,
    };
    let out = execute_dynamic_restore_with_ctx(
        &entry,
        &src_snap_sub,
        "SomeOldUser",
        None,
        Lang::En,
        None,
    );
    assert!(matches!(out.status, OutcomeStatus::Ok), "{}", out.message);
    assert_eq!(
        fs::read(restore_dst.join("sub").join("data.txt")).unwrap(),
        b"custom-ok"
    );

    let tok = crate::win::CancelToken::new();
    tok.cancel();
    let canc_out = execute_dynamic_restore_with_ctx(
        &entry,
        &src_snap_sub,
        "SomeOldUser",
        None,
        Lang::En,
        Some(&tok),
    );
    assert!(matches!(canc_out.status, OutcomeStatus::Warning));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn parse_fonts_reg_entries_ignores_malformed_and_blank_lines() {
    let bad = "\r\n# comment\r\nnot a registry header\r\n\"BrokenLine\r\n";
    assert!(parse_fonts_reg_entries(bad.as_bytes()).is_empty());
}

#[test]
fn execute_restore_pre_cancelled_returns_warning() {
    let items = build_builtin_items();
    let ssh = items.iter().find(|i| i.id == "ssh").unwrap();
    let tok = crate::win::CancelToken::new();
    tok.cancel();
    let out = execute_restore_with_ctx(
        ssh,
        Path::new(r"C:\Nonexistent"),
        &[],
        None,
        Lang::En,
        Some(&tok),
        &mut |_| {},
    );
    assert!(matches!(out.status, OutcomeStatus::Warning));
}

#[test]
fn exclude_rel_set_and_entry_name_set_parse_prefixes_cleanly() {
    use super::tree::{entry_name_set, exclude_rel_set};

    let keys = HashSet::from([
        "entry::Default".to_string(),
        r"exclude::Default\Cache".to_string(),
        "exclude::Temp/Logs".to_string(),
    ]);
    let names = entry_name_set(Some(&keys)).unwrap();
    assert_eq!(names, HashSet::from(["Default".to_string()]));
    let excl = exclude_rel_set(Some(&keys));
    assert!(excl.contains("default/cache"));
    assert!(excl.contains("temp/logs"));
    assert!(entry_name_set(None).is_none());
}

#[test]
fn create_pre_restore_dir_formats_windows_safe_timestamp_without_colons() {
    let base = std::env::temp_dir().join(format!("items_pre_nocolon_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let dir = create_pre_restore_dir_in(&base, "hosts:file").unwrap();
    let name = dir.file_name().unwrap().to_string_lossy();
    assert!(
        !name.contains(':'),
        "Windows path segment must not contain ':' ({name})"
    );
    assert!(dir.is_dir());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn folder_pairs_incremental_mirror_prunes_stale_entries() {
    let base = std::env::temp_dir().join(format!("items_pair_mir_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let origin = base.join("origin");
    let backup = base.join("backup");
    fs::create_dir_all(&origin).unwrap();
    fs::write(origin.join("keep.txt"), b"ok").unwrap();
    fs::write(origin.join("drop.txt"), b"bye").unwrap();

    let pairs = vec![("sub".into(), origin.clone())];
    let ctx = BackupExecCtx {
        subkeys: None,
        mode: CopyMode::Incremental,
        mirror: true,
        lang: Lang::En,
        cancel: None,
    };
    let out1 = super::common::backup_folder_pairs_ctx(&pairs, &backup, false, &ctx, &mut |_| {});
    assert!(matches!(out1.status, OutcomeStatus::Ok));
    assert!(backup.join("sub").join("drop.txt").is_file());

    fs::remove_file(origin.join("drop.txt")).unwrap();
    let out2 = super::common::backup_folder_pairs_ctx(&pairs, &backup, false, &ctx, &mut |_| {});
    assert!(matches!(out2.status, OutcomeStatus::Ok));
    assert!(!backup.join("sub").join("drop.txt").exists());
    assert!(backup.join("sub").join("keep.txt").is_file());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn dynamic_restore_rejects_unsafe_custom_paths() {
    let base = crate::win::unique_temp_path("items_dyn_unsafe");
    let src = base.join("snap_Custom");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), b"x").unwrap();

    for bad_target in [
        r"\\evil-server\share\dir",
        r"C:\Windows\System32\drivers\etc",
        r"C:\",
        r"D:\Temp\..\Windows\foo",
    ] {
        let entry = ManifestEntry {
            id: "custom::0".into(),
            display: "Custom".into(),
            category: "Custom".into(),
            subdir: "Custom\\0".into(),
            restorable: true,
            restore_note: "restore".into(),
            kind: EntryKind::CustomPath,
            target_name: None,
            original_path: Some(bad_target.into()),
            needs_admin: false,
        };
        let out = execute_dynamic_restore_with_ctx(&entry, &src, "OldUser", None, Lang::En, None);
        assert!(
            matches!(out.status, OutcomeStatus::Error),
            "expected unsafe target {bad_target} to be rejected, got: {}",
            out.message
        );
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn probe_all_lang_shows_counts_and_sizes_for_browsers() {
    let base = crate::win::unique_temp_path("items_browser_probe");
    let chrom_dir = base.join("ChromiumUserData");
    let prof_dir = chrom_dir.join("Default");
    let gecko_dir = base.join("ZenRoot");
    let empty_chrom_dir = base.join("EmptyChrom");
    let missing_dir = base.join("MissingChrom");
    fs::create_dir_all(&prof_dir).unwrap();
    fs::create_dir_all(gecko_dir.join("Profiles").join("abc.default")).unwrap();
    fs::create_dir_all(empty_chrom_dir.join("Default")).unwrap();
    fs::write(chrom_dir.join("Local State"), b"{}").unwrap();
    fs::write(prof_dir.join("Bookmarks"), b"bookmarks-data").unwrap();
    fs::write(
        gecko_dir
            .join("Profiles")
            .join("abc.default")
            .join("places.sqlite"),
        b"sqlite-payload",
    )
    .unwrap();

    let mk = |id: &str, strategy: ItemStrategy| BackupItem {
        id: id.into(),
        display: id.into(),
        category: "Browsers".into(),
        subdir: id.into(),
        default_on: true,
        restorable: true,
        restore_note: "copy back (close browser first)".into(),
        needs_admin_restore: false,
        strategy,
    };

    let probed = probe_all_lang(
        vec![
            mk(
                "chrom_ok",
                ItemStrategy::ChromiumBrowser {
                    user_data_dir: chrom_dir,
                    process_exe: "brave.exe",
                },
            ),
            mk(
                "chrom_empty_prof",
                ItemStrategy::ChromiumBrowser {
                    user_data_dir: empty_chrom_dir,
                    process_exe: "chrome.exe",
                },
            ),
            mk(
                "chrom_missing",
                ItemStrategy::ChromiumBrowser {
                    user_data_dir: missing_dir,
                    process_exe: "msedge.exe",
                },
            ),
            mk(
                "gecko_ok",
                ItemStrategy::GeckoBrowser {
                    root_dir: gecko_dir,
                    process_exe: "zen.exe",
                },
            ),
        ],
        Lang::En,
    );

    assert!(probed[0].found);
    assert_eq!(probed[0].badge_tone, crate::theme::CellTone::Green);
    assert_eq!(probed[0].est_bytes, 2 + 14);
    assert!(
        probed[0].status_badge.contains("2 files"),
        "expected file count in badge, got: {}",
        probed[0].status_badge
    );

    assert!(probed[1].found);
    assert_eq!(probed[1].badge_tone, crate::theme::CellTone::Green);
    assert_eq!(probed[1].status_badge, "found");

    assert!(!probed[2].found);
    assert_eq!(probed[2].badge_tone, crate::theme::CellTone::Muted);
    assert_eq!(probed[2].status_badge, "not found");

    assert!(probed[3].found);
    assert_eq!(probed[3].badge_tone, crate::theme::CellTone::Green);
    assert_eq!(probed[3].est_bytes, 14);
    assert!(
        probed[3].status_badge.contains("1 file"),
        "expected file count in gecko badge, got: {}",
        probed[3].status_badge
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn backup_apps_list_respects_pre_cancel_and_csv_wraps_embedded_newlines() {
    let base = std::env::temp_dir().join(format!("items_apps_reg_cancel_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let token = crate::win::CancelToken::new();
    token.cancel();
    let sub = HashSet::from(["apps::reg".to_string()]);
    let outcome = super::packages::backup_apps_list_opts(&base, Some(&sub), Lang::En, Some(&token));
    assert!(matches!(outcome.status, OutcomeStatus::Warning));
    assert!(!base.join("InstalledApps.csv").exists());
    assert!(!base.join("InstalledApps.txt").exists());

    let csv = crate::win::format_installed_apps_csv(&[crate::win::InstalledAppEntry {
        display_name: "Line1\r\nLine2".into(),
        display_version: "1.0".into(),
        publisher: "Pub".into(),
        install_date: "20260101".into(),
        install_location: String::new(),
    }]);
    assert!(csv.contains("\"Line1\r\nLine2\",\"1.0\",\"Pub\",\"20260101\",\"\"\r\n"));

    let _ = fs::remove_dir_all(&base);
}
