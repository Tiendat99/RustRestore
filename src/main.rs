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

fn main() {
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

    if let Err(err) = ui::run() {
        let lang = i18n::load_or_detect_lang();
        let msg = crate::win::to_wide(&format!(
            "{}\n\n{:#}",
            i18n::tr(lang, i18n::K::StartupErrPrefix),
            err
        ));
        let title = crate::win::to_wide(i18n::tr(lang, i18n::K::StartupErrTitle));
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
