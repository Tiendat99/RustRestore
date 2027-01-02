#![cfg_attr(not(test), windows_subsystem = "windows")]
#![deny(unsafe_op_in_unsafe_fn)]

mod cli;
mod cng;
mod crypto;
mod discovery;
#[cfg(test)]
mod e2e_tests;
mod fs_ops;
mod i18n;
mod readiness;
mod runner;
mod schedule;
mod targets;
mod theme;
mod ui;
mod updater;
mod win;

fn attach_parent_console_if_needed() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetConsoleWindow, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS,
        STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    // SAFETY: Queries standard handle types and attaches parent console only when not already attached;
    // any pre-existing redirected pipe/file handles are preserved via `SetStdHandle`.
    unsafe {
        if !GetConsoleWindow().is_null() {
            return;
        }
        let is_valid = |h: windows_sys::Win32::Foundation::HANDLE| {
            !h.is_null() && h != INVALID_HANDLE_VALUE && GetFileType(h) != FILE_TYPE_UNKNOWN
        };
        let in_h = GetStdHandle(STD_INPUT_HANDLE);
        let out_h = GetStdHandle(STD_OUTPUT_HANDLE);
        let err_h = GetStdHandle(STD_ERROR_HANDLE);
        let in_valid = is_valid(in_h);
        let out_valid = is_valid(out_h);
        let err_valid = is_valid(err_h);

        if out_valid && err_valid {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            if in_valid {
                SetStdHandle(STD_INPUT_HANDLE, in_h);
            }
            if out_valid {
                SetStdHandle(STD_OUTPUT_HANDLE, out_h);
            }
            if err_valid {
                SetStdHandle(STD_ERROR_HANDLE, err_h);
            }
        }
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "<non-string panic payload>"
        };
        let log_path = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .map(|p| p.join("RustRestore").join("crash.log"))
            .unwrap_or_else(|| std::env::temp_dir().join("rustrestore_crash.log"));
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            if let Some(loc) = info.location() {
                let _ = writeln!(
                    file,
                    "[ts={ts}] thread={thread_name} location={}:{}:{} panic={payload}",
                    loc.file(),
                    loc.line(),
                    loc.column()
                );
            } else {
                let _ = writeln!(
                    file,
                    "[ts={ts}] thread={thread_name} location=<unknown> panic={payload}"
                );
            }
        }
    }));
}

#[cfg(windows)]
struct SingleInstanceGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a valid mutex handle uniquely owned by this guard.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn acquire_gui_single_instance() -> Option<SingleInstanceGuard> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name = crate::win::to_wide(r"Local\RustRestoreGuiSingleInstance");
    // SAFETY: `name` is a NUL-terminated UTF-16 string valid for the call duration;
    // null security attributes apply the default process security descriptor.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: Reads the calling thread's last-error code immediately after `CreateMutexW`.
    let last_err = unsafe { GetLastError() };
    if last_err == ERROR_ALREADY_EXISTS {
        // SAFETY: `handle` is an open handle returned by `CreateMutexW` that is not retained.
        unsafe {
            CloseHandle(handle);
        }
        let msg = crate::win::to_wide(
            "Rust Restore is already running.\n\nPlease switch to the existing window.",
        );
        let title = crate::win::to_wide("Rust Restore");
        // SAFETY: `msg` and `title` are NUL-terminated UTF-16 buffers valid for the call;
        // a null owner HWND displays a standalone informational dialog.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                title.as_ptr(),
                windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
            );
        }
        std::process::exit(0);
    }
    Some(SingleInstanceGuard(handle))
}

#[cfg(not(windows))]
fn acquire_gui_single_instance() -> Option<()> {
    None
}

fn main() {
    install_panic_hook();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_parent_console_if_needed();
        match cli::parse_cli_args(&args) {
            Ok(None) => {}
            Ok(Some(cmd)) => match cli::run_cli(cmd) {
                Ok(out) => {
                    if !out.is_empty() {
                        println!("{out}");
                    }
                    std::process::exit(0);
                }
                Err(err) => {
                    eprintln!("Error: {err:#}");
                    std::process::exit(1);
                }
            },
            Err(err) => {
                eprintln!("Error: {err:#}\n\n{}", cli::print_usage());
                std::process::exit(2);
            }
        }
    }

    let _single_instance = acquire_gui_single_instance();

    if let Err(err) = ui::run() {
        let lang = i18n::load_or_detect_lang();
        let msg = crate::win::to_wide(&format!(
            "{}\n\n{:#}",
            i18n::tr(lang, i18n::K::StartupErrPrefix),
            err
        ));
        let title = crate::win::to_wide(i18n::tr(lang, i18n::K::StartupErrTitle));
        // SAFETY: `msg` and `title` are NUL-terminated UTF-16 buffers valid for the duration
        // of the call; a null owner HWND displays a standalone modal error dialog.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                title.as_ptr(),
                windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
    }
}
