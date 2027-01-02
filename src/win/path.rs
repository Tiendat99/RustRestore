use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};

use super::registry::reg_query_string;
use super::{to_wide, TEMP_SEQ};

/// Replace characters disallowed in Windows filenames and trim trailing spaces/dots.
pub fn safe_file_stem(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = replaced.trim_end_matches([' ', '.']).trim_start();
    if trimmed.is_empty() || is_windows_reserved_name(trimmed) {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn read_text_no_bom(path: &Path) -> std::io::Result<String> {
    let text = fs::read_to_string(path)?;
    if let Some(rest) = text.strip_prefix('\u{FEFF}') {
        Ok(rest.to_string())
    } else {
        Ok(text)
    }
}

/// Atomically write `bytes` to `path` via a same-directory temp file, `sync_all`, and rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create dir {}", parent.display()))?;
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("data");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);

    let write_res: Result<()> = (|| {
        let mut f =
            File::create(&tmp_path).with_context(|| format!("create {}", tmp_path.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.permissions().readonly() {
            let mut perms = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }

    let mut last_err = None;
    for attempt in 0..3u8 {
        match fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(e)
                if attempt < 2
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Other
                    ) =>
            {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(e).with_context(|| format!("atomic rename to {}", path.display()));
            }
        }
    }
    let _ = fs::remove_file(&tmp_path);
    Err(last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("atomic rename failed")))
    .with_context(|| format!("atomic rename to {}", path.display()))
}

/// Generate a collision-free temporary file/directory path under `std::env::temp_dir()`.
pub fn unique_temp_path(prefix: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!("{prefix}_{}_{ts}_{seq}", std::process::id()))
}

pub fn windows_root_dir() -> PathBuf {
    if let Some(sr) = env::var_os("SystemRoot").or_else(|| env::var_os("WINDIR")) {
        let p = PathBuf::from(sr);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    PathBuf::from(format!("{}\\Windows", drive.trim_end_matches(['\\', '/'])))
}

/// Resolve the dynamic Windows hosts directory (`%SystemRoot%\System32\drivers\etc`).
pub fn hosts_dir_path() -> PathBuf {
    windows_root_dir()
        .join("System32")
        .join("drivers")
        .join("etc")
}

/// Resolve the dynamic Windows hosts file (`%SystemRoot%\System32\drivers\etc\hosts`).
pub fn hosts_file_path() -> PathBuf {
    hosts_dir_path().join("hosts")
}

/// Return existing or standard Program Files roots resolved from environment variables.
pub fn program_files_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramW6432", "ProgramFiles"] {
        if let Some(v) = env::var_os(var) {
            let p = PathBuf::from(v);
            if !p.as_os_str().is_empty()
                && !out.iter().any(|e: &PathBuf| {
                    e.to_string_lossy()
                        .eq_ignore_ascii_case(&p.to_string_lossy())
                })
            {
                out.push(p);
            }
        }
    }
    out
}

/// Resolve the system `powershell.exe` path explicitly to prevent binary hijacking from the app folder.
pub fn powershell_exe_path() -> PathBuf {
    #[cfg(windows)]
    {
        let candidate = windows_root_dir()
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

/// Prefix deep Windows paths (> 240 UTF-16 code units) with `\\?\` or `\\?\UNC\` so Win32 file APIs handle >260 chars.
pub fn to_long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide_len = path.as_os_str().encode_wide().count();
        let s = path.to_string_lossy();
        if wide_len <= 240 || s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
            return path.to_path_buf();
        }
        let norm = if s.contains('/') {
            std::borrow::Cow::Owned(s.replace('/', "\\"))
        } else {
            std::borrow::Cow::Borrowed(s.as_ref())
        };
        if let Some(unc) = norm.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{unc}"));
        }
        if path.is_absolute() {
            return PathBuf::from(format!(r"\\?\{norm}"));
        }
    }
    path.to_path_buf()
}

/// Check whether a path segment matches a Windows reserved DOS device name (with or without extension).
pub fn is_windows_reserved_name(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches([' ', '.']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_segment(seg: &str, raw_full: &str) -> Result<()> {
    if seg.is_empty() || seg == "." || seg == ".." {
        bail!("Unsafe relative segment in path: {raw_full}");
    }
    if seg.ends_with(' ') || seg.ends_with('.') || seg.chars().any(|c| c.is_control()) {
        bail!("Invalid trailing/control characters in path segment: {raw_full}");
    }
    if seg
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        bail!("Invalid Windows filename characters in path: {raw_full}");
    }
    if is_windows_reserved_name(seg) {
        bail!("Reserved Windows device name in path: {raw_full}");
    }
    Ok(())
}

/// Validate a POSIX-style relative archive path (`/` separators only; rejects traversal, drive letters, and reserved names).
pub fn validate_safe_rel_path(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') || rel.contains(':') {
        bail!("Unsafe archive entry path: {rel}");
    }
    let mut clean = PathBuf::new();
    for seg in rel.split('/') {
        validate_segment(seg, rel)?;
        clean.push(seg);
    }
    for comp in clean.components() {
        if !matches!(comp, Component::Normal(_)) {
            bail!("Disallowed path component in archive: {rel}");
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("Empty relative archive path");
    }
    Ok(clean)
}

/// Validate a manifest `subdir` (`/` or `\` allowed, no traversal, no drive/UNC root, no reserved names).
pub fn validate_manifest_subdir(subdir: &str) -> Result<PathBuf> {
    if subdir.is_empty()
        || subdir.starts_with('/')
        || subdir.starts_with('\\')
        || subdir.contains(':')
    {
        bail!("Unsafe manifest subdir: {subdir}");
    }
    let mut clean = PathBuf::new();
    for seg in subdir.split(['/', '\\']) {
        validate_segment(seg, subdir)?;
        clean.push(seg);
    }
    for comp in clean.components() {
        if !matches!(comp, Component::Normal(_)) {
            bail!("Disallowed subdir component: {subdir}");
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("Empty manifest subdir");
    }
    Ok(clean)
}

/// Validate a single folder/file name (`target_name` for AppData, etc.).
pub fn validate_single_segment_name(name: &str) -> Result<()> {
    if name.contains('/') || name.contains('\\') || name.contains(':') {
        bail!("Multi-segment or rooted target_name rejected: {name}");
    }
    validate_segment(name, name)
}

/// Validate a package/extension identifier before passing to `cmd /c` or package managers.
pub fn validate_safe_cli_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 256 {
        bail!("Invalid package/extension identifier length");
    }
    if id.starts_with('-') || id.starts_with('/') || id.starts_with('.') || id.contains("..") {
        bail!("Unsafe package/extension identifier prefix/traversal: {id}");
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | '@' | '+' | ':'))
    {
        bail!("Disallowed characters in package/extension identifier: {id}");
    }
    Ok(())
}

/// Validate a custom restore target path against UNC/device paths, traversal, reserved names, and system roots.
pub fn validate_custom_restore_path(path: &Path) -> Result<()> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        bail!("Custom restore path cannot be empty");
    }
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        bail!("UNC or device paths are not allowed as restore targets: {raw}");
    }
    if !path.is_absolute() {
        bail!("Relative restore target rejected: {raw}");
    }
    let mut normal_depth = 0usize;
    let mut first_normal_lower: Option<String> = None;
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => match p.kind() {
                std::path::Prefix::Disk(_) => {}
                _ => bail!("Disallowed path prefix in restore target: {raw}"),
            },
            Component::RootDir => {}
            Component::Normal(os) => {
                normal_depth += 1;
                let seg = os
                    .to_str()
                    .with_context(|| format!("Non-UTF-8 segment in restore target: {raw}"))?;
                validate_segment(seg, &raw)?;
                if first_normal_lower.is_none() {
                    first_normal_lower = Some(seg.to_ascii_lowercase());
                }
            }
            Component::CurDir | Component::ParentDir => {
                bail!("Disallowed traversal component in restore target: {raw}");
            }
        }
    }
    if normal_depth == 0 {
        bail!("Refusing to restore directly to drive root: {raw}");
    }
    if matches!(
        first_normal_lower.as_deref(),
        Some("windows" | "program files" | "program files (x86)" | "programdata")
    ) {
        bail!("Refusing to restore into protected Windows/program directory: {raw}");
    }
    if normal_depth == 1 && matches!(first_normal_lower.as_deref(), Some("users")) {
        bail!("Refusing to restore directly into Users root directory: {raw}");
    }
    let raw_low = raw
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_ascii_lowercase();
    let mut protected = vec![windows_root_dir(), program_data()];
    protected.extend(program_files_dirs());
    for root in protected {
        let p_low = root
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_ascii_lowercase();
        if !p_low.is_empty() && (raw_low == p_low || raw_low.starts_with(&format!("{p_low}\\"))) {
            bail!("Refusing to restore directly into protected system path: {raw}");
        }
    }
    Ok(())
}

pub fn user_profile() -> PathBuf {
    if let Some(p) = env::var_os("USERPROFILE").map(PathBuf::from) {
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let (Some(hd), Some(hp)) = (env::var_os("HOMEDRIVE"), env::var_os("HOMEPATH")) {
        let joined = PathBuf::from(format!("{}{}", hd.to_string_lossy(), hp.to_string_lossy()));
        if !joined.as_os_str().is_empty() {
            return joined;
        }
    }
    let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    PathBuf::from(format!(
        "{}\\Users\\Default",
        drive.trim_end_matches(['\\', '/'])
    ))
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
    if let Some(v) = env::var_os("ProgramData") {
        let p = PathBuf::from(v);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    PathBuf::from(format!(
        "{}\\ProgramData",
        drive.trim_end_matches(['\\', '/'])
    ))
}

#[cfg(windows)]
fn known_folder_path(reg_value: &str) -> Option<PathBuf> {
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_SavedGames, FOLDERID_Videos, SHGetKnownFolderPath,
    };

    let folder_id: Option<&GUID> = match reg_value {
        "Desktop" => Some(&FOLDERID_Desktop),
        "Personal" => Some(&FOLDERID_Documents),
        "{374DE290-123F-4565-9164-39C4925E467B}" => Some(&FOLDERID_Downloads),
        "My Pictures" => Some(&FOLDERID_Pictures),
        "My Video" => Some(&FOLDERID_Videos),
        "My Music" => Some(&FOLDERID_Music),
        "{4C5C32FF-BB9D-43b0-B5B4-2D72E54EAAA4}" => Some(&FOLDERID_SavedGames),
        _ => None,
    };
    let fid = folder_id?;
    let mut pwstr: *mut u16 = std::ptr::null_mut();
    // SAFETY: Standard `SHGetKnownFolderPath` call; non-null result freed with `CoTaskMemFree`.
    let hr = unsafe { SHGetKnownFolderPath(fid, 0, std::ptr::null_mut(), &mut pwstr) };
    if hr < 0 || pwstr.is_null() {
        return None;
    }
    // SAFETY: `pwstr` is NUL-terminated UTF-16 allocated by Shell32.
    let s = unsafe {
        let mut len = 0usize;
        while *pwstr.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(pwstr, len));
        CoTaskMemFree(pwstr as *const _);
        text
    };
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// Resolve a Windows User Shell Folder via Registry/KnownFolders API, falling back to `USERPROFILE\<fallback>`.
pub fn shell_folder(reg_value: &str, fallback_sub: &str) -> PathBuf {
    if let Some(val) = reg_query_string(
        false,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
        reg_value,
    ) {
        let p = PathBuf::from(expand_env_vars(&val));
        if p.exists() {
            return p;
        }
    }
    #[cfg(windows)]
    if let Some(p) = known_folder_path(reg_value) {
        if p.exists() {
            return p;
        }
    }
    user_profile().join(fallback_sub)
}

pub fn expand_env_vars(input: &str) -> String {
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

/// Return free bytes available to the current user on the volume containing `path`.
pub fn disk_free_bytes(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let mut probe = path.to_path_buf();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        if !probe.exists() {
            return None;
        }
        let pw = to_wide(&probe.to_string_lossy());
        let mut avail = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        // SAFETY: `pw` is NUL-terminated UTF-16 path; outputs are valid mutable `u64` pointers.
        let ok = unsafe { GetDiskFreeSpaceExW(pw.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok != 0 {
            Some(avail)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Merge semicolon-separated PATH lists, deduplicating case-insensitively and ignoring trailing slashes.
pub fn merge_path_entries(existing: &str, incoming: &str) -> String {
    fn norm_path_key(seg: &str) -> String {
        let trimmed = seg.trim();
        let bytes = trimmed.as_bytes();
        // Keep `C:\` distinct from empty strip, otherwise trim trailing `\` / `/`
        let stripped =
            if bytes.len() == 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
                trimmed
            } else {
                trimmed.trim_end_matches(['\\', '/'])
            };
        stripped.replace('/', "\\").to_ascii_lowercase()
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in existing.split(';').chain(incoming.split(';')) {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        let key = norm_path_key(entry);
        if !key.is_empty() && seen.insert(key) {
            out.push(entry.to_string());
        }
    }
    out.join(";")
}

/// Map an old `<Drive>:\Users\<old_user>\...` path to current `%USERPROFILE%\...` if username or profile root changed.
pub fn remap_user_path(original: &Path, old_username: &str) -> PathBuf {
    if old_username.is_empty() {
        return original.to_path_buf();
    }
    let current_profile = user_profile();
    let orig_str = original.to_string_lossy();
    let bytes = orig_str.as_bytes();

    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let after_drive = &orig_str[3..];
        let users_prefix = format!(r"Users\{}", old_username);
        let users_prefix_slash = format!("Users/{}", old_username);
        let matched_len = if let Some(cand) = after_drive.get(..users_prefix.len()) {
            if cand.eq_ignore_ascii_case(&users_prefix)
                || cand.eq_ignore_ascii_case(&users_prefix_slash)
            {
                let next_ch = after_drive.as_bytes().get(users_prefix.len()).copied();
                if next_ch.is_none() || next_ch == Some(b'\\') || next_ch == Some(b'/') {
                    Some(3 + users_prefix.len())
                } else {
                    None
                }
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
