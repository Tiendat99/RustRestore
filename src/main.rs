#![cfg_attr(not(test), windows_subsystem = "windows")]

mod crypto;
mod discovery;
mod fs_ops;
mod gui;
mod i18n;
mod items;
mod modal;
mod runner;
mod schedule;
mod theme;
mod updater;
mod win;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--auto-backup") {
        let mut config_path: Option<PathBuf> = None;
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--config" {
                if let Some(val) = args.get(i + 1) {
                    config_path = Some(PathBuf::from(val));
                }
                i += 2;
                continue;
            }
            i += 1;
        }
        match schedule::run_headless_auto_backup(config_path.as_deref()) {
            Ok(_) => std::process::exit(0),
            Err(err) => {
                eprintln!("Auto-backup failed: {err:#}");
                std::process::exit(1);
            }
        }
    }

    if let Err(err) = gui::run() {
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
