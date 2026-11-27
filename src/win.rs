use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetPackage {
    pub id: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PackageSource {
    Winget,
    Scoop,
    Chocolatey,
}

impl PackageSource {
    pub fn label(self) -> &'static str {
        match self {
            PackageSource::Winget => "Winget",
            PackageSource::Scoop => "Scoop",
            PackageSource::Chocolatey => "Choco",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPackage {
    pub source: PackageSource,
    pub id: String,
    pub version: Option<String>,
    pub extra: Option<String>,
}

impl AppPackage {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.label(), self.id)
    }

    pub fn display_label(&self) -> String {
        match &self.extra {
            Some(ex) if !ex.is_empty() => format!("[{}] {} ({})", self.source.label(), self.id, ex),
            _ => format!("[{}] {}", self.source.label(), self.id),
        }
    }
}

/// Create a `Command` that never flashes a console window when launched from a Windows GUI app.
pub fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Convert a Rust `&str` to a NUL-terminated UTF-16 vector for Win32 `*W` APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decode a NUL-terminated UTF-16 buffer into a Rust `String`.
pub fn from_wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Open a native Windows Folder Browser dialog.
pub fn browse_folder(owner: isize, title: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree};
        use windows_sys::Win32::UI::Shell::{
            SHBrowseForFolderW, SHGetPathFromIDListW, BIF_EDITBOX, BIF_NEWDIALOGSTYLE,
            BIF_RETURNONLYFSDIRS, BROWSEINFOW,
        };

        unsafe {
            // COINIT_APARTMENTTHREADED = 2 (required for BIF_NEWDIALOGSTYLE)
            let _ = CoInitializeEx(std::ptr::null(), 2);
            let title_w = to_wide(title);
            let mut disp = [0u16; 260];
            let bi = BROWSEINFOW {
                hwndOwner: owner as _,
                pidlRoot: std::ptr::null_mut(),
                pszDisplayName: disp.as_mut_ptr(),
                lpszTitle: title_w.as_ptr(),
                ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
                lpfn: None,
                lParam: 0,
                iImage: 0,
            };
            let pidl = SHBrowseForFolderW(&bi);
            if pidl.is_null() {
                return None;
            }
            let mut path_buf = [0u16; 1024];
            let ok = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
            CoTaskMemFree(pidl as *const _);
            if ok != 0 {
                let s = from_wide_buf(&path_buf);
                if !s.is_empty() {
                    return Some(PathBuf::from(s));
                }
            }
        }
    }
    None
}

/// Open a native Windows Open File dialog with a custom "All Files" filter label.
pub fn browse_file_with_filter(
    owner: isize,
    title: &str,
    all_files_label: &str,
) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };

        unsafe {
            let mut file_buf = [0u16; 1024];
            let filter_str = format!("{all_files_label}\0*.*\0");
            let filter_w = to_wide(&filter_str);
            let title_w = to_wide(title);
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
            ofn.hwndOwner = owner as _;
            ofn.lpstrFilter = filter_w.as_ptr();
            ofn.lpstrFile = file_buf.as_mut_ptr();
            ofn.nMaxFile = file_buf.len() as u32;
            ofn.lpstrTitle = title_w.as_ptr();
            ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
            if GetOpenFileNameW(&mut ofn) != 0 {
                let s = from_wide_buf(&file_buf);
                if !s.is_empty() {
                    return Some(PathBuf::from(s));
                }
            }
        }
    }
    None
}

/// Open a native Windows Open File dialog.
#[allow(dead_code)]
pub fn browse_file(owner: isize, title: &str) -> Option<PathBuf> {
    browse_file_with_filter(owner, title, "All Files (*.*)")
}

/// Returns true if the current process is running with Administrator privileges.
pub fn is_admin() -> bool {
    hidden_cmd("net")
        .arg("session")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn user_profile() -> PathBuf {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default"))
}

pub fn appdata_roaming() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile().join("AppData").join("Roaming"))
}

pub fn appdata_local() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile().join("AppData").join("Local"))
}

pub fn program_data() -> PathBuf {
    env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

/// Resolve a Windows User Shell Folder from registry, falling back to USERPROFILE\<fallback>.
pub fn shell_folder(reg_value: &str, fallback_sub: &str) -> PathBuf {
    if let Ok(out) = hidden_cmd("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
            "/v",
            reg_value,
        ])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.contains(reg_value) {
                    let parts: Vec<&str> = line.splitn(3, "REG_").collect();
                    if parts.len() == 2 {
                        if let Some((_, val)) = parts[1].split_once(char::is_whitespace) {
                            let expanded = expand_env_vars(val.trim());
                            let p = PathBuf::from(expanded);
                            if p.exists() {
                                return p;
                            }
                        }
                    }
                }
            }
        }
    }
    user_profile().join(fallback_sub)
}

fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        if let Some(end) = after_start.find('%') {
            let var_name = &after_start[..end];
            if !var_name.is_empty() {
                if let Ok(val) = env::var(var_name) {
                    out.push_str(&val);
                    rest = &after_start[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after_start[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Run a PowerShell script via a temporary UTF-8 BOM .ps1 file so Unicode paths work cleanly.
pub fn run_ps(script: &str) -> Result<(bool, String)> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_path = env::temp_dir().join(format!("backup_tool_{}_{}.ps1", std::process::id(), ts));

    let full_script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\r\n\
         $OutputEncoding = [System.Text.Encoding]::UTF8\r\n\
         {}\r\n",
        script
    );

    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(full_script.as_bytes());
    fs::write(&temp_path, &bytes).context("Failed to write temporary PowerShell script")?;

    let output = hidden_cmd("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&temp_path)
        .output();

    let _ = fs::remove_file(&temp_path);

    let out = output.context("Failed to launch powershell.exe")?;
    let mut combined = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !err.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&err);
    }

    Ok((out.status.success(), combined))
}

/// Escape single quotes for PowerShell single-quoted string literals.
pub fn ps_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

/// Check whether a process (e.g. "brave.exe") is currently running.
pub fn is_process_running(exe_name: &str) -> bool {
    let filter = format!("IMAGENAME eq {}", exe_name);
    hidden_cmd("tasklist")
        .args(["/FI", &filter, "/NH"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains(&exe_name.to_ascii_lowercase())
        })
        .unwrap_or(false)
}

/// Check if `winget` CLI is available.
pub fn has_winget() -> bool {
    hidden_cmd("winget")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Check if `scoop` CLI is available.
pub fn has_scoop() -> bool {
    hidden_cmd("cmd")
        .args(["/c", "scoop", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Check if `choco` (Chocolatey) CLI is available.
pub fn has_choco() -> bool {
    hidden_cmd("cmd")
        .args(["/c", "choco", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Parse packages from `winget export` JSON output.
pub fn parse_winget_packages(json_path: &Path) -> Vec<WingetPackage> {
    let Ok(content) = fs::read_to_string(json_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut result = Vec::new();

    if let Some(sources) = root.get("Sources").and_then(|s| s.as_array()) {
        for source in sources {
            if let Some(pkgs) = source.get("Packages").and_then(|p| p.as_array()) {
                for pkg in pkgs {
                    if let Some(id) = pkg.get("PackageIdentifier").and_then(|v| v.as_str()) {
                        if seen.insert(id.to_string()) {
                            let version = pkg
                                .get("Version")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                            result.push(WingetPackage {
                                id: id.to_string(),
                                version,
                            });
                        }
                    }
                }
            }
        }
    }

    result.sort_by_key(|a| a.id.to_ascii_lowercase());
    result
}

/// Parse packages from `scoop export` JSON output (`ScoopApps.json`).
pub fn parse_scoop_packages(json_path: &Path) -> Vec<AppPackage> {
    let Ok(content) = fs::read_to_string(json_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(content.trim_start_matches('\u{FEFF}')) else {
        return Vec::new();
    };
    let Some(apps) = root.get("apps").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for app in apps {
        let Some(name) = app.get("Name").and_then(|v| v.as_str()) else {
            continue;
        };
        if name.trim().is_empty() || !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let version = app
            .get("Version")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let bucket = app
            .get("Source")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        out.push(AppPackage {
            source: PackageSource::Scoop,
            id: name.to_string(),
            version,
            extra: bucket,
        });
    }
    out.sort_by_key(|a| a.id.to_ascii_lowercase());
    out
}

/// Parse Chocolatey packages from `ChocoApps.json` (array of `{id, version}`).
pub fn parse_choco_packages(json_path: &Path) -> Vec<AppPackage> {
    let Ok(content) = fs::read_to_string(json_path) else {
        return Vec::new();
    };
    let Ok(items) =
        serde_json::from_str::<Vec<WingetPackage>>(content.trim_start_matches('\u{FEFF}'))
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for pkg in items {
        if pkg.id.trim().is_empty() || !seen.insert(pkg.id.to_ascii_lowercase()) {
            continue;
        }
        out.push(AppPackage {
            source: PackageSource::Chocolatey,
            id: pkg.id,
            version: pkg.version,
            extra: None,
        });
    }
    out.sort_by_key(|a| a.id.to_ascii_lowercase());
    out
}

/// Open a folder in Windows Explorer.
pub fn open_in_explorer(path: &Path) {
    let _ = Command::new("explorer").arg(path).spawn();
}

/// Map an old `<Drive>:\Users\<old_user>\...` path to current `%USERPROFILE%\...` if username or profile root changed.
pub fn remap_user_path(original: &Path, old_username: &str) -> PathBuf {
    if old_username.is_empty() {
        return original.to_path_buf();
    }
    let current_profile = user_profile();
    let orig_str = original.to_string_lossy();
    let bytes = orig_str.as_bytes();

    // Match `<Drive>:\Users\<old_username>` (or `<Drive>:/Users/<old_username>`) case-insensitively.
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let after_drive = &orig_str[3..];
        let users_prefix = format!(r"Users\{}", old_username);
        let users_prefix_slash = format!("Users/{}", old_username);
        let matched_len = if after_drive.len() >= users_prefix.len()
            && (after_drive[..users_prefix.len()].eq_ignore_ascii_case(&users_prefix)
                || after_drive[..users_prefix_slash.len()]
                    .eq_ignore_ascii_case(&users_prefix_slash))
        {
            let next_ch = after_drive.as_bytes().get(users_prefix.len()).copied();
            if next_ch.is_none() || next_ch == Some(b'\\') || next_ch == Some(b'/') {
                Some(3 + users_prefix.len())
            } else {
                None
            }
        } else {
            None
        };

        if let Some(prefix_len) = matched_len {
            let old_root = &orig_str[..prefix_len];
            let curr_prof_str = current_profile.to_string_lossy();
            if old_root.eq_ignore_ascii_case(&curr_prof_str) {
                return original.to_path_buf();
            }
            let rest = orig_str[prefix_len..].trim_start_matches(['\\', '/']);
            if rest.is_empty() {
                return current_profile;
            }
            return current_profile.join(rest);
        }
    }

    original.to_path_buf()
}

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
    use super::*;

    #[test]
    fn parse_winget_packages_extracts_unique_sorted_ids() {
        let tmp = env::temp_dir().join(format!("winget_test_{}.json", std::process::id()));
        let sample = r#"{
            "Sources": [{
                "Packages": [
                    { "PackageIdentifier": "Valve.Steam", "Version": "2.10" },
                    { "PackageIdentifier": "7zip.7zip" },
                    { "PackageIdentifier": "Valve.Steam" }
                ]
            }]
        }"#;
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
            assert_eq!(
                expand_env_vars(r"%UserProfile%\Downloads"),
                format!(r"{}\Downloads", profile)
            );
        }
        if let Ok(local) = env::var("LOCALAPPDATA") {
            assert_eq!(
                expand_env_vars(r"%localappdata%\Programs"),
                format!(r"{}\Programs", local)
            );
        }
        if let Ok(roaming) = env::var("APPDATA") {
            assert_eq!(
                expand_env_vars(r"%AppData%\Code"),
                format!(r"{}\Code", roaming)
            );
        }
        if let Ok(sysroot) = env::var("SystemRoot") {
            assert_eq!(
                expand_env_vars(r"%SYSTEMROOT%\System32"),
                format!(r"{}\System32", sysroot)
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

        let non_c_user = Path::new(r"D:\Users\OldUser_Test_XYZ\Desktop");
        assert_eq!(
            remap_user_path(non_c_user, "OldUser_Test_XYZ"),
            user_profile().join("Desktop")
        );

        // Prefix boundary: OldUser_Test_XYZ2 must not match OldUser_Test_XYZ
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
}
