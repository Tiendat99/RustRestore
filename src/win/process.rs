#[cfg(windows)]
use std::collections::HashSet;
use std::env;
#[cfg(windows)]
use std::ffi::c_void;
use std::fs;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};

use super::path::powershell_exe_path;
use super::{from_wide_buf, to_wide, CancelToken, TEMP_SEQ};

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

/// Open a folder in Windows Explorer.
pub fn open_in_explorer(path: &Path) {
    let _ = Command::new("explorer").arg(path).spawn();
}
