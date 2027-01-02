//! Windows OS primitives, safe path validators, registry, process execution, packages, and native WiFi.

mod packages;
mod path;
mod process;
mod registry;
mod wifi;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

pub use packages::*;
pub use path::*;
pub use process::*;
pub use registry::*;
#[cfg(windows)]
pub use wifi::wifi_native;

pub(super) static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Cancel token shared across UI, workers, filesystem, crypto, and updater.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// RAII temporary directory cleaner removed on Drop.
pub struct TempDirGuard(pub PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Replace characters disallowed in Windows filenames and trim trailing spaces/dots.

/// Convert a Rust `&str` to a NUL-terminated UTF-16 vector for Win32 `*W` APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decode a NUL-terminated UTF-16 buffer into a Rust `String`.
pub fn from_wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(windows)]

/// Return current local time as `(YYYY-MM-DD_HHMMSS, YYYY-MM-DDTHH:MM:SS)`.
pub fn local_timestamps() -> (String, String) {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            w_year: u16,
            w_month: u16,
            w_day_of_week: u16,
            w_day: u16,
            w_hour: u16,
            w_minute: u16,
            w_second: u16,
            w_milliseconds: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTime);
        }
        let mut st = SystemTime {
            w_year: 0,
            w_month: 0,
            w_day_of_week: 0,
            w_day: 0,
            w_hour: 0,
            w_minute: 0,
            w_second: 0,
            w_milliseconds: 0,
        };
        // SAFETY: `st` is an initialized stack-allocated Win32 `SYSTEMTIME`.
        unsafe {
            GetLocalTime(&mut st);
        }
        let compact = format!(
            "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
            st.w_year, st.w_month, st.w_day, st.w_hour, st.w_minute, st.w_second
        );
        let iso = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            st.w_year, st.w_month, st.w_day, st.w_hour, st.w_minute, st.w_second
        );
        (compact, iso)
    }
    #[cfg(not(windows))]
    {
        ("backup".to_string(), "1970-01-01T00:00:00".to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::Path;

    use super::process::image_path_matches_substr;
    use super::registry::dedup_and_sort_installed_apps;
    use super::*;

    #[test]
    fn parse_winget_packages_extracts_unique_sorted_ids_and_strips_bom() {
        let tmp = env::temp_dir().join(format!("winget_test_{}.json", std::process::id()));
        let sample = "\u{FEFF}{\n\
            \"Sources\": [{\n\
                \"Packages\": [\n\
                    { \"PackageIdentifier\": \"Valve.Steam\", \"Version\": \"2.10\" },\n\
                    { \"PackageIdentifier\": \"7zip.7zip\" },\n\
                    { \"PackageIdentifier\": \"Valve.Steam\" }\n\
                ]\n\
            }]\n\
        }";
        fs::write(&tmp, sample).unwrap();
        let pkgs = parse_winget_packages(&tmp);
        let _ = fs::remove_file(&tmp);

        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "7zip.7zip");
        assert_eq!(pkgs[0].version, None);
        assert_eq!(pkgs[1].id, "Valve.Steam");
        assert_eq!(pkgs[1].version.as_deref(), Some("2.10"));
    }

    #[test]
    fn local_timestamps_have_expected_lengths() {
        let (compact, iso) = local_timestamps();
        assert_eq!(compact.len(), 17);
        assert_eq!(iso.len(), 19);
        assert_eq!(&compact[..4], &iso[..4]);
    }

    #[test]
    fn expand_env_vars_handles_case_insensitive_known_vars() {
        if let Ok(profile) = env::var("USERPROFILE") {
            assert_eq!(
                expand_env_vars(r"%USERPROFILE%\Desktop"),
                format!(r"{}\Desktop", profile)
            );
            assert_eq!(
                expand_env_vars(r"%userprofile%\Documents"),
                format!(r"{}\Documents", profile)
            );
        }
        assert_eq!(
            expand_env_vars(r"%UNKNOWN_BACKUP_VAR%\folder"),
            r"%UNKNOWN_BACKUP_VAR%\folder"
        );
    }

    #[test]
    fn ps_quote_escapes_single_quotes() {
        assert_eq!(
            ps_quote(Path::new(r"C:\Program Files\App")),
            r"'C:\Program Files\App'"
        );
        assert_eq!(
            ps_quote(Path::new(r"C:\Users\O'Brien\My 'Stuff'")),
            r"'C:\Users\O''Brien\My ''Stuff'''"
        );
    }

    #[test]
    fn remap_user_path_handles_same_different_and_non_user_paths() {
        let same_user_path = Path::new(r"C:\Users\SomeUser\Desktop");
        assert_eq!(remap_user_path(same_user_path, ""), same_user_path);

        if let Ok(curr_user) = env::var("USERNAME") {
            if !curr_user.is_empty() {
                let own = PathBuf::from(format!(r"C:\Users\{}\Desktop", curr_user));
                assert_eq!(remap_user_path(&own, &curr_user), own);
                assert_eq!(remap_user_path(&own, &curr_user.to_ascii_uppercase()), own);
            }
        }

        let old_desktop = Path::new(r"C:\Users\OldUser_Test_XYZ\Desktop");
        assert_eq!(
            remap_user_path(old_desktop, "OldUser_Test_XYZ"),
            user_profile().join("Desktop")
        );

        let old_case = Path::new(r"c:\users\olduser_test_xyz\Documents\Work");
        assert_eq!(
            remap_user_path(old_case, "OldUser_Test_XYZ"),
            user_profile().join(r"Documents\Work")
        );

        let old_root = Path::new(r"C:\Users\OldUser_Test_XYZ");
        assert_eq!(
            remap_user_path(old_root, "OldUser_Test_XYZ"),
            user_profile()
        );

        let non_user = Path::new(r"D:\Data\Projects");
        assert_eq!(remap_user_path(non_user, "OldUser_Test_XYZ"), non_user);

        let boundary = Path::new(r"C:\Users\OldUser_Test_XYZ2\Desktop");
        assert_eq!(remap_user_path(boundary, "OldUser_Test_XYZ"), boundary);
    }

    #[test]
    fn parse_winget_packages_returns_empty_on_missing_or_malformed_json() {
        let base = std::env::temp_dir().join(format!("winget_invalid_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        assert!(parse_winget_packages(&base.join("missing.json")).is_empty());

        let malformed = base.join("malformed.json");
        fs::write(&malformed, "{not valid json").unwrap();
        assert!(parse_winget_packages(&malformed).is_empty());

        let no_sources = base.join("empty_obj.json");
        fs::write(&no_sources, "{}").unwrap();
        assert!(parse_winget_packages(&no_sources).is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_scoop_and_choco_packages_extract_and_sort_cleanly() {
        let base = std::env::temp_dir().join(format!("pkg_parse_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let scoop_path = base.join("ScoopApps.json");
        fs::write(
            &scoop_path,
            "\u{FEFF}{\"apps\":[{\"Name\":\"ripgrep\",\"Version\":\"14.1.0\",\"Source\":\"main\"},{\"Name\":\"fzf\",\"Version\":\"0.50.0\",\"Source\":\"main\"}]}",
        )
        .unwrap();
        let scoop = parse_scoop_packages(&scoop_path);
        assert_eq!(scoop.len(), 2);
        assert_eq!(scoop[0].id, "fzf");
        assert_eq!(scoop[0].source, PackageSource::Scoop);
        assert_eq!(scoop[0].extra.as_deref(), Some("main"));
        assert_eq!(scoop[1].id, "ripgrep");

        let choco_path = base.join("ChocoApps.json");
        fs::write(
            &choco_path,
            "[{\"id\":\"7zip\",\"version\":\"24.8\"},{\"id\":\"git\",\"version\":\"2.46.0\"}]",
        )
        .unwrap();
        let choco = parse_choco_packages(&choco_path);
        assert_eq!(choco.len(), 2);
        assert_eq!(choco[0].id, "7zip");
        assert_eq!(choco[0].source, PackageSource::Chocolatey);
        assert_eq!(choco[1].id, "git");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn path_validation_rejects_traversal_reserved_names_and_bad_segments() {
        assert!(validate_safe_rel_path("Dev/SSH/id_ed25519").is_ok());
        assert!(validate_safe_rel_path("../escape").is_err());
        assert!(validate_safe_rel_path("a/../b").is_err());
        assert!(validate_safe_rel_path("/abs/path").is_err());
        assert!(validate_safe_rel_path(r"a\b").is_err());
        assert!(validate_safe_rel_path("C:/evil").is_err());
        assert!(validate_safe_rel_path("Dev/CON/file.txt").is_err());
        assert!(validate_safe_rel_path("Dev/nul.txt").is_err());
        assert!(validate_safe_rel_path("Dev/com1").is_err());
        assert!(validate_safe_rel_path("Dev/trailingdot.").is_err());
        assert!(validate_safe_rel_path("Dev/trailingspace ").is_err());
        assert!(validate_safe_rel_path("").is_err());

        assert!(validate_manifest_subdir(r"System\Hosts").is_ok());
        assert!(validate_manifest_subdir("Dev/SSH").is_ok());
        assert!(validate_manifest_subdir(r"..\..\Windows").is_err());
        assert!(validate_manifest_subdir(r"C:\Temp").is_err());
        assert!(validate_manifest_subdir(r"\\server\share").is_err());

        assert!(validate_single_segment_name("LocalSend").is_ok());
        assert!(validate_single_segment_name(r"a\b").is_err());
        assert!(validate_single_segment_name("..").is_err());
        assert!(validate_single_segment_name("AUX").is_err());
    }

    #[test]
    fn merge_path_entries_deduplicates_case_and_trailing_slashes() {
        let merged = merge_path_entries(
            r"C:\Tools\Bin\;D:\Scripts;C:\; ;",
            r"c:\tools\bin;D:\Scripts\;C:\New\App;C:\",
        );
        assert_eq!(merged, r"C:\Tools\Bin\;D:\Scripts;C:\;C:\New\App");
    }

    #[test]
    fn atomic_write_replaces_existing_file_without_leaving_temp_files() {
        let base = std::env::temp_dir().join(format!("rr_atomic_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let file = base.join("sub").join("data.json");
        atomic_write(&file, b"v1").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"v1");
        atomic_write(&file, b"v2-longer").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"v2-longer");
        let entries: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(entries.len(), 1);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn registry_known_folder_and_process_snapshot_work_without_spawning() {
        assert!(find_running_processes(&[]).is_empty());
        assert_eq!(terminate_processes(&[]), 0);
        assert!(!is_process_running(
            "definitely_not_a_running_exe_xyz_999.exe"
        ));
        let free = disk_free_bytes(&env::temp_dir());
        assert!(free.unwrap_or(0) > 0);
        let docs = shell_folder("Personal", "Documents");
        assert!(!docs.as_os_str().is_empty());
        let long = to_long_path(&PathBuf::from(format!(r"C:\{}", "a".repeat(250))));
        assert!(long.to_string_lossy().starts_with(r"\\?\C:\"));
    }

    #[test]
    fn image_path_matches_substr_handles_case_and_slashes() {
        assert!(image_path_matches_substr(
            r"C:\Program Files\CocCoc\Browser\Application\browser.exe",
            "coccoc"
        ));
        assert!(image_path_matches_substr(
            r"C:\Program Files\CocCoc\Browser\Application\browser.exe",
            "COCCOC/BROWSER"
        ));
        assert!(image_path_matches_substr(
            "C:/Program Files/CocCoc/Browser/Application/browser.exe",
            r"coccoc\browser"
        ));
        assert!(!image_path_matches_substr(
            r"C:\Program Files\OtherApp\browser.exe",
            "coccoc"
        ));
        assert!(!image_path_matches_substr("", "coccoc"));
        assert!(!is_process_running_matching(
            "definitely_not_a_running_exe_xyz_999.exe",
            Some("coccoc")
        ));
        assert!(!is_process_running_matching(
            "definitely_not_a_running_exe_xyz_999.exe",
            None
        ));
    }

    #[test]
    fn remap_user_path_edges_case_insensitive_and_non_prefix_match() {
        let cur = env::var("USERNAME").unwrap_or_default();
        assert_eq!(
            remap_user_path(Path::new(r"C:\Users\bob\Documents"), "BOB"),
            PathBuf::from(format!(r"C:\Users\{cur}\Documents"))
        );
        // Must NOT match C:\Users\Bob2 when old_username is Bob!
        assert_eq!(
            remap_user_path(Path::new(r"C:\Users\Bob2\Documents"), "Bob"),
            PathBuf::from(r"C:\Users\Bob2\Documents")
        );
        // Must NOT touch non-Users roots
        assert_eq!(
            remap_user_path(Path::new(r"D:\Projects\App"), "Bob"),
            PathBuf::from(r"D:\Projects\App")
        );
    }

    #[test]
    fn expand_env_vars_leaves_unknown_intact_and_parsers_handle_bad_json() {
        assert_eq!(
            expand_env_vars(r"C:\Data\%DEFINITELY_MISSING_VAR_XYZ%\sub"),
            r"C:\Data\%DEFINITELY_MISSING_VAR_XYZ%\sub"
        );
        let base = env::temp_dir().join(format!("rr_win_bad_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let bad = base.join("bad.json");
        fs::write(&bad, b"{not valid json").unwrap();
        assert!(parse_scoop_packages(&bad).is_empty());
        assert!(parse_choco_packages(&bad).is_empty());
        assert!(parse_scoop_packages(&base.join("missing.json")).is_empty());
        assert!(parse_choco_packages(&base.join("missing.json")).is_empty());
        assert!(disk_free_bytes(&base.join("missing_subdir_xyz")).is_some());
        assert!(disk_free_bytes(Path::new("")).is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn expand_env_vars_multiple_placeholders_and_merge_empty_lists() {
        if let Ok(up) = env::var("USERPROFILE") {
            let expanded = expand_env_vars(r"%USERPROFILE%\a;%userprofile%\b");
            assert_eq!(expanded, format!(r"{up}\a;{up}\b"));
        }
        assert_eq!(merge_path_entries("", r"C:\Bin;c:\bin\"), r"C:\Bin");
        assert_eq!(merge_path_entries(r"D:\App", ""), r"D:\App");
        assert_eq!(merge_path_entries("", ""), "");
    }

    #[test]
    fn reserved_device_names_exhaustive_across_validators() {
        for dev in [
            "CON",
            "prn",
            "Aux",
            "nul",
            "COM1",
            "com9",
            "LPT1",
            "lpt9",
            "con.txt",
            "lpt1.json",
            "foo ",
            "bar.",
        ] {
            assert!(
                validate_single_segment_name(dev).is_err(),
                "segment validator must reject {dev}"
            );
            assert!(
                validate_manifest_subdir(&format!("Sub/{dev}")).is_err(),
                "subdir validator must reject {dev}"
            );
        }
        assert!(validate_manifest_subdir("").is_err());
        assert!(validate_manifest_subdir("   ").is_err());
        assert!(validate_manifest_subdir(r"Apps\VSCode").is_ok());
    }

    #[test]
    fn cli_id_and_custom_restore_path_validators_block_injection_and_unsafe_targets() {
        assert!(validate_safe_cli_id("ms-vscode.cpptools").is_ok());
        assert!(validate_safe_cli_id("main/ripgrep").is_ok());
        assert!(validate_safe_cli_id("rust-lang.rust-analyzer@0.4.0").is_ok());
        assert!(validate_safe_cli_id("pkg & calc.exe").is_err());
        assert!(validate_safe_cli_id("pkg|whoami").is_err());
        assert!(validate_safe_cli_id("-flag").is_err());
        assert!(validate_safe_cli_id("../evil").is_err());
        assert!(validate_safe_cli_id("%COMSPEC%").is_err());

        assert!(validate_custom_restore_path(Path::new(r"D:\Tools\MyApp")).is_ok());
        assert!(validate_custom_restore_path(Path::new(r"\\server\share\dir")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"relative\dir")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"C:\")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"C:\Windows\System32")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"D:\Temp\CON\sub")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"D:\Temp\..\Other")).is_err());

        let unicode_outside = PathBuf::from(r"C:\Users\Đạt\Docs");
        assert_eq!(
            remap_user_path(&unicode_outside, "LongerUsername"),
            unicode_outside
        );
        assert_eq!(
            remap_user_path(Path::new(r"D:\Temp\CON\sub"), "OldUser"),
            PathBuf::from(r"D:\Temp\CON\sub")
        );
        assert!(validate_custom_restore_path(Path::new(r"C:\Program Files\App")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"C:\ProgramData\App")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"C:\Users")).is_err());
        assert!(validate_custom_restore_path(Path::new(r"C:\Users\Someone\Docs")).is_ok());

        let deep = format!("C:/{}", "a".repeat(250));
        let long_p = to_long_path(Path::new(&deep));
        let long_s = long_p.to_string_lossy();
        assert!(long_s.starts_with(r"\\?\C:\"));
        assert!(!long_s[4..].contains('/'));
    }

    #[test]
    fn installed_apps_csv_escapes_quotes_commas_and_preserves_unicode() {
        let apps = vec![
            InstalledAppEntry {
                display_name: "Alpha, \"Pro\"".into(),
                display_version: "1.2.3".into(),
                publisher: "Acme, Inc.".into(),
                install_date: "20261201".into(),
                install_location: r"C:\Program Files\Alpha".into(),
            },
            InstalledAppEntry {
                display_name: "Công cụ Đạt".into(),
                display_version: "2.0".into(),
                publisher: "日本語 Co.".into(),
                install_date: String::new(),
                install_location: r"D:\Tools\Đạt".into(),
            },
        ];

        let csv = format_installed_apps_csv(&apps);
        let expected = concat!(
            "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\",\"InstallLocation\"\r\n",
            "\"Alpha, \"\"Pro\"\"\",\"1.2.3\",\"Acme, Inc.\",\"20261201\",\"C:\\Program Files\\Alpha\"\r\n",
            "\"Công cụ Đạt\",\"2.0\",\"日本語 Co.\",\"\",\"D:\\Tools\\Đạt\"\r\n",
        );
        assert_eq!(csv, expected);

        let empty_csv = format_installed_apps_csv(&[]);
        assert_eq!(
            empty_csv,
            "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\",\"InstallLocation\"\r\n"
        );
    }

    #[test]
    fn installed_apps_txt_aligns_columns_and_sanitizes_control_whitespace() {
        let apps = vec![
            InstalledAppEntry {
                display_name: "7-Zip\n24".into(),
                display_version: "24.08".into(),
                publisher: "Igor\tPavlov".into(),
                install_date: "20260101".into(),
                install_location: String::new(),
            },
            InstalledAppEntry {
                display_name: "Super Long Application Name".into(),
                display_version: "1.0".into(),
                publisher: "Đạt".into(),
                install_date: "20260102".into(),
                install_location: r"C:\Apps\Super".into(),
            },
        ];

        let txt = format_installed_apps_txt(&apps);
        assert!(txt.contains("\r\n"));
        let lines: Vec<&str> = txt.split("\r\n").collect();
        assert_eq!(lines.len(), 5); // header, separator, 2 rows, trailing empty after final CRLF
        assert_eq!(lines[4], "");
        assert!(lines[0].starts_with("DisplayName"));
        assert!(lines[0].contains("InstallLocation"));
        assert!(lines[1].starts_with("---"));
        assert!(lines[2].starts_with("7-Zip 24"));
        assert!(lines[2].contains("Igor Pavlov"));
        assert!(lines[3].contains(r"C:\Apps\Super"));
        // Verify DisplayVersion column starts at identical character offset on header, sep, and rows.
        let hdr_pos = lines[0].find("DisplayVersion").unwrap();
        assert_eq!(lines[2].find("24.08").unwrap(), hdr_pos);
        assert_eq!(lines[3].find("1.0").unwrap(), hdr_pos);
        // Trailing empty InstallLocation must not leave trailing spaces.
        assert_eq!(lines[2], lines[2].trim_end());

        let empty_txt = format_installed_apps_txt(&[]);
        let empty_lines: Vec<&str> = empty_txt.split("\r\n").collect();
        assert_eq!(empty_lines.len(), 3);
        assert_eq!(empty_lines[2], "");
    }

    #[test]
    fn installed_apps_dedup_and_sort_is_case_insensitive() {
        let raw = vec![
            InstalledAppEntry {
                display_name: "  ".into(),
                display_version: "0.0".into(),
                publisher: String::new(),
                install_date: String::new(),
                install_location: String::new(),
            },
            InstalledAppEntry {
                display_name: "zeta".into(),
                display_version: "1.0".into(),
                publisher: String::new(),
                install_date: String::new(),
                install_location: String::new(),
            },
            InstalledAppEntry {
                display_name: " Alpha ".into(),
                display_version: "2.0".into(),
                publisher: "First".into(),
                install_date: String::new(),
                install_location: String::new(),
            },
            InstalledAppEntry {
                display_name: "alpha".into(),
                display_version: "3.0".into(),
                publisher: "Duplicate".into(),
                install_date: String::new(),
                install_location: String::new(),
            },
        ];

        let sorted = dedup_and_sort_installed_apps(raw);
        assert_eq!(sorted.len(), 2);
        assert_eq!(sorted[0].display_name, "Alpha");
        assert_eq!(sorted[0].publisher, "First");
        assert_eq!(sorted[1].display_name, "zeta");
    }
}
