mod formatters;
mod items;
mod keys;
mod prefs;
mod translations;

pub use formatters::*;
pub use items::*;
pub use keys::K;
pub use prefs::*;
pub use translations::tr;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::SnapshotInfo;
    use crate::targets::{build_builtin_items, EntryKind, Manifest, ManifestEntry};
    use crate::theme::CellTone;
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn eight_languages_roundtrip_and_unique() {
        assert_eq!(Lang::ALL.len(), 8);
        let mut codes = HashSet::new();
        let mut names = HashSet::new();
        for (idx, &lang) in Lang::ALL.iter().enumerate() {
            assert_eq!(lang.index(), idx);
            assert_eq!(Lang::from_index(idx), lang);
            assert!(codes.insert(lang.code()), "duplicate code {:?}", lang);
            assert!(
                names.insert(lang.native_name()),
                "duplicate name {:?}",
                lang
            );
            assert_eq!(Lang::from_code(lang.code()), Some(lang));
        }
        assert_eq!(Lang::from_code("vi-VN"), Some(Lang::Vi));
        assert_eq!(Lang::from_code("zh_CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("JA-jp"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("ko-KR"), Some(Lang::Ko));
        assert_eq!(Lang::from_code("es-ES"), Some(Lang::Es));
        assert_eq!(Lang::from_code("fr-FR"), Some(Lang::Fr));
        assert_eq!(Lang::from_code("de-DE"), Some(Lang::De));
        assert_eq!(Lang::from_code("xx"), None);
        assert_eq!(Lang::from_index(99), Lang::En);
    }

    #[test]
    fn win_langid_maps_supported_locales() {
        assert_eq!(lang_from_win_langid(0x0409), Lang::En);
        assert_eq!(lang_from_win_langid(0x042A), Lang::Vi);
        assert_eq!(lang_from_win_langid(0x0804), Lang::Zh);
        assert_eq!(lang_from_win_langid(0x0411), Lang::Ja);
        assert_eq!(lang_from_win_langid(0x0412), Lang::Ko);
        assert_eq!(lang_from_win_langid(0x0C0A), Lang::Es);
        assert_eq!(lang_from_win_langid(0x040C), Lang::Fr);
        assert_eq!(lang_from_win_langid(0x0407), Lang::De);
        assert_eq!(lang_from_win_langid(0x0419), Lang::En);
    }

    #[test]
    fn every_ui_key_non_empty_in_all_languages() {
        use K::*;
        let keys = [
            MainWindowTitle,
            PrivAdmin,
            ThemeDark,
            ThemeLight,
            BackupFolderLabel,
            BrowseBtn,
            OpenBtn,
            BtnCheckUpdate,
            SelectBackupRootTitle,
            TabBackup,
            TabRestore,
            TabAutoBackup,
            TitleAppUpdate,
            StatusCheckingUpdate,
            LogCheckingUpdate,
            StatusDownloadingUpdate,
            StatusVerifyingUpdate,
            MsgNoReleasesYet,
            MsgUpdateCanceled,
            StartupErrTitle,
            StartupErrPrefix,
            Ready,
            StartupLogTip,
            OpRunningMsg,
            BtnRecommended,
            BtnAll,
            BtnNone,
            BtnRescan,
            BtnExpandCollapseAll,
            BtnStartBackup,
            ColBackupItem,
            ColCategory,
            ColDetectedOnC,
            ColRestoreInfoScope,
            SnapshotLabel,
            BtnRefresh,
            BtnRestorable,
            BtnRestoreSelected,
            NoSnapshotsFound,
            NoSnapshotSelected,
            ColRestoreItem,
            ColActionOnApply,
            ColTargetScope,
            EncryptedTag,
            ModeTimestamped,
            ModeIncremental,
            ChkEncryptBackups,
            BtnSetPassword,
            PwStatOff,
            PwStatSet,
            PwStatPrompt,
            BtnEncryptSnap,
            BtnDecryptSnap,
            BtnDeleteSnap,
            FreqLabel,
            FreqDaily,
            FreqWeekly,
            FreqOnLogon,
            TimeLabel,
            AutoModeLabel,
            AutoIncRec,
            AutoSnapshot,
            KeepLastLabel,
            KeepAll,
            Keep3,
            Keep5,
            Keep10,
            BtnSaveEnable,
            BtnRunNow,
            BtnDisable,
            SchedChecking,
            ToolAvailable,
            ToolNotFound,
            BtnOpenAutoLog,
            ModeLabelInc,
            ModeLabelEncInc,
            ModeLabelEncSnap,
            ModeLabelSnap,
            ModeDescEncInc,
            ModeDescInc,
            ModeDescEncSnap,
            ModeDescSnap,
            SummaryModeInc,
            SummaryModeSnap,
            DlgCheckAll,
            DlgUncheckAll,
            DlgAddFolder,
            DlgAddFile,
            DlgOk,
            DlgSelectAddFolder,
            DlgSelectAddFile,
            FileFilterAll,
            PromptConfirmPw,
            TitlePwRequired,
            MsgEnterPw,
            TitlePwMismatch,
            MsgPwMismatch,
            ScanningAppData,
            TitleAppDataPicker,
            ColAppDataFolder,
            ColDetectedSize,
            TitleCustomPicker,
            ColSourcePath,
            ColSize,
            TitlePackagesPicker,
            ColPackage,
            ColVersion,
            VerLatest,
            CtxCheck,
            CtxUncheck,
            CtxCollapse,
            CtxExpand,
            CtxBackupOne,
            CtxOpenSource,
            CtxRestoreOne,
            CtxOpenBackupSub,
            CtxOpenTarget,
            CtxEditCustomPath,
            CtxDeleteFromSnap,
            TitleTreeView,
            MsgRestoreTreeNoExpand,
            MsgChooseValidFolder,
            TitleSetProtectPw,
            PromptSetProtectPw,
            TitleSetPw,
            PromptSetPw,
            TitleConfirmBackup,
            TitleUnlockSnap,
            TitleConfirmRestore,
            TitleOpenSource,
            MsgNoLocalFolder,
            TitleOpenTarget,
            MsgTargetNotExist,
            TitleEditTargetPath,
            TitleUpdateFailed,
            TitleDeleteFromSnap,
            TitleDeleteFailed,
            TitleEncryptSnap,
            TitleDecryptSnap,
            TitleDeleteSnap,
            TitleInvalidTime,
            TitleSaveCfgFailed,
            TitleAutoScheduled,
            TitleSchedError,
            TitleAutoComplete,
            TitleAutoFailed,
            LogAutoStarting,
            LogAutoRemoved,
            TitleAutoLog,
            MsgAutoLogMissing,
            LockedTag,
            RefOnly,
            NeedsAdmin,
            CatAppData,
            CatCustom,
            ActionCopyAppDataRoaming,
            ActionCopyAppDataLocal,
            ActionRestoreOrigPath,
            ErrSnapEncDelete,
            ErrEntryOutOfRange,
            ErrTargetEmpty,
            ErrOnlyCustomEditable,
            ErrNoManifestDelete,
            BadgeNotFound,
            BadgeEmpty,
            BadgeFound,
            BadgeReady,
            BadgeNone,
            BadgeNoneWifi,
            TraceAppDataSkip,
            TraceOneDataType,
            TraceOneDataTypeSkip,
            StatusAvailable,
            StatusNotInstalled,
            SubBookmarksLabel,
            SubBookmarksDesc,
            SubPrefsLabel,
            SubPrefsDesc,
            SubExtsLabel,
            SubExtsDesc,
            SubMiscLabel,
            SubMiscDesc,
            SteamConfigLabel,
            SteamUserdataLabel,
            SteamGamesListLabel,
            SteamGamesManifests,
            AppsRegLabel,
            AppsRegDesc,
            AppsWingetLabel,
            AppsScoopLabel,
            AppsChocoLabel,
            RegHkcuRun,
            RegHklmRun,
            RegExplorer,
            RegThemes,
            RegDesktop,
            WifiProfileKey,
            CodeExtsLabel,
            CodeExtsDesc,
            OutFirefoxNotFound,
            OutFirefoxBackedUp,
            OutBackupSrcMissing,
            OutFirefoxRunning,
            OutFirefoxRestored,
            OutBackupFolderMissing,
            OutMissingTargetName,
            OutMissingOrigPath,
            OutUnexpectedBuiltin,
            OutNothingToCopy,
            VerbCopied,
            VerbRestored,
            OutSrcPathNotFound,
            OutNothingInBackup,
            OutBrowserDataNotFound,
            OutNoBrowserProfiles,
            OutBrowserRestored,
            OutSteamNotFound,
            OutSteamBackedUp,
            OutSteamRunning,
            OutSteamNotInstalled,
            OutSteamRestored,
            SuffixPartial,
            OutAppsNoTargets,
            OutNoPkgsSelected,
            OutStoreUnsupported,
            OutEnvNotFound,
            OutEnvEmpty,
            OutHostsCopied,
            OutHostsMissing,
            OutHostsRestored,
            OutRegNoneExported,
            OutRegFolderMissing,
            OutRegNoneFound,
            OutFontsFolderMissing,
            OutFontsBackedUp,
            OutFontsMissing,
            OutFontsRestored,
            OutTasksFallback,
            OutTasksNone,
            OutSysRefOk,
            OutWifiNone,
            OutWifiExportNone,
            OutWifiNoXmlInBak,
            OutWifiNoXml,
            OutNetRefOk,
            OutActivationOk,
            ProgCompressing,
            LogCompressing,
            TitleBackupComplete,
            TitleBackupFailed,
            LogPwMissing,
            TitleRestoreCancelled,
            MsgPwRequiredDecrypt,
            ProgDecrypting,
            LogDecrypting,
            TitleDecryptionFailed,
            LogRestoreFinished,
            TitleRestoreComplete,
            MsgRestoreComplete,
            OpEncrypting,
            OpUnlocking,
            ProgDone,
            ErrSnapAlreadyEncrypted,
            ErrSnapNoArchive,
            TitleSnapEncrypted,
            TitleSnapUnlocked,
            TitleSnapOpFailed,
            SummaryDpapi1,
            SummaryDpapi2,
            ErrTimeFormat,
            ErrTimeRange,
            SchedUnavailable,
            SchedNotConfigured,
            SchedUnknown,
            BtnCancel,
            StatusCancelling,
            StatusScanningTargets,
            StatusLoadingSnapshots,
            TitleCancelled,
            MsgOperationCancelled,
            TitleLowDiskSpace,
            MsgTempLowSpace,
            IncompleteTag,
            SearchCue,
            RootCue,
            ChkMirrorSync,
            BtnDryRun,
            BtnVerifySnap,
            BtnCompareSnap,
            BtnCopyLog,
            BtnClearLog,
            BtnSaveLog,
            ChkShowPw,
            PwStrengthWeak,
            PwStrengthFair,
            PwStrengthGood,
            PwStrengthStrong,
            TitleDryRun,
            TitleVerifySnap,
            TitleCompareSnap,
            TitleHelpAbout,
            MsgLogCopied,
            MsgNeedTwoSnapshots,
            HelpAboutBody,
            NoRecentRoots,
            BtnYes,
            BtnNo,
            BtnRunAsAdmin,
            TitleRunAsAdmin,
            MsgRunAsAdminConfirm,
            BtnLogShow,
            BtnLogHide,
            FilterAll,
            FilterFound,
            FilterSelected,
            FilterBrowsers,
            FilterDev,
            FilterSystem,
            FilterExtra,
            BtnHideMissing,
            BtnRemove,
            BtnProfiles,
            PresetFullMigration,
            PresetDeveloper,
            PresetPersonalBrowsers,
            PresetGamingMedia,
            PresetLightweight,
            MenuSaveProfile,
            MenuExportProfile,
            MenuImportProfile,
            MenuDeleteSavedProfile,
            TitleSaveProfile,
            PromptProfileName,
            FileFilterProfile,
            BtnOpenFolder,
            BtnPreBackup,
            ChkCloseRunningApps,
            DlgBrowse,
            PkgInstalledTag,
            BtnSyncFromBackup,
            PreviewArchiveFolder,
            PreviewTargetPath,
            PreviewRestoreAction,
            CmpIdentical,
            CmpNone,
            MenuLanguage,
            MenuPackageTools,
            BtnSettings,
            BtnAddTarget,
            BtnMore,
            BtnFilterMenu,
            BtnSnapshotMenu,
            BtnSelectMenu,
            WeekdayLabel,
            CardAutoBackup,
            EmptyRestoreHint,
            BtnPwSet,
            BtnPwOff,
        ];
        for lang in Lang::ALL {
            assert!(
                tr(lang, K::MainWindowTitle).contains("Rust Restore"),
                "title for {:?} must keep product name",
                lang
            );
            for k in keys {
                assert!(
                    !tr(lang, k).trim().is_empty(),
                    "empty translation for {:?}",
                    lang
                );
            }
        }
    }

    #[test]
    fn ui_prefs_full_roundtrip_and_recent_roots_dedup() {
        let root = std::env::temp_dir().join(format!("rr_uiprefs_full_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let prefs_p = root.join(UI_PREFS_FILENAME);

        let mut prefs = UiPrefs {
            language: "vi".into(),
            dark_theme: false,
            window_x: Some(120),
            window_y: Some(80),
            window_w: Some(1280),
            window_h: Some(800),
            maximized: true,
            active_tab: 1,
            last_root: r"E:\Backup".into(),
            recent_roots: Vec::new(),
            incremental: true,
            mirror: true,
            encrypt_enabled: true,
            log_drawer_open: false,
            hide_missing: false,
            ..UiPrefs::default()
        };
        push_recent_root(&mut prefs.recent_roots, r"D:\Backups");
        push_recent_root(&mut prefs.recent_roots, r"E:\Backup");
        push_recent_root(&mut prefs.recent_roots, r"d:\backups");
        assert_eq!(prefs.recent_roots, vec![r"d:\backups", r"E:\Backup"]);

        save_ui_prefs_to(&prefs_p, &prefs).unwrap();
        let loaded = load_ui_prefs_from(&prefs_p).expect("load full prefs");
        assert_eq!(loaded, prefs);
        assert_eq!(load_ui_lang_from(&prefs_p), Some(Lang::Vi));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_builtin_item_translated_in_all_languages() {
        let items = build_builtin_items();
        assert_eq!(items.len(), 38);
        for lang in Lang::ALL {
            for item in &items {
                let txt = builtin_item_texts(lang, &item.id).unwrap_or_else(|| {
                    panic!("missing builtin text for {} in {:?}", item.id, lang)
                });
                assert!(!txt.short_name.trim().is_empty());
                assert!(!txt.category.trim().is_empty());
                assert!(!txt.restore_note.trim().is_empty());
                assert!(!category_label(lang, &item.category).trim().is_empty());
            }
        }
    }

    #[test]
    fn ui_prefs_roundtrip_handles_bom() {
        let root = std::env::temp_dir().join(format!("rr_i18n_test_{}", std::process::id()));
        let prefs = root.join(UI_PREFS_FILENAME);
        for lang in Lang::ALL {
            save_ui_lang_to(&prefs, lang).unwrap();
            assert_eq!(load_ui_lang_from(&prefs), Some(lang));
        }
        fs::write(&prefs, "\u{FEFF}{\"language\":\"vi\"}").unwrap();
        assert_eq!(load_ui_lang_from(&prefs), Some(Lang::Vi));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_row_localization_keeps_canonical_manifest_intact() {
        let snap = SnapshotInfo {
            snapshot_dir: PathBuf::from("E:\\Backups\\Backup_2026"),
            display_name: "Backup_2026".into(),
            size_bytes: 1024,
            encrypted: false,
            incomplete: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
            manifest: Manifest {
                schema_version: 2,
                created_at: "2026-01-01 09:00".into(),
                hostname: "DEVPC".into(),
                username: "User".into(),
                encrypted: false,
                items: vec![ManifestEntry {
                    id: "ssh".into(),
                    display: "SSH | SSH Keys".into(),
                    category: "Dev".into(),
                    kind: EntryKind::BuiltIn,
                    subdir: "Dev\\SSH".into(),
                    restore_note: "copy back".into(),
                    restorable: true,
                    needs_admin: false,
                    target_name: None,
                    original_path: None,
                }],
                ..Default::default()
            },
        };
        let label_vi = snap.combo_label_lang(Lang::Vi);
        assert!(label_vi.contains("1 mục"));
        let (short, cat, action, notes, c2, c3) =
            snap.format_restore_row_lang(&snap.manifest.items[0], Lang::Vi);
        assert_eq!(short, "Khóa SSH (.ssh)");
        assert_eq!(cat, "Lập trình");
        assert_eq!(action, "chép trả lại");
        assert!(notes.contains("Dev\\SSH"));
        assert_eq!(c2, CellTone::Green);
        assert_eq!(c3, CellTone::Muted);

        let warn_vi = crate::runner::build_restore_warning_lang(
            "Snap1",
            &snap.manifest.items,
            false,
            Lang::Vi,
        );
        assert!(warn_vi.contains("Snap1"));
        assert!(!warn_vi.contains("Apply 1 selected"));
    }

    #[test]
    fn sprint3_formatters_work_across_all_languages() {
        for lang in Lang::ALL {
            let dry = fmt_dry_run_report(
                lang,
                r"E:\Backup\Test",
                "Incremental",
                5,
                120,
                "4.2 MiB",
                "100 GiB",
            );
            assert!(dry.contains(r"E:\Backup\Test"));
            assert!(dry.contains("120"));
            assert!(dry.contains("4.2 MiB"));
            let ok = fmt_verify_snap_ok(lang, "SnapA", 42, "12 MiB");
            assert!(ok.contains("SnapA"));
            assert!(ok.contains("42"));
            assert!(ok.contains("12 MiB"));
        }
    }

    #[test]
    fn parameterized_formatters_embed_arguments_across_all_languages() {
        for lang in Lang::ALL {
            let s_bk =
                fmt_backup_summary_with_size(lang, 7, 2048, Some(1024 * 1024 * 1024), "Full");
            assert!(s_bk.contains('7') && s_bk.contains("Full") && s_bk.contains("2 KB"));
            let s_modal = fmt_modal_summary(lang, 3, 10, 4096);
            assert!(s_modal.contains('3') && s_modal.contains("10") && s_modal.contains("4 KB"));

            let s_rs = fmt_restore_summary(lang, 3, "SnapZ", true);
            assert!(s_rs.contains('3') && s_rs.contains("SnapZ"));

            let s_conf = fmt_confirm_backup(lang, 5, r"E:\Backup\Out", "Inc");
            assert!(s_conf.contains('5') && s_conf.contains(r"E:\Backup\Out"));

            let s_low = fmt_low_disk_space_confirm(lang, "1 GB", "10 GB", r"D:\Bk");
            assert!(s_low.contains("1 GB") && s_low.contains("10 GB") && s_low.contains(r"D:\Bk"));

            let s_warn = fmt_running_apps_warn(lang, "chrome.exe, firefox.exe");
            assert!(s_warn.contains("chrome.exe, firefox.exe"));

            let s_cli = fmt_cli_tools_status(lang, "OK", "Missing", "OK");
            assert!(s_cli.contains("OK") && s_cli.contains("Missing"));

            let s_meta =
                fmt_snapshot_meta(lang, "2026-12-06", "PC", "Alice", 12, 5 * 1024 * 1024, true);
            assert!(s_meta.contains("PC\\Alice") && s_meta.contains("12"));

            let s_sync = fmt_adv_sync_summary(lang, 8, 2, 1);
            assert!(s_sync.contains('8') && s_sync.contains('2') && s_sync.contains('1'));

            let s_prof = fmt_profile_applied(lang, "Dev", 9);
            assert!(s_prof.contains("Dev") && s_prof.contains('9'));
        }
    }

    #[test]
    fn ui_prefs_corrupt_json_fallback_and_category_labels_work() {
        let base = std::env::temp_dir().join(format!("rr_i18n_corrupt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let prefs_path = base.join(UI_PREFS_FILENAME);
        fs::write(&prefs_path, b"{this is invalid json!!!").unwrap();

        let fallback = load_ui_prefs_from(&prefs_path);
        assert!(fallback.is_none());

        let mut mru = Vec::new();
        for i in 0..12 {
            push_recent_root(&mut mru, &format!(r"D:\Backups\Dir_{i}"));
        }
        assert_eq!(mru.len(), 8);
        assert_eq!(mru[0], r"D:\Backups\Dir_11");
        push_recent_root(&mut mru, r"  d:\backups\dir_11 ");
        assert_eq!(mru.len(), 8);

        for lang in Lang::ALL {
            for cat in [
                "Apps",
                "Browsers",
                "Dev",
                "System",
                "UserFolders",
                "Unknown",
            ] {
                assert!(!category_label(lang, cat).trim().is_empty());
            }
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn ui_prefs_full_fields_round_trip_and_lang_methods() {
        let base = std::env::temp_dir().join(format!("rr_i18n_full_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let prefs_path = base.join(UI_PREFS_FILENAME);

        let prefs = UiPrefs {
            language: "ko".into(),
            dark_theme: false,
            window_x: Some(120),
            window_y: Some(80),
            window_w: Some(1080),
            window_h: Some(720),
            maximized: true,
            active_tab: 2,
            last_root: r"E:\Backups".into(),
            recent_roots: vec![r"E:\Backups".into(), r"D:\Archive".into()],
            incremental: true,
            mirror: true,
            encrypt_enabled: true,
            log_drawer_open: true,
            hide_missing: true,
            selected_builtin_ids: Some(vec!["ssh".into(), "dotfiles".into()]),
            saved_appdata: vec![SavedAppDataPref {
                scope_roaming: true,
                folder: "Code".into(),
            }],
            saved_custom_paths: vec![r"D:\Projects".into()],
            excluded_subkeys: std::collections::HashMap::from([(
                "dotfiles".into(),
                vec!["entry::.vimrc".into()],
            )]),
            profiles: vec![BackupProfile {
                name: "Dev".into(),
                builtin_ids: vec!["ssh".into()],
                appdata: Vec::new(),
                custom_paths: Vec::new(),
            }],
        };
        save_ui_prefs_to(&prefs_path, &prefs).unwrap();
        let loaded = load_ui_prefs_from(&prefs_path).unwrap();
        assert_eq!(loaded.language, "ko");
        assert!(!loaded.dark_theme);
        assert_eq!(loaded.window_w, Some(1080));
        assert!(loaded.maximized);
        assert_eq!(loaded.active_tab, 2);
        assert_eq!(loaded.recent_roots.len(), 2);
        assert!(loaded.incremental && loaded.mirror && loaded.encrypt_enabled);
        assert!(loaded.log_drawer_open && loaded.hide_missing);
        assert_eq!(
            loaded.selected_builtin_ids.as_deref(),
            Some(&["ssh".to_string(), "dotfiles".to_string()][..])
        );
        assert_eq!(loaded.saved_appdata.len(), 1);
        assert_eq!(loaded.saved_custom_paths, vec![r"D:\Projects".to_string()]);
        assert_eq!(loaded.excluded_subkeys.len(), 1);
        assert_eq!(loaded.profiles.len(), 1);

        assert_eq!(Lang::Ja.index(), 3);
        assert_eq!(Lang::from_index(3), Lang::Ja);
        assert!(!Lang::Fr.native_name().is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn push_recent_root_ignores_whitespace_and_dedups_mixed_case() {
        let mut list = vec![r"D:\Old".into()];
        push_recent_root(&mut list, "   ");
        push_recent_root(&mut list, "");
        assert_eq!(list.len(), 1);
        push_recent_root(&mut list, r"d:\old");
        assert_eq!(list, vec![r"d:\old".to_string()]);
    }

    #[test]
    fn builtin_item_texts_unknown_and_locale_distinct() {
        for lang in Lang::ALL {
            assert!(builtin_item_texts(lang, "does_not_exist").is_none());
        }
        assert_ne!(
            builtin_item_texts(Lang::En, "ssh").unwrap().short_name,
            builtin_item_texts(Lang::Vi, "ssh").unwrap().short_name
        );
    }

    #[test]
    fn singular_plural_badges_and_drive_agnostic_help_across_locales() {
        assert_eq!(fmt_badge_files(Lang::En, 1, false, "7 B"), "1 file, 7 B");
        assert_eq!(fmt_badge_files(Lang::En, 2, false, "7 B"), "2 files, 7 B");
        assert_eq!(fmt_badge_files(Lang::En, 1, true, "7 B"), "1+ files, +7 B");
        assert_eq!(fmt_badge_files(Lang::De, 1, false, "7 B"), "1 Datei, 7 B");
        assert_eq!(fmt_badge_files(Lang::Fr, 1, false, "7 B"), "1 fichier, 7 B");
        let (ok, s) = fmt_copy_summary(Lang::En, "copied", 1, "10 B", 0, &[]);
        assert!(ok && s == "copied (1 file, 10 B)");

        for lang in Lang::ALL {
            let help = tr(lang, K::HelpAboutBody);
            assert!(
                !help.contains("C:") && !help.contains("PBKDF2"),
                "help copy for {:?} should be drive-agnostic and jargon-free",
                lang
            );
        }
    }
}
