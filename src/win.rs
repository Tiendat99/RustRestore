use std::collections::HashSet;
use std::env;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn decode_console_bytes(bytes: &[u8]) -> String {
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.trim().to_string();
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
        if let Ok(len) = i32::try_from(bytes.len()) {
            if len > 0 {
                // SAFETY: Queries wide buffer size using valid byte slice and CP_OEMCP.
                let needed = unsafe {
                    MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0)
                };
                if needed > 0 {
                    let mut wide = vec![0u16; needed as usize];
                    // SAFETY: `wide` is allocated to exact `needed` code units returned above.
                    let written = unsafe {
                        MultiByteToWideChar(
                            CP_OEMCP,
                            0,
                            bytes.as_ptr(),
                            len,
                            wide.as_mut_ptr(),
                            needed,
                        )
                    };
                    if written > 0 {
                        return String::from_utf16_lossy(&wide[..written as usize])
                            .trim()
                            .to_string();
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).trim().to_string()
}

fn read_pipe_bounded<R: std::io::Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.len() < max_bytes {
                    let room = max_bytes - out.len();
                    out.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
        }
    }
    out
}

#[cfg(windows)]
struct ChildJobGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl ChildJobGuard {
    fn attach(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // SAFETY: Standard Win32 Job Object setup tying child tree lifetime to handle close.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let proc_h = child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
            if AssignProcessToJobObject(job, proc_h) == 0 {
                windows_sys::Win32::Foundation::CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }

    fn terminate_tree(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        if !self.0.is_null() {
            // SAFETY: Valid Job handle from `CreateJobObjectW`.
            unsafe {
                TerminateJobObject(self.0, 1);
                CloseHandle(self.0);
            }
            self.0 = std::ptr::null_mut();
        }
    }
}

#[cfg(windows)]
impl Drop for ChildJobGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Valid Job handle cleaned up on Drop.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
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

/// Run a child command with timeout and cooperative cancellation, returning `(success, exit_code, stdout, stderr)`.
pub fn run_cmd_capture_timeout(
    mut cmd: Command,
    timeout: Duration,
    cancel: Option<&CancelToken>,
) -> Result<(bool, Option<i32>, String, String)> {
    const MAX_PIPE_BYTES: usize = 8 * 1024 * 1024;
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().context("Failed to spawn subprocess")?;

    #[cfg(windows)]
    let mut job = ChildJobGuard::attach(&child);

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || -> Vec<u8> {
        stdout_pipe
            .map(|r| read_pipe_bounded(r, MAX_PIPE_BYTES))
            .unwrap_or_default()
    });
    let err_handle = std::thread::spawn(move || -> Vec<u8> {
        stderr_pipe
            .map(|r| read_pipe_bounded(r, MAX_PIPE_BYTES))
            .unwrap_or_default()
    });

    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().context("try_wait subprocess")? {
            break st;
        }
        let abort_reason = if cancel.is_some_and(CancelToken::is_cancelled) {
            Some("Operation cancelled".to_string())
        } else if start.elapsed() >= timeout {
            Some(format!("Subprocess timed out after {}s", timeout.as_secs()))
        } else {
            None
        };
        if let Some(reason) = abort_reason {
            #[cfg(windows)]
            if let Some(ref mut j) = job {
                j.terminate_tree();
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_handle.join();
            let _ = err_handle.join();
            bail!("{reason}");
        }
        std::thread::sleep(Duration::from_millis(25));
    };

    let out_bytes = out_handle.join().unwrap_or_default();
    let err_bytes = err_handle.join().unwrap_or_default();
    let stdout = decode_console_bytes(&out_bytes);
    let stderr = decode_console_bytes(&err_bytes);
    Ok((status.success(), status.code(), stdout, stderr))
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

#[cfg(windows)]
struct ComInitGuard(bool);

#[cfg(windows)]
impl ComInitGuard {
    unsafe fn enter() -> Self {
        use windows_sys::Win32::System::Com::CoInitializeEx;
        // SAFETY: Initializes COM STA on the current thread; S_OK (0) and S_FALSE (1) require matching CoUninitialize.
        let hr = unsafe { CoInitializeEx(std::ptr::null(), 2) };
        Self(hr == 0 || hr == 1)
    }
}

#[cfg(windows)]
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            use windows_sys::Win32::System::Com::CoUninitialize;
            // SAFETY: Balances a successful CoInitializeEx in `enter()`.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
enum FolderPick {
    Selected(PathBuf),
    Cancelled,
    Unavailable,
}

#[cfg(windows)]
unsafe fn browse_folder_modern(owner: isize, title: &str) -> FolderPick {
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};

    const CLSID_FILE_OPEN_DIALOG: GUID = GUID {
        data1: 0xDC1C_5A9C,
        data2: 0xE88A,
        data3: 0x4DDE,
        data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
    };
    const IID_IFILE_OPEN_DIALOG: GUID = GUID {
        data1: 0xD57C_7288,
        data2: 0xD4AD,
        data3: 0x4768,
        data4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
    };
    const FOS_PICKFOLDERS: u32 = 0x0000_0020;
    const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
    const FOS_PATHMUSTEXIST: u32 = 0x0000_0800;
    const SIGDN_FILESYSPATH: i32 = -2147123200; // 0x80058000

    #[repr(C)]
    struct ComPtr {
        vtbl: *const *const c_void,
    }

    // SAFETY: Standard Win32 COM STA dialog creation; `CoTaskMemFree`, COM `Release`, and `CoUninitialize` are called before returning.
    unsafe {
        let _com_guard = ComInitGuard::enter();
        let mut dlg_raw: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_FILE_OPEN_DIALOG,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_OPEN_DIALOG,
            &mut dlg_raw,
        );
        if hr < 0 || dlg_raw.is_null() {
            return FolderPick::Unavailable;
        }

        let dlg = dlg_raw as *mut ComPtr;
        let vtbl = (*dlg).vtbl;
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*vtbl.add(2));
        let show: unsafe extern "system" fn(*mut c_void, isize) -> i32 =
            std::mem::transmute(*vtbl.add(3));
        let set_options: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
            std::mem::transmute(*vtbl.add(9));
        let get_options: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
            std::mem::transmute(*vtbl.add(10));
        let set_title: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
            std::mem::transmute(*vtbl.add(17));
        let get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(20));

        let mut opts = 0u32;
        let _ = get_options(dlg_raw, &mut opts);
        let _ = set_options(
            dlg_raw,
            opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
        );
        let title_w = to_wide(title);
        let _ = set_title(dlg_raw, title_w.as_ptr());

        let mut res = FolderPick::Cancelled;
        if show(dlg_raw, owner) >= 0 {
            let mut item_raw: *mut c_void = std::ptr::null_mut();
            if get_result(dlg_raw, &mut item_raw) >= 0 && !item_raw.is_null() {
                let item = item_raw as *mut ComPtr;
                let ivtbl = (*item).vtbl;
                let irelease: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*ivtbl.add(2));
                let get_display_name: unsafe extern "system" fn(
                    *mut c_void,
                    i32,
                    *mut *mut u16,
                ) -> i32 = std::mem::transmute(*ivtbl.add(5));
                let mut pwstr: *mut u16 = std::ptr::null_mut();
                if get_display_name(item_raw, SIGDN_FILESYSPATH, &mut pwstr) >= 0
                    && !pwstr.is_null()
                {
                    let mut len = 0usize;
                    while *pwstr.add(len) != 0 {
                        len += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(pwstr, len));
                    CoTaskMemFree(pwstr as *const _);
                    if !s.is_empty() {
                        res = FolderPick::Selected(PathBuf::from(s));
                    }
                }
                irelease(item_raw);
            }
        }
        release(dlg_raw);
        res
    }
}

/// Open a native Windows Folder Browser dialog (modern Explorer `IFileOpenDialog` with `SHBrowseForFolderW` fallback).
pub fn browse_folder(owner: isize, title: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // SAFETY: Runs on the calling STA GUI thread; COM pointers are released before return.
        match unsafe { browse_folder_modern(owner, title) } {
            FolderPick::Selected(p) => return Some(p),
            FolderPick::Cancelled => return None,
            FolderPick::Unavailable => {}
        }
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{
            SHBrowseForFolderW, SHGetPathFromIDListW, BIF_EDITBOX, BIF_NEWDIALOGSTYLE,
            BIF_RETURNONLYFSDIRS, BROWSEINFOW,
        };

        // SAFETY: Standard Win32 fallback shell folder picker; returned PIDL freed via `CoTaskMemFree`.
        unsafe {
            let _com_guard = ComInitGuard::enter();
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

/// Returns true if the current process is running with Administrator privileges via process token elevation.
pub fn is_admin() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        // SAFETY: Queries elevation token of current process and closes handle before returning.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0
                || token.is_null()
            {
                return false;
            }
            let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut elev as *mut TOKEN_ELEVATION).cast::<c_void>(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            );
            CloseHandle(token);
            ok != 0 && elev.TokenIsElevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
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

/// Query a `REG_SZ` or `REG_EXPAND_SZ` registry string via Win32 `RegGetValueW` (zero child processes).
pub fn reg_query_string(hklm: bool, subkey: &str, value_name: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ,
            RRF_RT_REG_SZ,
        };

        let root = if hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let sub_w = to_wide(subkey);
        let val_w = to_wide(value_name);
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut bytes_needed = 0u32;
        // SAFETY: First `RegGetValueW` queries byte length with null data pointer.
        let rc = unsafe {
            RegGetValueW(
                root,
                sub_w.as_ptr(),
                val_w.as_ptr(),
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes_needed,
            )
        };
        if rc != ERROR_SUCCESS || bytes_needed < 2 {
            return None;
        }
        let mut buf = vec![0u16; (bytes_needed as usize).div_ceil(2) + 1];
        let mut actual_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is large enough for `actual_bytes`; `RegGetValueW` writes NUL-terminated UTF-16.
        let rc2 = unsafe {
            RegGetValueW(
                root,
                sub_w.as_ptr(),
                val_w.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast::<c_void>(),
                &mut actual_bytes,
            )
        };
        if rc2 != ERROR_SUCCESS {
            return None;
        }
        let s = from_wide_buf(&buf);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hklm, subkey, value_name);
        None
    }
}

/// Enumerate all `REG_SZ` and `REG_EXPAND_SZ` values in a registry key without expanding `%VAR%` strings.
pub fn reg_enum_string_values(hklm: bool, subkey: &str) -> Result<Vec<(String, String, bool)>> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            KEY_READ, REG_EXPAND_SZ, REG_SZ,
        };

        let root = if hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let sub_w = to_wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: Standard registry open for read-only enumeration, closed via `RegCloseKey`.
        let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc != ERROR_SUCCESS {
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        let mut idx = 0u32;
        let mut name_buf = vec![0u16; 1024];
        let mut data_buf = vec![0u8; 8192];

        loop {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = data_buf.len() as u32;
            let mut val_type = 0u32;
            // SAFETY: Enumerates value at `idx` into owned buffers `name_buf` and `data_buf`.
            let er = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut val_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if er == ERROR_NO_MORE_ITEMS {
                break;
            }
            if er == ERROR_MORE_DATA {
                let mut grew = false;
                if name_len as usize + 2 > name_buf.len() {
                    name_buf.resize(name_len as usize + 256, 0);
                    grew = true;
                }
                if data_len as usize + 4 > data_buf.len() {
                    data_buf.resize(data_len as usize + 1024, 0);
                    grew = true;
                }
                if !grew {
                    if name_buf.len() < 32_768 {
                        name_buf.resize(name_buf.len() * 2, 0);
                    } else if data_buf.len() < 16 * 1024 * 1024 {
                        data_buf.resize(data_buf.len() * 2, 0);
                    } else {
                        break;
                    }
                }
                continue;
            }
            idx += 1;
            if er != ERROR_SUCCESS {
                continue;
            }
            if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let units: Vec<u16> = data_buf[..data_len as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            let val = from_wide_buf(&units);
            if !name.is_empty() {
                out.push((name, val, val_type == REG_EXPAND_SZ));
            }
        }
        // SAFETY: `hkey` was opened by `RegOpenKeyExW` above.
        unsafe { RegCloseKey(hkey) };
        out.sort_by_key(|a| a.0.to_ascii_lowercase());
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = (hklm, subkey);
        Ok(Vec::new())
    }
}

/// Write a `REG_SZ` or `REG_EXPAND_SZ` string value to `HKCU\<subkey>`.
pub fn reg_set_hkcu_string(subkey: &str, name: &str, value: &str, expand_sz: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
            REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let sub_w = to_wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: Opens/creates HKCU subkey for writing and always closes `hkey`.
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            bail!("RegCreateKeyExW({subkey}) failed (code {rc})");
        }
        let name_w = to_wide(name);
        let val_w = to_wide(value);
        let bytes: Vec<u8> = val_w.iter().flat_map(|u| u.to_le_bytes()).collect();
        let ty = if expand_sz { REG_EXPAND_SZ } else { REG_SZ };
        // SAFETY: `bytes` contains the NUL-terminated UTF-16 value for `RegSetValueExW`.
        let wrc = unsafe {
            RegSetValueExW(
                hkey,
                name_w.as_ptr(),
                0,
                ty,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        // SAFETY: `hkey` was opened by `RegCreateKeyExW`.
        unsafe { RegCloseKey(hkey) };
        if wrc != ERROR_SUCCESS {
            bail!("RegSetValueExW({name}) failed (code {wrc})");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (subkey, name, value, expand_sz);
        Ok(())
    }
}

/// Installed application entry read directly from Windows Uninstall registry keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledAppEntry {
    pub display_name: String,
    pub display_version: String,
    pub publisher: String,
    pub install_date: String,
    pub install_location: String,
}

#[cfg(windows)]
struct RegKeyGuard(windows_sys::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Closes a valid registry handle acquired from `RegOpenKeyExW` once on Drop.
            unsafe {
                windows_sys::Win32::System::Registry::RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn reg_open_key_string(
    hkey: windows_sys::Win32::System::Registry::HKEY,
    value_name: &str,
) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};

    let val_w = to_wide(value_name);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut bytes_needed = 0u32;
    // SAFETY: First `RegGetValueW` queries required byte length with null data pointer.
    let rc = unsafe {
        RegGetValueW(
            hkey,
            std::ptr::null(),
            val_w.as_ptr(),
            flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes_needed,
        )
    };
    if rc != ERROR_SUCCESS || bytes_needed < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes_needed as usize).div_ceil(2) + 1];
    let mut actual_bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is large enough for `actual_bytes`; `RegGetValueW` writes NUL-terminated UTF-16.
    let rc2 = unsafe {
        RegGetValueW(
            hkey,
            std::ptr::null(),
            val_w.as_ptr(),
            flags,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut actual_bytes,
        )
    };
    if rc2 != ERROR_SUCCESS {
        return None;
    }
    let s = from_wide_buf(&buf);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(any(windows, test))]
fn dedup_and_sort_installed_apps(apps: Vec<InstalledAppEntry>) -> Vec<InstalledAppEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(apps.len());
    for entry in apps {
        let name = entry.display_name.trim();
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if seen.insert(key) {
            out.push(InstalledAppEntry {
                display_name: name.to_string(),
                ..entry
            });
        }
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    out
}

/// Enumerate installed desktop applications from HKLM (64-bit & 32-bit views) and HKCU Uninstall keys.
pub fn enum_installed_apps() -> Result<Vec<InstalledAppEntry>> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
            KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        };

        const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
        let roots = [
            (
                HKEY_LOCAL_MACHINE,
                UNINSTALL_KEY,
                KEY_READ | KEY_WOW64_64KEY,
            ),
            (
                HKEY_LOCAL_MACHINE,
                UNINSTALL_KEY,
                KEY_READ | KEY_WOW64_32KEY,
            ),
            (HKEY_CURRENT_USER, UNINSTALL_KEY, KEY_READ),
        ];

        let mut entries = Vec::new();
        let mut opened_any = false;
        let mut last_rc = 0u32;

        for (root, subkey, access) in roots {
            let sub_w = to_wide(subkey);
            let mut root_hkey: HKEY = std::ptr::null_mut();
            // SAFETY: Read-only open of Uninstall registry key; owned immediately by `RegKeyGuard`.
            let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, access, &mut root_hkey) };
            if rc != ERROR_SUCCESS || root_hkey.is_null() {
                last_rc = rc;
                continue;
            }
            opened_any = true;
            let _root_guard = RegKeyGuard(root_hkey);

            let mut name_buf = vec![0u16; 256];
            let mut idx = 0u32;
            loop {
                let mut name_len = name_buf.len() as u32;
                // SAFETY: `name_buf` holds `name_len` UTF-16 code units; `root_hkey` is open for `KEY_READ`.
                let er = unsafe {
                    RegEnumKeyExW(
                        root_hkey,
                        idx,
                        name_buf.as_mut_ptr(),
                        &mut name_len,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                };
                if er == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if er == ERROR_MORE_DATA {
                    if name_buf.len() < 4096 {
                        name_buf.resize(name_buf.len() * 2, 0);
                    } else {
                        idx += 1;
                    }
                    continue;
                }
                idx += 1;
                if er != ERROR_SUCCESS || name_len == 0 {
                    continue;
                }
                let end = (name_len as usize).min(name_buf.len());
                let mut sub_key_w = name_buf[..end].to_vec();
                sub_key_w.push(0);

                let mut app_hkey: HKEY = std::ptr::null_mut();
                // SAFETY: `sub_key_w` is NUL-terminated UTF-16; valid `app_hkey` is immediately owned by `RegKeyGuard`.
                let orc = unsafe {
                    RegOpenKeyExW(root_hkey, sub_key_w.as_ptr(), 0, access, &mut app_hkey)
                };
                if orc != ERROR_SUCCESS || app_hkey.is_null() {
                    continue;
                }
                let _app_guard = RegKeyGuard(app_hkey);

                let Some(display_name) = reg_open_key_string(app_hkey, "DisplayName")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                entries.push(InstalledAppEntry {
                    display_name,
                    display_version: reg_open_key_string(app_hkey, "DisplayVersion")
                        .unwrap_or_default(),
                    publisher: reg_open_key_string(app_hkey, "Publisher").unwrap_or_default(),
                    install_date: reg_open_key_string(app_hkey, "InstallDate").unwrap_or_default(),
                    install_location: reg_open_key_string(app_hkey, "InstallLocation")
                        .unwrap_or_default(),
                });
            }
        }

        if !opened_any {
            bail!("failed to open Uninstall registry keys (code {last_rc})");
        }
        Ok(dedup_and_sort_installed_apps(entries))
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

fn csv_escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// Format installed applications as RFC-4180 CSV with CRLF endings matching PowerShell `Export-Csv`.
pub fn format_installed_apps_csv(apps: &[InstalledAppEntry]) -> String {
    let mut out = String::from(
        "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\",\"InstallLocation\"\r\n",
    );
    for app in apps {
        out.push_str(&csv_escape_field(&app.display_name));
        out.push(',');
        out.push_str(&csv_escape_field(&app.display_version));
        out.push(',');
        out.push_str(&csv_escape_field(&app.publisher));
        out.push(',');
        out.push_str(&csv_escape_field(&app.install_date));
        out.push(',');
        out.push_str(&csv_escape_field(&app.install_location));
        out.push_str("\r\n");
    }
    out
}

fn sanitize_table_cell(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            _ => c,
        })
        .collect()
}

/// Format installed applications as an aligned plain-text table with CRLF endings.
pub fn format_installed_apps_txt(apps: &[InstalledAppEntry]) -> String {
    const HEADERS: [&str; 5] = [
        "DisplayName",
        "DisplayVersion",
        "Publisher",
        "InstallDate",
        "InstallLocation",
    ];
    let mut widths = HEADERS.map(str::len);
    let rows: Vec<[String; 5]> = apps
        .iter()
        .map(|a| {
            let row = [
                sanitize_table_cell(&a.display_name),
                sanitize_table_cell(&a.display_version),
                sanitize_table_cell(&a.publisher),
                sanitize_table_cell(&a.install_date),
                sanitize_table_cell(&a.install_location),
            ];
            for (w, cell) in widths.iter_mut().zip(row.iter()) {
                *w = (*w).max(cell.chars().count());
            }
            row
        })
        .collect();

    let mut out = String::new();
    let write_row = |buf: &mut String, cols: [&str; 5], widths: [usize; 5]| {
        let line = format!(
            "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}",
            cols[0],
            cols[1],
            cols[2],
            cols[3],
            cols[4],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
        );
        buf.push_str(line.trim_end());
        buf.push_str("\r\n");
    };

    write_row(&mut out, HEADERS, widths);
    let sep: [String; 5] = widths.map(|w| "-".repeat(w));
    write_row(
        &mut out,
        [
            sep[0].as_str(),
            sep[1].as_str(),
            sep[2].as_str(),
            sep[3].as_str(),
            sep[4].as_str(),
        ],
        widths,
    );
    for row in &rows {
        write_row(
            &mut out,
            [
                row[0].as_str(),
                row[1].as_str(),
                row[2].as_str(),
                row[3].as_str(),
                row[4].as_str(),
            ],
            widths,
        );
    }
    out
}

/// Broadcast `WM_SETTINGCHANGE` (e.g. `"Environment"`) once with a 1s abort-if-hung timeout.
pub fn broadcast_setting_change(area: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{LPARAM, WPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        };
        let area_w = to_wide(area);
        let mut res = 0usize;
        // SAFETY: `area_w` stays valid for the duration of `SendMessageTimeoutW`.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0 as WPARAM,
                area_w.as_ptr() as LPARAM,
                SMTO_ABORTIFHUNG,
                1000,
                &mut res,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = area;
}

/// Notify top-level Windows apps that user fonts changed (`AddFontResourceW` + `WM_FONTCHANGE`).
pub fn register_font_file_live(font_path: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;
        let pw = to_wide(&font_path.to_string_lossy());
        // SAFETY: `pw` is NUL-terminated UTF-16 font path.
        unsafe { AddFontResourceW(pw.as_ptr()) > 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = font_path;
        false
    }
}

pub fn broadcast_font_change() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_FONTCHANGE,
        };
        let mut res = 0usize;
        // SAFETY: `WM_FONTCHANGE` uses zero wParam/lParam.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_FONTCHANGE,
                0,
                0,
                SMTO_ABORTIFHUNG,
                1000,
                &mut res,
            );
        }
    }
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

/// Run a PowerShell script via a temporary UTF-8 BOM .ps1 file with explicit timeout/cancel.
pub fn run_ps_with_timeout(
    script: &str,
    timeout: Duration,
    cancel: Option<&CancelToken>,
) -> Result<(bool, String)> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path =
        env::temp_dir().join(format!("backup_tool_{}_{ts}_{seq}.ps1", std::process::id()));

    let full_script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\r\n\
         $OutputEncoding = [System.Text.Encoding]::UTF8\r\n\
         {}\r\n",
        script
    );

    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(full_script.as_bytes());
    fs::write(&temp_path, &bytes).context("Failed to write temporary PowerShell script")?;

    let ps_exe = powershell_exe_path();
    let mut cmd = hidden_cmd(&ps_exe.to_string_lossy());
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&temp_path);

    let res = run_cmd_capture_timeout(cmd, timeout, cancel);
    let _ = fs::remove_file(&temp_path);

    let (ok, _code, mut combined, err) = res.context("Failed to run powershell.exe")?;
    if !err.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&err);
    }

    Ok((ok, combined))
}

/// Escape single quotes for PowerShell single-quoted string literals.
pub fn ps_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

#[cfg(windows)]
fn for_each_process_entry(mut visit: impl FnMut(u32, &str)) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: Toolhelp process snapshot with properly sized `PROCESSENTRY32W` and `CloseHandle`.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let proc_name = from_wide_buf(&pe.szExeFile);
                visit(pe.th32ProcessID, &proc_name);
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
}

/// Query running processes via Win32 Toolhelp snapshot (<1ms, zero child processes).
pub fn find_running_processes(exe_names: &[&str]) -> Vec<String> {
    if exe_names.is_empty() {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for_each_process_entry(|_, proc_name| {
            for &target in exe_names {
                if proc_name.eq_ignore_ascii_case(target)
                    && seen.insert(target.to_ascii_lowercase())
                {
                    found.push(proc_name.to_string());
                }
            }
        });
        found
    }
    #[cfg(not(windows))]
    {
        let _ = exe_names;
        Vec::new()
    }
}

/// Check whether a process (e.g. "brave.exe") is currently running.
pub fn is_process_running(exe_name: &str) -> bool {
    !find_running_processes(&[exe_name]).is_empty()
}

#[cfg(windows)]
struct ProcessHandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Closes a valid process handle acquired from `OpenProcess` once on Drop.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// Check whether a process image path contains `substr` (case-insensitive, `/` normalized to `\`).
pub(crate) fn image_path_matches_substr(image_path: &str, substr: &str) -> bool {
    let path_norm = image_path.replace('/', "\\").to_lowercase();
    let sub_norm = substr.replace('/', "\\").to_lowercase();
    path_norm.contains(&sub_norm)
}

/// Check whether a process matching `exe_name` is running, optionally requiring its full
/// executable image path to contain `image_path_substr` (case-insensitive).
pub fn is_process_running_matching(exe_name: &str, image_path_substr: Option<&str>) -> bool {
    let Some(substr) = image_path_substr else {
        return is_process_running(exe_name);
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };

        let mut matched = false;
        for_each_process_entry(|pid, proc_name| {
            if matched || !proc_name.eq_ignore_ascii_case(exe_name) {
                return;
            }
            // SAFETY: Opens target PID with query-limited access; wrapped in `ProcessHandleGuard` for cleanup.
            let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if proc_h.is_null() {
                return;
            }
            let guard = ProcessHandleGuard(proc_h);
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            // SAFETY: `guard.0` is a valid open process handle and `buf`/`len` describe a writable UTF-16 buffer.
            let ok = unsafe {
                QueryFullProcessImageNameW(guard.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
            };
            if ok != 0 {
                let n = (len as usize).min(buf.len());
                let image_path = from_wide_buf(&buf[..n]);
                if image_path_matches_substr(&image_path, substr) {
                    matched = true;
                }
            }
        });
        matched
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_name, substr);
        false
    }
}

/// Forcefully terminate processes matching any executable name in `exe_names`, returning count closed.
pub fn terminate_processes(exe_names: &[&str]) -> usize {
    if exe_names.is_empty() {
        return 0;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        };

        let mut killed = 0usize;
        for_each_process_entry(|pid, proc_name| {
            if exe_names.iter().any(|t| proc_name.eq_ignore_ascii_case(t)) {
                // SAFETY: Opens target PID with terminate+sync permissions and closes handle immediately.
                unsafe {
                    let proc_h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
                    if !proc_h.is_null() {
                        if TerminateProcess(proc_h, 1) != 0 {
                            WaitForSingleObject(proc_h, 2000);
                            killed += 1;
                        }
                        CloseHandle(proc_h);
                    }
                }
            }
        });
        killed
    }
    #[cfg(not(windows))]
    {
        let _ = exe_names;
        0
    }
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

/// Native Windows WiFi profile list & XML export via dynamically loaded `wlanapi.dll` (locale-independent).
#[cfg(windows)]
pub mod wifi_native {
    use super::*;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const WLAN_PROFILE_GET_PLAINTEXT_KEY: u32 = 4;

    #[repr(C)]
    struct WlanInterfaceInfo {
        interface_guid: GUID,
        interface_description: [u16; 256],
        is_state: u32,
    }

    #[repr(C)]
    struct WlanInterfaceInfoList {
        number_of_items: u32,
        index: u32,
        interface_info: [WlanInterfaceInfo; 1],
    }

    #[repr(C)]
    struct WlanProfileInfo {
        profile_name: [u16; 256],
        flags: u32,
    }

    #[repr(C)]
    struct WlanProfileInfoList {
        number_of_items: u32,
        index: u32,
        profile_info: [WlanProfileInfo; 1],
    }

    type FarProc = unsafe extern "system" fn() -> isize;
    type FnWlanOpenHandle =
        unsafe extern "system" fn(u32, *mut c_void, *mut u32, *mut HANDLE) -> u32;
    type FnWlanCloseHandle = unsafe extern "system" fn(HANDLE, *mut c_void) -> u32;
    type FnWlanFreeMemory = unsafe extern "system" fn(*mut c_void);
    type FnWlanEnumInterfaces =
        unsafe extern "system" fn(HANDLE, *mut c_void, *mut *mut WlanInterfaceInfoList) -> u32;
    type FnWlanGetProfileList = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *mut c_void,
        *mut *mut WlanProfileInfoList,
    ) -> u32;
    type FnWlanGetProfile = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *const u16,
        *mut c_void,
        *mut *mut u16,
        *mut u32,
        *mut u32,
    ) -> u32;
    type FnWlanSetProfile = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        u32,
        *const u16,
        *const u16,
        i32,
        *mut c_void,
        *mut u32,
    ) -> u32;

    struct WlanLib {
        hmod: windows_sys::Win32::Foundation::HMODULE,
        open_handle: FnWlanOpenHandle,
        close_handle: FnWlanCloseHandle,
        free_memory: FnWlanFreeMemory,
        enum_interfaces: FnWlanEnumInterfaces,
        get_profile_list: FnWlanGetProfileList,
        get_profile: FnWlanGetProfile,
        set_profile: Option<FnWlanSetProfile>,
    }

    impl Drop for WlanLib {
        fn drop(&mut self) {
            if !self.hmod.is_null() {
                // SAFETY: `self.hmod` was opened by `LoadLibraryW("wlanapi.dll")`.
                unsafe { FreeLibrary(self.hmod) };
            }
        }
    }

    impl WlanLib {
        fn load() -> Option<Self> {
            struct LibGuard(windows_sys::Win32::Foundation::HMODULE);
            impl Drop for LibGuard {
                fn drop(&mut self) {
                    if !self.0.is_null() {
                        // SAFETY: Frees `wlanapi.dll` if symbol resolution fails before `WlanLib` takes ownership.
                        unsafe { FreeLibrary(self.0) };
                    }
                }
            }

            let dll = to_wide("wlanapi.dll");
            // SAFETY: Dynamically loads standard system `wlanapi.dll` if present.
            unsafe {
                let hmod = LoadLibraryW(dll.as_ptr());
                if hmod.is_null() {
                    return None;
                }
                let guard = LibGuard(hmod);
                let open_handle = GetProcAddress(hmod, c"WlanOpenHandle".as_ptr().cast())?;
                let close_handle = GetProcAddress(hmod, c"WlanCloseHandle".as_ptr().cast())?;
                let free_memory = GetProcAddress(hmod, c"WlanFreeMemory".as_ptr().cast())?;
                let enum_interfaces = GetProcAddress(hmod, c"WlanEnumInterfaces".as_ptr().cast())?;
                let get_profile_list = GetProcAddress(hmod, c"WlanGetProfileList".as_ptr().cast())?;
                let get_profile = GetProcAddress(hmod, c"WlanGetProfile".as_ptr().cast())?;
                let set_profile = GetProcAddress(hmod, c"WlanSetProfile".as_ptr().cast())
                    .map(|p| std::mem::transmute::<FarProc, FnWlanSetProfile>(p));
                std::mem::forget(guard);
                Some(Self {
                    hmod,
                    open_handle: std::mem::transmute::<FarProc, FnWlanOpenHandle>(open_handle),
                    close_handle: std::mem::transmute::<FarProc, FnWlanCloseHandle>(close_handle),
                    free_memory: std::mem::transmute::<FarProc, FnWlanFreeMemory>(free_memory),
                    enum_interfaces: std::mem::transmute::<FarProc, FnWlanEnumInterfaces>(
                        enum_interfaces,
                    ),
                    get_profile_list: std::mem::transmute::<FarProc, FnWlanGetProfileList>(
                        get_profile_list,
                    ),
                    get_profile: std::mem::transmute::<FarProc, FnWlanGetProfile>(get_profile),
                    set_profile,
                })
            }
        }
    }

    unsafe fn enum_interfaces_slice(
        lib: &WlanLib,
        client: HANDLE,
    ) -> std::result::Result<(*mut WlanInterfaceInfoList, usize), u32> {
        // SAFETY: Caller ensures `client` is an open `WlanOpenHandle` handle; frees returned list via `free_memory`.
        unsafe {
            let mut if_list: *mut WlanInterfaceInfoList = std::ptr::null_mut();
            let erc = (lib.enum_interfaces)(client, std::ptr::null_mut(), &mut if_list);
            if erc != 0 || if_list.is_null() {
                return Err(erc);
            }
            let count = (*if_list).number_of_items as usize;
            Ok((if_list, count))
        }
    }

    pub fn list_ssids() -> Option<Vec<String>> {
        let lib = WlanLib::load()?;
        // SAFETY: Standard Win32 Native WiFi API sequence; all handles and lists are freed on all paths.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            if (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client) != 0 {
                return None;
            }
            let mut ssids = Vec::new();
            let mut seen = HashSet::new();
            if let Ok((if_list, count)) = enum_interfaces_slice(&lib, client) {
                let base_ptr =
                    std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
                for i in 0..count {
                    let iface = &*base_ptr.add(i);
                    let mut prof_list: *mut WlanProfileInfoList = std::ptr::null_mut();
                    if (lib.get_profile_list)(
                        client,
                        &iface.interface_guid,
                        std::ptr::null_mut(),
                        &mut prof_list,
                    ) == 0
                        && !prof_list.is_null()
                    {
                        let pcount = (*prof_list).number_of_items as usize;
                        let pbase =
                            std::ptr::addr_of!((*prof_list).profile_info).cast::<WlanProfileInfo>();
                        for j in 0..pcount {
                            let prof = &*pbase.add(j);
                            let name = from_wide_buf(&prof.profile_name);
                            if !name.is_empty() && seen.insert(name.clone()) {
                                ssids.push(name);
                            }
                        }
                        (lib.free_memory)(prof_list.cast());
                    }
                }
                (lib.free_memory)(if_list.cast());
            }
            (lib.close_handle)(client, std::ptr::null_mut());
            Some(ssids)
        }
    }

    /// Export `(ssid, xml)` for every matching WiFi profile via Native WiFi API (`WLAN_PROFILE_GET_PLAINTEXT_KEY`).
    pub fn export_profiles_xml(filter: Option<&HashSet<String>>) -> Option<Vec<(String, String)>> {
        let lib = WlanLib::load()?;
        // SAFETY: Queries interface & profile XMLs and frees each allocated XML string with `WlanFreeMemory`.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            if (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client) != 0 {
                return None;
            }
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            if let Ok((if_list, count)) = enum_interfaces_slice(&lib, client) {
                let base_ptr =
                    std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
                for i in 0..count {
                    let iface = &*base_ptr.add(i);
                    let mut prof_list: *mut WlanProfileInfoList = std::ptr::null_mut();
                    if (lib.get_profile_list)(
                        client,
                        &iface.interface_guid,
                        std::ptr::null_mut(),
                        &mut prof_list,
                    ) == 0
                        && !prof_list.is_null()
                    {
                        let pcount = (*prof_list).number_of_items as usize;
                        let pbase =
                            std::ptr::addr_of!((*prof_list).profile_info).cast::<WlanProfileInfo>();
                        for j in 0..pcount {
                            let prof = &*pbase.add(j);
                            let name = from_wide_buf(&prof.profile_name);
                            if name.is_empty() || !seen.insert(name.clone()) {
                                continue;
                            }
                            if let Some(f) = filter {
                                if !f.contains(&name) {
                                    continue;
                                }
                            }
                            let name_w = to_wide(&name);
                            let mut xml_ptr: *mut u16 = std::ptr::null_mut();
                            let mut flags = WLAN_PROFILE_GET_PLAINTEXT_KEY;
                            let mut access = 0u32;
                            if (lib.get_profile)(
                                client,
                                &iface.interface_guid,
                                name_w.as_ptr(),
                                std::ptr::null_mut(),
                                &mut xml_ptr,
                                &mut flags,
                                &mut access,
                            ) == 0
                                && !xml_ptr.is_null()
                            {
                                let mut len = 0usize;
                                while *xml_ptr.add(len) != 0 {
                                    len += 1;
                                }
                                let xml = String::from_utf16_lossy(std::slice::from_raw_parts(
                                    xml_ptr, len,
                                ));
                                (lib.free_memory)(xml_ptr.cast());
                                out.push((name, xml));
                            }
                        }
                        (lib.free_memory)(prof_list.cast());
                    }
                }
                (lib.free_memory)(if_list.cast());
            }
            (lib.close_handle)(client, std::ptr::null_mut());
            Some(out)
        }
    }

    /// Import a WiFi profile XML across all present WLAN interfaces via `WlanSetProfile`.
    pub fn import_profile_xml(xml: &str) -> Result<()> {
        let lib = WlanLib::load().context("wlanapi.dll unavailable")?;
        let set_profile = lib.set_profile.context("WlanSetProfile unavailable")?;
        // SAFETY: Sets profile XML on all enumerated WLAN interfaces; handles freed cleanly.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            let rc = (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client);
            if rc != 0 {
                bail!("WlanOpenHandle failed ({rc})");
            }
            let (if_list, count) = match enum_interfaces_slice(&lib, client) {
                Ok(v) => v,
                Err(erc) => {
                    (lib.close_handle)(client, std::ptr::null_mut());
                    bail!("WlanEnumInterfaces failed ({erc})");
                }
            };
            if count == 0 {
                (lib.free_memory)(if_list.cast());
                (lib.close_handle)(client, std::ptr::null_mut());
                bail!("No wireless network adapters found");
            }
            let base_ptr =
                std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
            let xml_w = to_wide(xml);
            let mut ok_count = 0usize;
            let mut last_err = 0u32;
            let mut last_reason = 0u32;
            for i in 0..count {
                let iface = &*base_ptr.add(i);
                let mut reason = 0u32;
                let src = set_profile(
                    client,
                    &iface.interface_guid,
                    0,
                    xml_w.as_ptr(),
                    std::ptr::null(),
                    1,
                    std::ptr::null_mut(),
                    &mut reason,
                );
                if src == 0 {
                    ok_count += 1;
                } else {
                    last_err = src;
                    last_reason = reason;
                }
            }
            (lib.free_memory)(if_list.cast());
            (lib.close_handle)(client, std::ptr::null_mut());
            if ok_count == 0 {
                bail!("WlanSetProfile failed (err={last_err}, reason={last_reason})");
            }
            Ok(())
        }
    }
}

/// Check if `winget` CLI is available.
pub fn has_winget() -> bool {
    let mut cmd = hidden_cmd("winget");
    cmd.arg("--version");
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Check if `scoop` CLI is available.
pub fn has_scoop() -> bool {
    let mut cmd = hidden_cmd("cmd");
    cmd.args(["/c", "scoop", "--version"]);
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Check if `choco` (Chocolatey) CLI is available.
pub fn has_choco() -> bool {
    let mut cmd = hidden_cmd("cmd");
    cmd.args(["/c", "choco", "--version"]);
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Parse packages from `winget export` JSON output (handles UTF-8 BOM).
pub fn parse_winget_packages(json_path: &Path) -> Vec<WingetPackage> {
    let Ok(content) = read_text_no_bom(json_path) else {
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
    let Ok(content) = read_text_no_bom(json_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&content) else {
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
    let Ok(content) = read_text_no_bom(json_path) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<WingetPackage>>(&content) else {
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
