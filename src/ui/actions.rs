//! UI actions: backup/restore/dry-run/verify/compare, pickers, menus, schedules, and worker event dispatch.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Controls::{
    EM_SCROLLCARET, EM_SETSEL, PBM_GETRANGE, PBM_SETPOS, PBM_SETRANGE32,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow, GetWindowRect, GetWindowTextLengthW,
    PostMessageW, SendMessageW, SetForegroundWindow, TrackPopupMenu, CB_GETCURSEL, CB_SETCURSEL,
    IDNO, IDOK, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CLOSE,
};

use crate::cng::{dpapi_protect_str, zeroize_string};
use crate::discovery::{
    clean_root_input, compare_snapshots_report, delete_entry_from_snapshot_lang,
    delete_snapshot_dir_lang, update_custom_entry_target_lang,
};
use crate::fs_ops::format_bytes;
use crate::i18n::{
    fmt_auto_scheduled_msg, fmt_cli_tools_status, fmt_confirm_backup, fmt_confirm_delete_item,
    fmt_confirm_delete_snap, fmt_decrypt_snap_prompt, fmt_edit_target_prompt,
    fmt_encrypt_snap_prompt, fmt_log_deleted_item, fmt_log_deleted_snap, fmt_log_starting_backup,
    fmt_log_starting_restore, fmt_log_updated_target, fmt_low_disk_space_confirm,
    fmt_running_apps_warn, fmt_sched_ok_log, fmt_unlock_snap_prompt, fmt_update_available_prompt,
    fmt_update_check_failed, fmt_update_failed_msg, fmt_update_no_releases,
    fmt_update_restarting_log, fmt_update_up_to_date, tr, Lang, K,
};
use crate::runner::{
    build_restore_warning_lang, collect_backup_selection, collect_restore_entries,
    normalize_backup_target_root, running_restore_processes, spawn_appdata_scan_worker,
    spawn_backup_worker, spawn_dry_run_worker, spawn_restore_worker, spawn_schedule_status_worker,
    spawn_snapshot_crypto_worker, spawn_tools_status_worker, spawn_verify_snapshot_worker,
    AppDataChoice, BackupOptions, CustomChoice, RestoreOptions, VerifySnapshotRequest, WorkerEvent,
    WM_APP_WORKER,
};
use crate::schedule::{
    default_config_path, execute_auto_backup_with_cancel, load_auto_config,
    register_scheduled_task_with_day_lang, save_auto_config, unregister_scheduled_task,
    validate_hhmm_lang, AutoBackupConfig, SavedAppData, ScheduleFrequency, AUTO_LOG_FILENAME,
};
use crate::targets::{
    build_builtin_items, collect_tree_selection, EntryKind, ItemStrategy, ManifestEntry,
};
use crate::theme::Theme;
use crate::updater::{
    spawn_apply_update_worker, spawn_check_update_worker, verify_dir_writable, CheckOutcome,
    CURRENT_VERSION,
};
use crate::win::{
    appdata_local, appdata_roaming, atomic_write, disk_free_bytes, hosts_dir_path,
    local_timestamps, open_in_explorer, program_data, remap_user_path, terminate_processes,
    to_wide, user_profile, CancelToken, PackageSource,
};

use super::fluent_dlg::{show_fluent_dialog, FluentDialogBtn, FluentDialogOpts, FluentDialogTone};
use super::modal::{
    prompt_folder_path_dialog, prompt_password_dialog, show_checklist_dialog,
    show_text_viewer_dialog, ChecklistDialogOpts, ChecklistRow,
};
use super::state::*;
use super::tree::{appdata_tree_key, custom_tree_key, node_at};
use super::win32::{
    ask_yes_no, copy_text_to_clipboard, get_window_text, lv_is_checked, lv_set_checked,
    relaunch_as_admin, save_text_file_dialog, set_enabled, set_window_text, show_msg,
};

const WEEKLY_CODES: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

fn weekly_code_to_idx(code: &str) -> u8 {
    WEEKLY_CODES
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code.trim()))
        .unwrap_or(0) as u8
}

struct DrainGuard(*mut AppState);

impl Drop for DrainGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Single GUI thread owns `AppState`; resets re-entrancy guard cleanly on unwind/return.
            unsafe {
                (*self.0).draining_worker = false;
            }
        }
    }
}

unsafe fn popup_anchor_below(anchor: windows_sys::Win32::Foundation::HWND) -> POINT {
    // SAFETY: Caller passes a valid child HWND on the GUI thread.
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(anchor, &mut rc);
        POINT {
            x: rc.left,
            y: rc.bottom,
        }
    }
}

impl AppState {
    pub unsafe fn prompt_relaunch_admin(app: *mut AppState) {
        // SAFETY: Short borrows avoid aliasing `AppState` across nested modal loops.
        unsafe {
            let (busy, is_admin, chrome, lang, hwnd) = {
                let st = &*app;
                (st.busy, st.is_admin, st.chrome(), st.lang, st.hwnd)
            };
            if busy {
                return;
            }
            if is_admin {
                show_msg(
                    chrome,
                    tr(lang, K::PrivAdmin),
                    tr(lang, K::PrivAdmin),
                    MB_ICONINFORMATION,
                );
                return;
            }
            if ask_yes_no(
                chrome,
                tr(lang, K::TitleRunAsAdmin),
                tr(lang, K::MsgRunAsAdminConfirm),
            ) && relaunch_as_admin()
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    pub unsafe fn toggle_log_drawer(&mut self) {
        self.log_drawer_open = !self.log_drawer_open;
        if self.log_drawer_open {
            self.has_unread_log_alert = false;
        }
        // SAFETY: Updates Activity Log visibility and re-computes atomic layout on GUI thread.
        unsafe {
            self.update_log_drawer_visibility();
            self.layout();
            InvalidateRect(self.ctrl.btn_log_toggle, std::ptr::null(), 0);
        }
    }

    pub unsafe fn update_advanced_buttons(&self) {
        // SAFETY: Updates Auto-Backup card control states & status label cleanly.
        unsafe {
            let pw_stat = tr(
                self.lang,
                if !self.adv.encrypt_enabled {
                    K::PwStatOff
                } else if self.adv.password.is_some() || self.adv.dpapi_saved {
                    K::PwStatSet
                } else {
                    K::PwStatPrompt
                },
            );
            set_window_text(self.ctrl.lbl_adv_pw_stat, pw_stat);
            self.update_schedule_time_visibility();
        }
    }

    pub unsafe fn load_advanced_defaults(&mut self) {
        let cfg_path = default_config_path();
        // SAFETY: Initializes schedule controls and DPAPI encryption status on GUI thread.
        unsafe {
            if let Ok(cfg) = load_auto_config(&cfg_path) {
                let freq_idx = match cfg.frequency {
                    ScheduleFrequency::Daily => 0,
                    ScheduleFrequency::Weekly => 1,
                    ScheduleFrequency::OnLogon => 2,
                };
                SendMessageW(self.ctrl.combo_adv_freq, CB_SETCURSEL, freq_idx, 0);
                self.adv.weekly_day = weekly_code_to_idx(&cfg.weekly_day);
                SendMessageW(
                    self.ctrl.combo_adv_day,
                    CB_SETCURSEL,
                    self.adv.weekly_day as WPARAM,
                    0,
                );
                set_window_text(self.ctrl.edit_adv_time, &cfg.time_hhmm);
                SendMessageW(
                    self.ctrl.combo_adv_amode,
                    CB_SETCURSEL,
                    usize::from(!cfg.incremental),
                    0,
                );
                let keep_idx = match cfg.keep_last_n {
                    0 => 0,
                    3 => 1,
                    5 => 2,
                    _ => 3,
                };
                SendMessageW(self.ctrl.combo_adv_keep, CB_SETCURSEL, keep_idx, 0);
                self.adv.mirror = cfg.mirror;
                self.adv.dpapi_saved = cfg.encrypted_password_dpapi.is_some();
                self.adv.encrypt_enabled = cfg.encrypt || self.adv.dpapi_saved;
                InvalidateRect(self.ctrl.chk_adv_mirror, std::ptr::null(), 0);
                InvalidateRect(self.ctrl.chk_adv_enc, std::ptr::null(), 0);
            }
            self.update_advanced_buttons();
        }
    }

    pub unsafe fn refresh_schedule_status(&self) {
        // SAFETY: Spawns background schedule query thread and posts completion to `self.hwnd`.
        unsafe {
            self.trigger_schedule_status_refresh();
        }
    }

    pub unsafe fn trigger_schedule_status_refresh(&self) {
        spawn_schedule_status_worker(self.hwnd as isize, self.tx.clone(), self.lang);
    }

    pub unsafe fn refresh_tools_status(&mut self) {
        self.adv.tools_checked = true;
        spawn_tools_status_worker(self.hwnd as isize, self.tx.clone());
    }

    pub unsafe fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        let interactive = self.ctrl.interactive_controls();
        // SAFETY: Toggles control interactability consistently across all tabs cleanly.
        unsafe {
            for h in interactive {
                set_enabled(h, !busy);
            }
            set_enabled(self.ctrl.btn_cancel, busy && self.active_cancel.is_some());
            if !busy {
                self.active_cancel = None;
                self.update_backup_summary();
                self.update_restore_summary();
                self.update_advanced_buttons();
            }
        }
    }

    pub unsafe fn begin_worker(&mut self, total: usize, header_log: &str) {
        // SAFETY: Sets busy state, appends log header, and initializes Win32 ProgressBar.
        unsafe {
            self.set_busy(true);
            self.append_log(header_log);
            SendMessageW(
                self.ctrl.progress,
                PBM_SETRANGE32,
                0,
                total.max(1) as LPARAM,
            );
            SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
        }
    }

    pub unsafe fn append_log(&mut self, line: &str) {
        if !self.log_text.is_empty() {
            self.log_text.push_str("\r\n");
        }
        self.log_text.push_str(line);
        if !self.log_drawer_open
            && (line.contains("ERROR") || line.contains("WARN") || line.contains("FAILED"))
        {
            self.has_unread_log_alert = true;
        }
        // SAFETY: Updates read-only multiline log control and scrolls caret to bottom.
        unsafe {
            set_window_text(self.ctrl.edit_log, &self.log_text);
            let len = GetWindowTextLengthW(self.ctrl.edit_log) as WPARAM;
            SendMessageW(self.ctrl.edit_log, EM_SETSEL, len, len as LPARAM);
            SendMessageW(self.ctrl.edit_log, EM_SCROLLCARET, 0, 0);
            if self.has_unread_log_alert {
                InvalidateRect(self.ctrl.btn_log_toggle, std::ptr::null(), 0);
            }
        }
    }

    pub unsafe fn copy_log_to_clipboard(&mut self) {
        // SAFETY: Writes current log buffer onto clipboard and sets status confirmation.
        unsafe {
            if !self.log_text.is_empty() && copy_text_to_clipboard(self.hwnd, &self.log_text) {
                set_window_text(self.ctrl.lbl_status, tr(self.lang, K::MsgLogCopied));
            }
        }
    }

    pub unsafe fn clear_log(&mut self) {
        self.log_text.clear();
        // SAFETY: Clears multiline log box text cleanly.
        unsafe {
            set_window_text(self.ctrl.edit_log, "");
            if !self.busy {
                set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
            }
        }
    }

    pub unsafe fn save_log_to_file(app: *mut AppState) {
        let (_, stamp) = local_timestamps();
        let default_name = format!("RustRestore_{stamp}.log");
        // SAFETY: Drops borrow across native Save dialog and possible error modal.
        unsafe {
            let (hwnd, chrome, lang, text) = {
                let st = &*app;
                (st.hwnd, st.chrome(), st.lang, st.log_text.clone())
            };
            if let Some(dest) = save_text_file_dialog(hwnd, tr(lang, K::BtnSaveLog), &default_name)
            {
                if let Err(e) = atomic_write(&dest, text.as_bytes()) {
                    show_msg(
                        chrome,
                        tr(lang, K::MainWindowTitle),
                        &format!("{e:#}"),
                        MB_ICONERROR,
                    );
                } else {
                    (&mut *app).append_log(&format!("[OK] Saved log: {}", dest.display()));
                }
            }
        }
    }

    pub unsafe fn show_help_about(app: *mut AppState) {
        // SAFETY: Drops borrow before modal text viewer loop runs.
        unsafe {
            let (chrome, lang) = {
                let st = &*app;
                (st.chrome(), st.lang)
            };
            show_text_viewer_dialog(
                chrome,
                tr(lang, K::TitleHelpAbout),
                tr(lang, K::HelpAboutBody),
            );
        }
    }

    pub unsafe fn open_auto_backup_log(app: *mut AppState) {
        // SAFETY: Drops borrow before Explorer launch or notice dialog.
        unsafe {
            let (raw_root, chrome, lang) = {
                let st = &*app;
                (
                    clean_root_input(&get_window_text(st.ctrl.edit_root)),
                    st.chrome(),
                    st.lang,
                )
            };
            let root = normalize_backup_target_root(raw_root);
            let log_p = root.join(AUTO_LOG_FILENAME);
            if log_p.exists() {
                open_in_explorer(&log_p);
            } else if root.exists() {
                open_in_explorer(&root);
            } else {
                show_msg(
                    chrome,
                    tr(lang, K::TitleAutoLog),
                    tr(lang, K::MsgAutoLogMissing),
                    MB_ICONINFORMATION,
                );
            }
        }
    }

    pub unsafe fn show_recent_roots_menu(app: *mut AppState) {
        // SAFETY: Displays popup MRU dropdown beneath `btn_history` without live borrow.
        unsafe {
            let (lang, hwnd, anchor, roots) = {
                let st = &*app;
                (
                    st.lang,
                    st.hwnd,
                    st.ctrl.btn_history,
                    st.recent_roots.clone(),
                )
            };
            let menu = CreatePopupMenu();
            if roots.is_empty() {
                let w = to_wide(tr(lang, K::NoRecentRoots));
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
            } else {
                for (i, path) in roots.iter().enumerate() {
                    let w = to_wide(path);
                    AppendMenuW(menu, MF_STRING, 4000 + i, w.as_ptr());
                }
            }
            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);
            if cmd >= 4000 {
                if let Some(picked) = roots.get(cmd - 4000).cloned() {
                    let st = &mut *app;
                    set_window_text(st.ctrl.edit_root, &picked);
                    st.record_recent_root(&picked);
                    st.refresh_snapshots();
                }
            }
        }
    }

    pub unsafe fn show_settings_menu(app: *mut AppState) {
        // SAFETY: Displays unified Settings popup (Language submenu, Theme, Update, Utility Folders, Help).
        unsafe {
            let (hwnd, anchor, lang, dark, busy) = {
                let st = &*app;
                (
                    st.hwnd,
                    st.ctrl.btn_settings,
                    st.lang,
                    st.theme.dark,
                    st.busy,
                )
            };
            let menu = CreatePopupMenu();
            let lang_sub = CreatePopupMenu();
            for (i, l) in Lang::ALL.iter().enumerate() {
                let w = to_wide(l.native_name());
                let flags = MF_STRING | if *l == lang { MF_CHECKED } else { 0 };
                AppendMenuW(lang_sub, flags, 4100 + i, w.as_ptr());
            }
            let w_lang = to_wide(tr(lang, K::MenuLanguage));
            AppendMenuW(
                menu,
                MF_STRING | MF_POPUP,
                lang_sub as usize,
                w_lang.as_ptr(),
            );

            let theme_lbl = if dark {
                tr(lang, K::ThemeLight)
            } else {
                tr(lang, K::ThemeDark)
            };
            let w_theme = to_wide(theme_lbl);
            AppendMenuW(menu, MF_STRING, 4150, w_theme.as_ptr());

            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_upd = to_wide(tr(lang, K::BtnCheckUpdate));
            AppendMenuW(
                menu,
                MF_STRING | if busy { MF_GRAYED } else { 0 },
                4151,
                w_upd.as_ptr(),
            );

            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_pre = to_wide(tr(lang, K::BtnPreBackup));
            AppendMenuW(menu, MF_STRING, 4152, w_pre.as_ptr());
            let w_alog = to_wide(tr(lang, K::BtnOpenAutoLog));
            AppendMenuW(menu, MF_STRING, 4153, w_alog.as_ptr());
            let w_pkg = to_wide(tr(lang, K::MenuPackageTools));
            AppendMenuW(menu, MF_STRING, 4155, w_pkg.as_ptr());

            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_help = to_wide(tr(lang, K::TitleHelpAbout));
            AppendMenuW(menu, MF_STRING, 4154, w_help.as_ptr());

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                c if (4100..4100 + Lang::ALL.len()).contains(&c) => {
                    let next = Lang::from_index(c - 4100);
                    let st = &mut *app;
                    if next != st.lang {
                        st.switch_language(next);
                    }
                }
                4150 => {
                    let st = &mut *app;
                    st.theme = Theme::new(!st.theme.dark);
                    st.apply_theme();
                }
                4151 => Self::check_for_updates(app),
                4152 => {
                    let pre_dir = appdata_local().join("RustRestore").join("PreRestoreBackup");
                    let _ = fs::create_dir_all(&pre_dir);
                    open_in_explorer(&pre_dir);
                }
                4153 => Self::open_auto_backup_log(app),
                4154 => Self::show_help_about(app),
                4155 => {
                    let (chrome, tools_opt) = {
                        let st = &mut *app;
                        if !st.adv.tools_checked {
                            st.refresh_tools_status();
                        }
                        (st.chrome(), st.adv.tools_status)
                    };
                    let (wg, sc_ok, ch) = tools_opt.unwrap_or_else(|| {
                        (
                            crate::win::has_winget(),
                            crate::win::has_scoop(),
                            crate::win::has_choco(),
                        )
                    });
                    let yes = tr(lang, K::ToolAvailable);
                    let no = tr(lang, K::ToolNotFound);
                    let msg = fmt_cli_tools_status(
                        lang,
                        if wg { yes } else { no },
                        if sc_ok { yes } else { no },
                        if ch { yes } else { no },
                    );
                    show_msg(
                        chrome,
                        tr(lang, K::MenuPackageTools),
                        &msg,
                        MB_ICONINFORMATION,
                    );
                }
                _ => {}
            }
        }
    }

    pub unsafe fn show_backup_filter_menu(app: *mut AppState) {
        // SAFETY: Displays Backup category filter & hide-missing popup without live borrow.
        unsafe {
            let (hwnd, anchor, lang, cur_flt, hide_missing) = {
                let st = &*app;
                (
                    st.hwnd,
                    st.ctrl.btn_bk_flt,
                    st.lang,
                    st.backup.filter,
                    st.backup.hide_missing,
                )
            };
            let menu = CreatePopupMenu();
            let filters = [
                BackupFilter::All,
                BackupFilter::Found,
                BackupFilter::Selected,
                BackupFilter::Browsers,
                BackupFilter::Dev,
                BackupFilter::System,
                BackupFilter::Extra,
            ];
            for (i, flt) in filters.iter().enumerate() {
                let w = to_wide(tr(lang, flt.label_key()));
                let flags = MF_STRING | if *flt == cur_flt { MF_CHECKED } else { 0 };
                AppendMenuW(menu, flags, 4200 + i, w.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_hide = to_wide(tr(lang, K::BtnHideMissing));
            AppendMenuW(
                menu,
                MF_STRING | if hide_missing { MF_CHECKED } else { 0 },
                4220,
                w_hide.as_ptr(),
            );

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            if (4200..4200 + filters.len()).contains(&cmd) {
                let picked = filters[cmd - 4200];
                let st = &mut *app;
                if st.backup.filter != picked {
                    st.backup.filter = picked;
                    st.rebuild_backup_tree();
                    st.layout();
                }
            } else if cmd == 4220 {
                let st = &mut *app;
                st.backup.hide_missing = !st.backup.hide_missing;
                st.rebuild_backup_tree();
                st.layout();
            }
        }
    }

    pub unsafe fn show_backup_add_menu(app: *mut AppState) {
        // SAFETY: Displays `+ Add Target` popup for AppData & Custom Folder pickers.
        unsafe {
            let (hwnd, anchor, lang) = {
                let st = &*app;
                (st.hwnd, st.ctrl.btn_bk_add, st.lang)
            };
            let menu = CreatePopupMenu();
            let w_ap = to_wide(tr(lang, K::TitleAppDataPicker));
            let w_cu = to_wide(tr(lang, K::TitleCustomPicker));
            AppendMenuW(menu, MF_STRING, 4301, w_ap.as_ptr());
            AppendMenuW(menu, MF_STRING, 4302, w_cu.as_ptr());

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                4301 => Self::open_appdata_picker(app),
                4302 => Self::open_custom_paths_picker(app),
                _ => {}
            }
        }
    }

    pub unsafe fn show_backup_more_menu(app: *mut AppState) {
        // SAFETY: Displays Backup `...` bulk selection & tree action popup without live borrow.
        unsafe {
            let (hwnd, anchor, lang) = {
                let st = &*app;
                (st.hwnd, st.ctrl.btn_bk_more, st.lang)
            };
            let menu = CreatePopupMenu();
            for (id, key) in [
                (4401, K::BtnRecommended),
                (4402, K::BtnAll),
                (4403, K::BtnNone),
            ] {
                let w = to_wide(tr(lang, key));
                AppendMenuW(menu, MF_STRING, id, w.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_exp = to_wide(tr(lang, K::BtnExpandCollapseAll));
            let w_res = to_wide(tr(lang, K::BtnRescan));
            AppendMenuW(menu, MF_STRING, 4404, w_exp.as_ptr());
            AppendMenuW(menu, MF_STRING, 4405, w_res.as_ptr());

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            let st = &mut *app;
            match cmd {
                4401 => st.set_all_backup_checks(2),
                4402 => st.set_all_backup_checks(1),
                4403 => st.set_all_backup_checks(0),
                4404 => st.toggle_all_backup_expand(),
                4405 => st.trigger_backup_scan(),
                _ => {}
            }
        }
    }

    pub unsafe fn show_backup_mode_menu(app: *mut AppState) {
        // SAFETY: Displays Standard vs Incremental mode selector pill popup cleanly.
        unsafe {
            let (hwnd, anchor, lang, incremental) = {
                let st = &*app;
                (st.hwnd, st.ctrl.btn_bk_mode, st.lang, st.adv.incremental)
            };
            let menu = CreatePopupMenu();
            let w_std = to_wide(tr(lang, K::ModeTimestamped));
            let w_inc = to_wide(tr(lang, K::ModeIncremental));
            AppendMenuW(
                menu,
                MF_STRING | if !incremental { MF_CHECKED } else { 0 },
                4501,
                w_std.as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING | if incremental { MF_CHECKED } else { 0 },
                4502,
                w_inc.as_ptr(),
            );

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            if cmd == 4501 || cmd == 4502 {
                let st = &mut *app;
                st.adv.incremental = cmd == 4502;
                SendMessageW(
                    st.ctrl.combo_adv_amode,
                    CB_SETCURSEL,
                    usize::from(!st.adv.incremental),
                    0,
                );
                st.update_backup_summary();
                st.layout();
            }
        }
    }

    pub unsafe fn toggle_or_set_backup_password(app: *mut AppState) {
        // SAFETY: Prompts password or displays Change/Turn-off menu without live borrow across modals.
        unsafe {
            let (hwnd, chrome, anchor, lang, enc_on) = {
                let st = &*app;
                (
                    st.hwnd,
                    st.chrome(),
                    st.ctrl.btn_bk_pw,
                    st.lang,
                    st.adv.encrypt_enabled,
                )
            };
            if !enc_on {
                if let Some(pw) = prompt_password_dialog(
                    chrome,
                    tr(lang, K::TitleSetProtectPw),
                    tr(lang, K::PromptSetProtectPw),
                    true,
                ) {
                    let st = &mut *app;
                    st.adv.encrypt_enabled = true;
                    st.adv.password = Some(pw);
                    InvalidateRect(st.ctrl.chk_adv_enc, std::ptr::null(), 0);
                    st.update_advanced_buttons();
                    st.update_backup_summary();
                    st.layout();
                }
                return;
            }

            let menu = CreatePopupMenu();
            let w_chg = to_wide(tr(lang, K::BtnSetPassword));
            let w_off = to_wide(tr(lang, K::BtnPwOff));
            AppendMenuW(menu, MF_STRING, 4601, w_chg.as_ptr());
            AppendMenuW(menu, MF_STRING, 4602, w_off.as_ptr());
            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                4601 => {
                    if let Some(pw) = prompt_password_dialog(
                        chrome,
                        tr(lang, K::TitleSetPw),
                        tr(lang, K::PromptSetPw),
                        true,
                    ) {
                        let st = &mut *app;
                        st.adv.encrypt_enabled = true;
                        st.adv.password = Some(pw);
                        InvalidateRect(st.ctrl.chk_adv_enc, std::ptr::null(), 0);
                        st.update_advanced_buttons();
                        st.update_backup_summary();
                        st.layout();
                    }
                }
                4602 => {
                    let st = &mut *app;
                    st.adv.encrypt_enabled = false;
                    st.adv.dpapi_saved = false;
                    st.wipe_secrets();
                    InvalidateRect(st.ctrl.chk_adv_enc, std::ptr::null(), 0);
                    st.update_advanced_buttons();
                    st.update_backup_summary();
                    st.layout();
                }
                _ => {}
            }
        }
    }

    pub unsafe fn show_restore_snapshot_menu(app: *mut AppState) {
        // SAFETY: Displays snapshot management popup (Verify, Compare, Lock/Unlock, Open Folder, Delete).
        unsafe {
            let (hwnd, anchor, lang, busy, snap_count, snap_enc, snap_dir) = {
                let st = &*app;
                let active = st.restore.snapshots.get(st.restore.active);
                (
                    st.hwnd,
                    st.ctrl.btn_rs_snap_menu,
                    st.lang,
                    st.busy,
                    st.restore.snapshots.len(),
                    active.is_some_and(|s| s.encrypted),
                    active.map(|s| s.snapshot_dir.clone()),
                )
            };
            let has_snap = snap_dir.is_some();
            let menu = CreatePopupMenu();
            let add = |id: usize, txt: &str, enabled: bool| {
                let w = to_wide(txt);
                let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
                AppendMenuW(menu, flags, id, w.as_ptr());
            };
            add(4701, tr(lang, K::BtnVerifySnap), has_snap && !busy);
            add(4702, tr(lang, K::BtnCompareSnap), snap_count >= 2 && !busy);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(
                4703,
                tr(
                    lang,
                    if snap_enc {
                        K::BtnDecryptSnap
                    } else {
                        K::BtnEncryptSnap
                    },
                ),
                has_snap && !busy,
            );
            add(4704, tr(lang, K::BtnOpenFolder), has_snap);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(4705, tr(lang, K::BtnDeleteSnap), has_snap && !busy);

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                4701 => Self::verify_selected_snapshot(app),
                4702 => Self::compare_snapshots(app),
                4703 => Self::encrypt_or_unlock_selected_snapshot(app, !snap_enc),
                4704 => {
                    if let Some(dir) = snap_dir.filter(|d| d.exists()) {
                        open_in_explorer(&dir);
                    }
                }
                4705 => Self::delete_selected_snapshot(app),
                _ => {}
            }
        }
    }

    pub unsafe fn show_restore_select_menu(app: *mut AppState) {
        // SAFETY: Displays Restore bulk selection & expand/collapse popup without live borrow.
        unsafe {
            let (hwnd, anchor, lang) = {
                let st = &*app;
                (st.hwnd, st.ctrl.btn_rs_select, st.lang)
            };
            let menu = CreatePopupMenu();
            for (id, key) in [
                (4801, K::BtnRestorable),
                (4802, K::BtnAll),
                (4803, K::BtnNone),
            ] {
                let w = to_wide(tr(lang, key));
                AppendMenuW(menu, MF_STRING, id, w.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w_exp = to_wide(tr(lang, K::BtnExpandCollapseAll));
            AppendMenuW(menu, MF_STRING, 4804, w_exp.as_ptr());

            let pt = popup_anchor_below(anchor);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            let st = &mut *app;
            match cmd {
                4801 => st.set_all_restore_checks(2),
                4802 => st.set_all_restore_checks(1),
                4803 => st.set_all_restore_checks(0),
                4804 => st.toggle_all_restore_expand(),
                _ => {}
            }
        }
    }

    pub unsafe fn open_appdata_picker(app: *mut AppState) {
        // SAFETY: Spawns cancellable AppData scan when empty or runs checklist modal without live borrow.
        unsafe {
            let (empty, hwnd, tx, status_hwnd, chrome, lang, rows) = {
                let st = &*app;
                let rows: Vec<_> = st
                    .backup
                    .appdata
                    .iter()
                    .map(|c| ChecklistRow::with_bytes(c.label(), &c.badge, c.checked, c.bytes))
                    .collect();
                (
                    st.backup.appdata.is_empty(),
                    st.hwnd,
                    st.tx.clone(),
                    st.ctrl.lbl_status,
                    st.chrome(),
                    st.lang,
                    rows,
                )
            };
            if empty {
                let cancel = CancelToken::new();
                {
                    let st = &mut *app;
                    st.active_cancel = Some(cancel.clone());
                    set_window_text(status_hwnd, tr(lang, K::ScanningAppData));
                    st.set_busy(true);
                }
                spawn_appdata_scan_worker(hwnd as isize, tx, true, Some(cancel));
                return;
            }
            let title = tr(lang, K::TitleAppDataPicker);
            if let Some(updated) = show_checklist_dialog(ChecklistDialogOpts {
                chrome,
                title,
                cols: (tr(lang, K::ColAppDataFolder), tr(lang, K::ColDetectedSize)),
                rows,
                allow_add_paths: false,
                enable_source_filters: false,
            }) {
                let st = &mut *app;
                for (i, r) in updated.into_iter().enumerate() {
                    if let Some(c) = st.backup.appdata.get_mut(i) {
                        c.checked = r.checked;
                    }
                }
                st.rebuild_backup_tree();
            }
        }
    }

    pub unsafe fn open_custom_paths_picker(app: *mut AppState) {
        // SAFETY: Runs custom paths checklist modal without holding live `AppState` borrow.
        unsafe {
            let (chrome, lang, rows) = {
                let st = &*app;
                let rows: Vec<_> = st
                    .backup
                    .custom
                    .iter()
                    .map(|c| {
                        ChecklistRow::with_bytes(
                            c.path.to_string_lossy(),
                            &c.badge,
                            c.checked,
                            c.bytes,
                        )
                    })
                    .collect();
                (st.chrome(), st.lang, rows)
            };
            if let Some(updated) = show_checklist_dialog(ChecklistDialogOpts {
                chrome,
                title: tr(lang, K::TitleCustomPicker),
                cols: (tr(lang, K::ColSourcePath), tr(lang, K::ColSize)),
                rows,
                allow_add_paths: true,
                enable_source_filters: false,
            }) {
                let st = &mut *app;
                st.backup.custom = updated
                    .into_iter()
                    .map(|r| CustomChoice {
                        path: PathBuf::from(r.col1),
                        badge: r.col2,
                        checked: r.checked,
                        bytes: r.bytes,
                    })
                    .collect();
                st.rebuild_backup_tree();
            }
        }
    }

    pub unsafe fn open_packages_picker(app: *mut AppState) {
        // SAFETY: Runs package reinstall picker modal without holding live `AppState` borrow.
        unsafe {
            let (chrome, lang, rows, keys_map) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                let all_pkgs = snap.all_packages();
                if all_pkgs.is_empty() {
                    return;
                }
                let latest = tr(st.lang, K::VerLatest);
                let inst_tag = tr(st.lang, K::PkgInstalledTag);
                let scoop_apps = user_profile().join("scoop").join("apps");
                let choco_libs = program_data().join("chocolatey").join("lib");
                let rows: Vec<_> = all_pkgs
                    .iter()
                    .map(|p| {
                        let k = p.key();
                        let ver = p.version.as_deref().unwrap_or(latest);
                        let is_installed = match p.source {
                            PackageSource::Scoop => scoop_apps.join(&p.id).is_dir(),
                            PackageSource::Chocolatey => choco_libs.join(&p.id).is_dir(),
                            PackageSource::Winget => false,
                        };
                        let col2 = if is_installed {
                            format!("{ver} • {inst_tag}")
                        } else {
                            ver.to_string()
                        };
                        ChecklistRow::new(
                            p.display_label(),
                            col2,
                            st.restore.package_keys.iter().any(|x| x == &k),
                        )
                    })
                    .collect();
                let keys_map: Vec<String> = all_pkgs.iter().map(|p| p.key()).collect();
                (st.chrome(), st.lang, rows, keys_map)
            };

            if let Some(updated) = show_checklist_dialog(ChecklistDialogOpts {
                chrome,
                title: tr(lang, K::TitlePackagesPicker),
                cols: (tr(lang, K::ColPackage), tr(lang, K::ColVersion)),
                rows,
                allow_add_paths: false,
                enable_source_filters: true,
            }) {
                let st = &mut *app;
                st.restore.package_keys = updated
                    .into_iter()
                    .enumerate()
                    .filter(|(_, r)| r.checked)
                    .filter_map(|(i, _)| keys_map.get(i).cloned())
                    .collect();
                st.update_restore_summary();
            }
        }
    }

    pub fn collect_backup_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut out = HashMap::new();
        for (id, roots) in &self.backup.tree {
            if let Some(picked) = collect_tree_selection(roots) {
                out.insert(id.clone(), picked);
            }
        }
        out
    }

    pub fn collect_appdata_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut out = HashMap::new();
        for ap in &self.backup.appdata {
            if !ap.checked {
                continue;
            }
            let tkey = appdata_tree_key(ap);
            if let Some(roots) = self.backup.appdata_tree.get(&tkey) {
                if let Some(picked) = collect_tree_selection(roots) {
                    out.insert(ap.label(), picked);
                }
            }
        }
        out
    }

    pub fn collect_custom_subkeys(&self) -> HashMap<PathBuf, HashSet<String>> {
        let mut out = HashMap::new();
        for cu in &self.backup.custom {
            if !cu.checked {
                continue;
            }
            let tkey = custom_tree_key(&cu.path);
            if let Some(roots) = self.backup.custom_tree.get(&tkey) {
                if let Some(picked) = collect_tree_selection(roots) {
                    out.insert(cu.path.clone(), picked);
                }
            }
        }
        out
    }

    pub fn collect_restore_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut out = HashMap::new();
        for (id, roots) in &self.restore.tree {
            if let Some(picked) = collect_tree_selection(roots) {
                out.insert(id.clone(), picked);
            }
        }
        out
    }

    fn build_backup_selection(&self, single: Option<RowKind>) -> crate::runner::BackupSelection {
        match single {
            Some(RowKind::BuiltIn(idx)) => crate::runner::BackupSelection {
                builtin: self
                    .backup
                    .probed
                    .get(idx)
                    .map(|p| vec![p.item.clone()])
                    .unwrap_or_default(),
                appdata: Vec::new(),
                custom: Vec::new(),
            },
            Some(RowKind::AppData(idx)) => crate::runner::BackupSelection {
                builtin: Vec::new(),
                appdata: self
                    .backup
                    .appdata
                    .get(idx)
                    .map(|a| {
                        let mut one = a.clone();
                        one.checked = true;
                        vec![one]
                    })
                    .unwrap_or_default(),
                custom: Vec::new(),
            },
            Some(RowKind::Custom(idx)) => crate::runner::BackupSelection {
                builtin: Vec::new(),
                appdata: Vec::new(),
                custom: self
                    .backup
                    .custom
                    .get(idx)
                    .map(|c| {
                        let mut one = c.clone();
                        one.checked = true;
                        vec![one]
                    })
                    .unwrap_or_default(),
            },
            None => collect_backup_selection(
                &self.backup.probed,
                &self.backup.checked,
                &self.backup.appdata,
                &self.backup.custom,
            ),
        }
    }

    pub unsafe fn start_backup(app: *mut AppState, single_row: Option<RowKind>) {
        // SAFETY: Validates backup destination, releases borrow across prompts/confirmations, and spawns worker.
        unsafe {
            let (chrome, lang, edit_root, enc_on, saved_pw, inc_pref) = {
                let st = &*app;
                (
                    st.chrome(),
                    st.lang,
                    st.ctrl.edit_root,
                    st.adv.encrypt_enabled,
                    st.adv.password.clone(),
                    st.adv.incremental,
                )
            };
            let raw_root = clean_root_input(&get_window_text(edit_root));
            if raw_root.as_os_str().is_empty() {
                show_msg(
                    chrome,
                    tr(lang, K::MainWindowTitle),
                    tr(lang, K::MsgChooseValidFolder),
                    MB_ICONWARNING,
                );
                return;
            }
            let backup_root = normalize_backup_target_root(raw_root);
            let root_disp = backup_root.to_string_lossy().to_string();
            set_window_text(edit_root, &root_disp);

            let (selection, total) = {
                let st = &mut *app;
                st.record_recent_root(&root_disp);
                let sel = st.build_backup_selection(single_row);
                let tot = sel.total();
                (sel, tot)
            };
            if total == 0 {
                return;
            }

            let password = if enc_on {
                if let Some(pw) = saved_pw {
                    Some(pw)
                } else {
                    let Some(pw) = prompt_password_dialog(
                        chrome,
                        tr(lang, K::TitleSetProtectPw),
                        tr(lang, K::PromptSetProtectPw),
                        true,
                    ) else {
                        return;
                    };
                    let st = &mut *app;
                    st.adv.password = Some(pw.clone());
                    st.update_advanced_buttons();
                    st.update_backup_summary();
                    st.layout();
                    Some(pw)
                }
            } else {
                None
            };

            let (stamp, created_iso) = local_timestamps();
            let inc_active = inc_pref && single_row.is_none();
            let backup_dir = if inc_active {
                backup_root.join("Backup_Latest")
            } else {
                backup_root.join(format!("Backup_{stamp}"))
            };
            let mode_desc = tr(
                lang,
                if inc_active {
                    if password.is_some() {
                        K::ModeDescEncInc
                    } else {
                        K::ModeDescInc
                    }
                } else if password.is_some() {
                    K::ModeDescEncSnap
                } else {
                    K::ModeDescSnap
                },
            );

            let dir_disp = backup_dir.display().to_string();
            if let Some(free) = disk_free_bytes(&backup_root) {
                if free < 256 * 1024 * 1024 {
                    let warn = fmt_low_disk_space_confirm(
                        lang,
                        &format_bytes(free),
                        ">= 256 MB",
                        &dir_disp,
                    );
                    if !ask_yes_no(chrome, tr(lang, K::TitleLowDiskSpace), &warn) {
                        if let Some(mut pw) = password {
                            zeroize_string(&mut pw);
                        }
                        return;
                    }
                }
            }
            let confirm = fmt_confirm_backup(lang, total, &dir_disp, mode_desc);
            if !ask_yes_no(chrome, tr(lang, K::TitleConfirmBackup), &confirm) {
                if let Some(mut pw) = password {
                    zeroize_string(&mut pw);
                }
                return;
            }

            let (hwnd, tx) = {
                let st = &mut *app;
                let cancel = CancelToken::new();
                st.active_cancel = Some(cancel.clone());
                let opts = BackupOptions {
                    incremental: inc_active,
                    mirror: inc_active && st.adv.mirror,
                    password,
                    builtin_subkeys: st.collect_backup_subkeys(),
                    appdata_subkeys: st.collect_appdata_subkeys(),
                    custom_subkeys: st.collect_custom_subkeys(),
                    lang,
                    cancel: Some(cancel),
                };
                let hdr = fmt_log_starting_backup(lang, total, mode_desc, &dir_disp);
                st.begin_worker(total, &hdr);
                let hwnd = st.hwnd as isize;
                let tx = st.tx.clone();
                spawn_backup_worker(hwnd, tx.clone(), backup_dir, created_iso, selection, opts);
                (hwnd, tx)
            };
            let _ = (hwnd, tx);
        }
    }

    pub unsafe fn run_dry_run_preview(app: *mut AppState) {
        // SAFETY: Drops borrow before any error dialog; spawns non-mutating dry-run worker.
        unsafe {
            let (busy, chrome, lang, raw_root) = {
                let st = &*app;
                (
                    st.busy,
                    st.chrome(),
                    st.lang,
                    clean_root_input(&get_window_text(st.ctrl.edit_root)),
                )
            };
            if busy {
                return;
            }
            if raw_root.as_os_str().is_empty() {
                show_msg(
                    chrome,
                    tr(lang, K::MainWindowTitle),
                    tr(lang, K::MsgChooseValidFolder),
                    MB_ICONWARNING,
                );
                return;
            }
            let backup_root = normalize_backup_target_root(raw_root);
            let st = &mut *app;
            let selection = st.build_backup_selection(None);
            if selection.total() == 0 {
                return;
            }
            let inc_active = st.adv.incremental;
            let (stamp, _) = local_timestamps();
            let dest_dir = if inc_active {
                backup_root.join("Backup_Latest")
            } else {
                backup_root.join(format!("Backup_{stamp}"))
            };
            let mode_desc = tr(
                lang,
                if inc_active {
                    if st.adv.encrypt_enabled {
                        K::ModeDescEncInc
                    } else {
                        K::ModeDescInc
                    }
                } else if st.adv.encrypt_enabled {
                    K::ModeDescEncSnap
                } else {
                    K::ModeDescSnap
                },
            );
            let cancel = CancelToken::new();
            st.active_cancel = Some(cancel.clone());
            let opts = BackupOptions {
                incremental: inc_active,
                mirror: inc_active && st.adv.mirror,
                password: None,
                builtin_subkeys: st.collect_backup_subkeys(),
                appdata_subkeys: st.collect_appdata_subkeys(),
                custom_subkeys: st.collect_custom_subkeys(),
                lang,
                cancel: Some(cancel),
            };
            st.begin_worker(1, &format!("=== {} ===", tr(lang, K::BtnDryRun)));
            set_window_text(st.ctrl.lbl_status, tr(lang, K::StatusScanningTargets));
            spawn_dry_run_worker(
                st.hwnd as isize,
                st.tx.clone(),
                dest_dir,
                mode_desc.to_string(),
                selection,
                opts,
            );
        }
    }

    pub unsafe fn verify_selected_snapshot(app: *mut AppState) {
        // SAFETY: Drops borrow across password modal before launching verification worker.
        unsafe {
            let (busy, chrome, lang, snap_dir, snap_name, encrypted) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                (
                    st.busy,
                    st.chrome(),
                    st.lang,
                    snap.snapshot_dir.clone(),
                    snap.display_name.clone(),
                    snap.encrypted,
                )
            };
            if busy {
                return;
            }
            let password = if encrypted {
                let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
                let Some(pw) =
                    prompt_password_dialog(chrome, tr(lang, K::TitleVerifySnap), &prompt, false)
                else {
                    return;
                };
                Some(pw)
            } else {
                None
            };
            let st = &mut *app;
            let cancel = CancelToken::new();
            st.active_cancel = Some(cancel.clone());
            st.begin_worker(
                1,
                &format!("=== {} '{}' ===", tr(lang, K::BtnVerifySnap), snap_name),
            );
            set_window_text(st.ctrl.lbl_status, tr(lang, K::BtnVerifySnap));
            spawn_verify_snapshot_worker(
                st.hwnd as isize,
                st.tx.clone(),
                VerifySnapshotRequest {
                    snap_dir,
                    snap_name,
                    password,
                    encrypted,
                    lang,
                    cancel: Some(cancel),
                },
            );
        }
    }

    pub unsafe fn compare_snapshots(app: *mut AppState) {
        // SAFETY: Releases borrow across notice dialog, popup menu, and comparison viewer.
        unsafe {
            let (hwnd, chrome, anchor, lang, active, labels) = {
                let st = &*app;
                let labels: Vec<String> = st
                    .restore
                    .snapshots
                    .iter()
                    .map(|s| s.combo_label_lang(st.lang))
                    .collect();
                (
                    st.hwnd,
                    st.chrome(),
                    st.ctrl.btn_rs_snap_menu,
                    st.lang,
                    st.restore.active,
                    labels,
                )
            };
            if labels.len() < 2 {
                show_msg(
                    chrome,
                    tr(lang, K::TitleCompareSnap),
                    tr(lang, K::MsgNeedTwoSnapshots),
                    MB_ICONINFORMATION,
                );
                return;
            }
            let active = active.min(labels.len() - 1);
            let other_idx = if labels.len() == 2 {
                usize::from(active == 0)
            } else {
                let menu = CreatePopupMenu();
                for (i, label) in labels.iter().enumerate() {
                    if i == active {
                        continue;
                    }
                    let w = to_wide(label);
                    AppendMenuW(menu, MF_STRING, 5000 + i, w.as_ptr());
                }
                let pt = popup_anchor_below(anchor);
                SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                ) as usize;
                DestroyMenu(menu);
                if cmd < 5000 {
                    return;
                }
                cmd - 5000
            };

            let report = {
                let st = &*app;
                let Some(snap_a) = st.restore.snapshots.get(other_idx) else {
                    return;
                };
                let Some(snap_b) = st.restore.snapshots.get(active) else {
                    return;
                };
                compare_snapshots_report(snap_a, snap_b, lang)
            };
            show_text_viewer_dialog(chrome, tr(lang, K::TitleCompareSnap), &report);
        }
    }

    pub unsafe fn start_restore(app: *mut AppState, single_entry: Option<usize>) {
        // SAFETY: Drops borrow across password, close-apps, and low-space modals before launching worker.
        unsafe {
            let (
                chrome,
                lang,
                is_admin,
                snap_dir,
                snap_name,
                snap_user,
                snap_encrypted,
                snap_bytes,
                all_pkgs,
                entries,
                selected_keys,
            ) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                let entries: Vec<ManifestEntry> = if let Some(idx) = single_entry {
                    let Some(e) = snap.manifest.items.get(idx) else {
                        return;
                    };
                    vec![e.clone()]
                } else {
                    collect_restore_entries(&snap.manifest.items, &st.restore.checked)
                };
                if entries.is_empty() {
                    return;
                }
                (
                    st.chrome(),
                    st.lang,
                    st.is_admin,
                    snap.snapshot_dir.clone(),
                    snap.display_name.clone(),
                    snap.manifest.username.clone(),
                    snap.encrypted,
                    snap.size_bytes,
                    snap.all_packages(),
                    entries,
                    st.restore
                        .package_keys
                        .iter()
                        .cloned()
                        .collect::<HashSet<_>>(),
                )
            };

            let password = if snap_encrypted {
                let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
                let Some(pw) =
                    prompt_password_dialog(chrome, tr(lang, K::TitleUnlockSnap), &prompt, false)
                else {
                    return;
                };
                Some(pw)
            } else {
                None
            };

            let mut warn = build_restore_warning_lang(&snap_name, &entries, is_admin, lang);
            let running = running_restore_processes(&entries);
            if !running.is_empty() {
                warn.push_str("\n\n");
                warn.push_str(&fmt_running_apps_warn(lang, &running.join(", ")));
                let dlg = show_fluent_dialog(FluentDialogOpts {
                    chrome,
                    title: tr(lang, K::TitleConfirmRestore),
                    body: &warn,
                    tone: FluentDialogTone::Warning,
                    checkbox: Some((tr(lang, K::ChkCloseRunningApps), true)),
                    buttons: vec![
                        FluentDialogBtn {
                            id: IDYES,
                            label: tr(lang, K::BtnYes),
                            style: crate::theme::ButtonStyle::Primary,
                            is_default: true,
                        },
                        FluentDialogBtn {
                            id: IDNO,
                            label: tr(lang, K::BtnNo),
                            style: crate::theme::ButtonStyle::Secondary,
                            is_default: false,
                        },
                    ],
                });
                if dlg.button_id != IDYES {
                    if let Some(mut pw) = password {
                        zeroize_string(&mut pw);
                    }
                    return;
                }
                if dlg.checked {
                    let refs: Vec<&str> = running.iter().map(|s| s.as_str()).collect();
                    let closed = terminate_processes(&refs);
                    if closed > 0 {
                        (&mut *app).append_log(&format!(
                            "[Pre-Restore] Closed {closed} running app process(es): {}",
                            running.join(", ")
                        ));
                    }
                }
            } else if !ask_yes_no(chrome, tr(lang, K::TitleConfirmRestore), &warn) {
                if let Some(mut pw) = password {
                    zeroize_string(&mut pw);
                }
                return;
            }

            if snap_encrypted {
                let need = snap_bytes.saturating_add(128 * 1024 * 1024);
                let tmp = std::env::temp_dir();
                if let Some(free) = disk_free_bytes(&tmp) {
                    if free < need {
                        let msg = fmt_low_disk_space_confirm(
                            lang,
                            &format_bytes(free),
                            &format_bytes(need),
                            &tmp.display().to_string(),
                        );
                        if !ask_yes_no(chrome, tr(lang, K::TitleLowDiskSpace), &msg) {
                            if let Some(mut pw) = password {
                                zeroize_string(&mut pw);
                            }
                            return;
                        }
                    }
                }
            }

            let selected_packages = if entries.iter().any(|e| e.id == "apps_list") {
                all_pkgs
                    .into_iter()
                    .filter(|p| selected_keys.contains(&p.key()))
                    .collect()
            } else {
                Vec::new()
            };

            let st = &mut *app;
            let cancel = CancelToken::new();
            st.active_cancel = Some(cancel.clone());
            let opts = RestoreOptions {
                password,
                selected_packages,
                item_subkeys: st.collect_restore_subkeys(),
                lang,
                cancel: Some(cancel),
            };
            let hdr =
                fmt_log_starting_restore(lang, entries.len(), &snap_dir.display().to_string());
            st.begin_worker(entries.len(), &hdr);
            spawn_restore_worker(
                st.hwnd as isize,
                st.tx.clone(),
                snap_dir,
                snap_user,
                entries,
                opts,
            );
        }
    }

    pub unsafe fn open_backup_item_source(app: *mut AppState, kind: RowKind) {
        // SAFETY: Drops borrow before Explorer launch or missing-folder message box.
        unsafe {
            let (chrome, lang, path) = {
                let st = &*app;
                let path: Option<PathBuf> = match kind {
                    RowKind::BuiltIn(idx) => {
                        let Some(p) = st.backup.probed.get(idx) else {
                            return;
                        };
                        match &p.item.strategy {
                            ItemStrategy::FolderPairs { pairs, .. } => pairs
                                .iter()
                                .find(|(_, d)| d.exists())
                                .map(|(_, d)| d.clone()),
                            ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                                Some(user_data_dir.clone())
                            }
                            ItemStrategy::GeckoBrowser { root_dir, .. } => Some(root_dir.clone()),
                            ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
                            ItemStrategy::UserFonts => Some(
                                appdata_local()
                                    .join("Microsoft")
                                    .join("Windows")
                                    .join("Fonts"),
                            ),
                            ItemStrategy::HostsFile => Some(hosts_dir_path()),
                            _ => None,
                        }
                    }
                    RowKind::AppData(ap_idx) => st.backup.appdata.get(ap_idx).map(|ap| {
                        if ap.scope_roaming {
                            appdata_roaming().join(&ap.folder)
                        } else {
                            appdata_local().join(&ap.folder)
                        }
                    }),
                    RowKind::Custom(cu_idx) => {
                        st.backup.custom.get(cu_idx).map(|cu| cu.path.clone())
                    }
                };
                (st.chrome(), st.lang, path)
            };
            match path {
                Some(dir) if dir.exists() => {
                    let target = if dir.is_file() {
                        dir.parent().unwrap_or(&dir)
                    } else {
                        dir.as_path()
                    };
                    open_in_explorer(target);
                }
                _ => show_msg(
                    chrome,
                    tr(lang, K::TitleOpenSource),
                    tr(lang, K::MsgNoLocalFolder),
                    MB_ICONINFORMATION,
                ),
            }
        }
    }

    pub unsafe fn open_restore_item_target(app: *mut AppState, entry_idx: usize) {
        // SAFETY: Drops borrow before Explorer launch or notice dialog.
        unsafe {
            let (chrome, lang, path) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                let Some(entry) = snap.manifest.items.get(entry_idx) else {
                    return;
                };
                let path = match entry.kind {
                    EntryKind::AppDataRoaming => entry
                        .target_name
                        .as_ref()
                        .map(|n| appdata_roaming().join(n)),
                    EntryKind::AppDataLocal => {
                        entry.target_name.as_ref().map(|n| appdata_local().join(n))
                    }
                    EntryKind::CustomPath => entry
                        .original_path
                        .as_deref()
                        .map(|o| remap_user_path(std::path::Path::new(o), &snap.manifest.username)),
                    EntryKind::BuiltIn => {
                        let builtins = build_builtin_items();
                        if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                            match &def.strategy {
                                ItemStrategy::FolderPairs { pairs, .. } => {
                                    pairs.first().map(|(_, p)| p.clone())
                                }
                                ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                                    Some(user_data_dir.clone())
                                }
                                ItemStrategy::GeckoBrowser { root_dir, .. } => {
                                    Some(root_dir.clone())
                                }
                                ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
                                ItemStrategy::HostsFile => Some(hosts_dir_path()),
                                _ => Some(user_profile()),
                            }
                        } else {
                            None
                        }
                    }
                };
                (st.chrome(), st.lang, path)
            };
            if let Some(p) = path {
                let open_p = if p.exists() {
                    if p.is_file() {
                        p.parent().unwrap_or(&p).to_path_buf()
                    } else {
                        p
                    }
                } else {
                    p.parent().unwrap_or(&p).to_path_buf()
                };
                if open_p.exists() {
                    open_in_explorer(&open_p);
                    return;
                }
            }
            show_msg(
                chrome,
                tr(lang, K::TitleOpenTarget),
                tr(lang, K::MsgTargetNotExist),
                MB_ICONINFORMATION,
            );
        }
    }

    pub unsafe fn show_backup_context_menu(app: *mut AppState, lv_row: usize, pt: POINT) {
        // SAFETY: Reads row info, drops borrow across popup menu, and dispatches cleanly.
        unsafe {
            let (hwnd, lv_backup, lang, row_kind, expandable, is_exp, nested_src) = {
                let st = &*app;
                let Some(row) = st.backup.rows.get(lv_row) else {
                    return;
                };
                let (expandable, is_exp, nested_src) = match row.kind {
                    RowKind::BuiltIn(item_idx) => {
                        let Some(p) = st.backup.probed.get(item_idx) else {
                            return;
                        };
                        if row.path.is_empty() {
                            let exp = st.backup.expandable[item_idx];
                            (exp, exp && st.backup.expanded.contains(&p.item.id), None)
                        } else if let Some(node) = st
                            .backup
                            .tree
                            .get(&p.item.id)
                            .and_then(|r| node_at(r, &row.path))
                        {
                            (node.expandable, node.expanded, node.fs_path.clone())
                        } else {
                            (false, false, None)
                        }
                    }
                    RowKind::AppData(ap_idx) => {
                        let Some(ap) = st.backup.appdata.get(ap_idx) else {
                            return;
                        };
                        let k = appdata_tree_key(ap);
                        if row.path.is_empty() {
                            let dir = if ap.scope_roaming {
                                appdata_roaming().join(&ap.folder)
                            } else {
                                appdata_local().join(&ap.folder)
                            };
                            (
                                dir.is_dir(),
                                dir.is_dir() && st.backup.appdata_expanded.contains(&k),
                                Some(dir),
                            )
                        } else if let Some(node) = st
                            .backup
                            .appdata_tree
                            .get(&k)
                            .and_then(|r| node_at(r, &row.path))
                        {
                            (node.expandable, node.expanded, node.fs_path.clone())
                        } else {
                            (false, false, None)
                        }
                    }
                    RowKind::Custom(cu_idx) => {
                        let Some(cu) = st.backup.custom.get(cu_idx) else {
                            return;
                        };
                        let k = custom_tree_key(&cu.path);
                        if row.path.is_empty() {
                            (
                                cu.path.is_dir(),
                                cu.path.is_dir() && st.backup.custom_expanded.contains(&k),
                                Some(cu.path.clone()),
                            )
                        } else if let Some(node) = st
                            .backup
                            .custom_tree
                            .get(&k)
                            .and_then(|r| node_at(r, &row.path))
                        {
                            (node.expandable, node.expanded, node.fs_path.clone())
                        } else {
                            (false, false, None)
                        }
                    }
                };
                (
                    st.hwnd,
                    st.ctrl.lv_backup,
                    st.lang,
                    row.kind,
                    expandable,
                    is_exp,
                    nested_src,
                )
            };

            let is_chk = lv_is_checked(lv_backup, lv_row);
            let menu = CreatePopupMenu();
            let add = |id: usize, txt: &str, enabled: bool| {
                let w = to_wide(txt);
                let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
                AppendMenuW(menu, flags, id, w.as_ptr());
            };
            add(
                CTX_BK_TOGGLE,
                tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }),
                true,
            );
            add(
                CTX_BK_EXPAND,
                tr(lang, if is_exp { K::CtxCollapse } else { K::CtxExpand }),
                expandable,
            );
            add(CTX_BK_RUN_ONE, tr(lang, K::CtxBackupOne), true);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(CTX_BK_OPEN_SRC, tr(lang, K::CtxOpenSource), true);

            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                CTX_BK_TOGGLE => {
                    lv_set_checked(lv_backup, lv_row, !is_chk);
                    (&mut *app).on_backup_row_checked(lv_row, !is_chk);
                }
                CTX_BK_EXPAND => {
                    (&mut *app).toggle_backup_expand(lv_row);
                }
                CTX_BK_RUN_ONE => Self::start_backup(app, Some(row_kind)),
                CTX_BK_OPEN_SRC => {
                    if let Some(dir) = nested_src.filter(|d| d.exists()) {
                        let target = if dir.is_file() {
                            dir.parent().unwrap_or(&dir).to_path_buf()
                        } else {
                            dir
                        };
                        open_in_explorer(&target);
                    } else {
                        Self::open_backup_item_source(app, row_kind);
                    }
                }
                _ => {}
            }
        }
    }

    pub unsafe fn show_restore_context_menu(app: *mut AppState, lv_row: usize, pt: POINT) {
        // SAFETY: Drops borrows across context popup menu and any subsequent confirmation/edit dialogs.
        unsafe {
            let (
                hwnd,
                chrome,
                lv_restore,
                lang,
                entry_idx,
                is_custom,
                is_plain,
                expandable,
                is_exp,
                nested_bak,
                snap_sub_bak,
                restorable,
            ) = {
                let st = &*app;
                let Some(row) = st.restore.rows.get(lv_row) else {
                    return;
                };
                let RowKind::BuiltIn(entry_idx) = row.kind else {
                    return;
                };
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                let Some(entry) = snap.manifest.items.get(entry_idx) else {
                    return;
                };
                let (expandable, is_exp, nested_bak) = if row.path.is_empty() {
                    let exp = st.restore.expandable[entry_idx];
                    (exp, exp && st.restore.expanded.contains(&entry.id), None)
                } else if let Some(node) = st
                    .restore
                    .tree
                    .get(&entry.id)
                    .and_then(|r| node_at(r, &row.path))
                {
                    (node.expandable, node.expanded, node.fs_path.clone())
                } else {
                    (false, false, None)
                };
                (
                    st.hwnd,
                    st.chrome(),
                    st.ctrl.lv_restore,
                    st.lang,
                    entry_idx,
                    entry.kind == EntryKind::CustomPath,
                    !snap.encrypted,
                    expandable,
                    is_exp,
                    nested_bak,
                    snap.snapshot_dir.join(&entry.subdir),
                    entry.restorable,
                )
            };

            let is_chk = lv_is_checked(lv_restore, lv_row);
            let menu = CreatePopupMenu();
            let add = |id: usize, txt: &str, enabled: bool| {
                let w = to_wide(txt);
                let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
                AppendMenuW(menu, flags, id, w.as_ptr());
            };
            add(
                CTX_RS_TOGGLE,
                tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }),
                true,
            );
            add(
                CTX_RS_EXPAND,
                tr(lang, if is_exp { K::CtxCollapse } else { K::CtxExpand }),
                expandable,
            );
            add(CTX_RS_RUN_ONE, tr(lang, K::CtxRestoreOne), restorable);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(CTX_RS_OPEN_BAK, tr(lang, K::CtxOpenBackupSub), is_plain);
            add(CTX_RS_OPEN_DST, tr(lang, K::CtxOpenTarget), true);
            add(CTX_RS_EDIT_PATH, tr(lang, K::CtxEditCustomPath), is_custom);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(CTX_RS_DELETE_ITEM, tr(lang, K::CtxDeleteFromSnap), is_plain);

            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                CTX_RS_TOGGLE => {
                    lv_set_checked(lv_restore, lv_row, !is_chk);
                    (&mut *app).on_restore_row_checked(lv_row, !is_chk);
                }
                CTX_RS_EXPAND => {
                    (&mut *app).toggle_restore_expand(lv_row);
                }
                CTX_RS_RUN_ONE => Self::start_restore(app, Some(entry_idx)),
                CTX_RS_OPEN_BAK => {
                    if let Some(dir) = nested_bak.filter(|d| d.exists()) {
                        let target = if dir.is_file() {
                            dir.parent().unwrap_or(&dir).to_path_buf()
                        } else {
                            dir
                        };
                        open_in_explorer(&target);
                    } else if snap_sub_bak.exists() {
                        open_in_explorer(&snap_sub_bak);
                    }
                }
                CTX_RS_OPEN_DST => Self::open_restore_item_target(app, entry_idx),
                CTX_RS_EDIT_PATH => {
                    let (curr, label) = {
                        let st = &*app;
                        let Some(s) = st.restore.snapshots.get(st.restore.active) else {
                            return;
                        };
                        let Some(e) = s.manifest.items.get(entry_idx) else {
                            return;
                        };
                        (
                            e.original_path.clone().unwrap_or_default(),
                            e.display.clone(),
                        )
                    };
                    if let Some(new_p) = prompt_folder_path_dialog(
                        chrome,
                        tr(lang, K::TitleEditTargetPath),
                        &fmt_edit_target_prompt(lang, &label),
                        &curr,
                    ) {
                        let err = {
                            let st = &mut *app;
                            if let Some(s) = st.restore.snapshots.get_mut(st.restore.active) {
                                match update_custom_entry_target_lang(s, entry_idx, &new_p, lang) {
                                    Ok(()) => {
                                        st.append_log(&fmt_log_updated_target(lang, &new_p));
                                        st.load_active_snapshot_rows();
                                        None
                                    }
                                    Err(e) => Some(format!("{e:#}")),
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(err) = err {
                            show_msg(chrome, tr(lang, K::TitleUpdateFailed), &err, MB_ICONERROR);
                        }
                    }
                }
                CTX_RS_DELETE_ITEM => {
                    let item_name = {
                        let st = &*app;
                        let Some(s) = st.restore.snapshots.get(st.restore.active) else {
                            return;
                        };
                        let Some(e) = s.manifest.items.get(entry_idx) else {
                            return;
                        };
                        s.format_restore_row_lang(e, lang).0
                    };
                    let msg = fmt_confirm_delete_item(lang, &item_name);
                    if ask_yes_no(chrome, tr(lang, K::TitleDeleteFromSnap), &msg) {
                        let err = {
                            let st = &mut *app;
                            if let Some(s) = st.restore.snapshots.get_mut(st.restore.active) {
                                match delete_entry_from_snapshot_lang(s, entry_idx, lang) {
                                    Ok(()) => {
                                        st.append_log(&fmt_log_deleted_item(lang, &item_name));
                                        st.refresh_snapshots();
                                        None
                                    }
                                    Err(e) => Some(format!("{e:#}")),
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(err) = err {
                            show_msg(chrome, tr(lang, K::TitleDeleteFailed), &err, MB_ICONERROR);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub unsafe fn encrypt_or_unlock_selected_snapshot(app: *mut AppState, encrypt: bool) {
        // SAFETY: Releases borrow across password prompt and passes CancelToken to worker.
        unsafe {
            let (chrome, lang, snap_name, dir) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                (
                    st.chrome(),
                    st.lang,
                    snap.display_name.clone(),
                    snap.snapshot_dir.clone(),
                )
            };
            let title = tr(
                lang,
                if encrypt {
                    K::TitleEncryptSnap
                } else {
                    K::TitleDecryptSnap
                },
            );
            let prompt = if encrypt {
                fmt_encrypt_snap_prompt(lang, &snap_name)
            } else {
                fmt_decrypt_snap_prompt(lang, &snap_name)
            };
            let Some(pw) = prompt_password_dialog(chrome, title, &prompt, encrypt) else {
                return;
            };
            let st = &mut *app;
            let cancel = CancelToken::new();
            st.active_cancel = Some(cancel.clone());
            st.begin_worker(1, &format!("=== {title} {} ===", dir.display()));
            spawn_snapshot_crypto_worker(
                st.hwnd as isize,
                st.tx.clone(),
                dir,
                pw,
                encrypt,
                lang,
                Some(cancel),
            );
        }
    }

    pub unsafe fn delete_selected_snapshot(app: *mut AppState) {
        // SAFETY: Releases borrow across delete confirmation and error dialog.
        unsafe {
            let (chrome, lang, dir) = {
                let st = &*app;
                let Some(snap) = st.restore.snapshots.get(st.restore.active) else {
                    return;
                };
                (st.chrome(), st.lang, snap.snapshot_dir.clone())
            };
            let dir_str = dir.display().to_string();
            let warn = fmt_confirm_delete_snap(lang, &dir_str);
            if !ask_yes_no(chrome, tr(lang, K::TitleDeleteSnap), &warn) {
                return;
            }
            match delete_snapshot_dir_lang(&dir, lang) {
                Ok(()) => {
                    let st = &mut *app;
                    st.append_log(&fmt_log_deleted_snap(lang, &dir_str));
                    st.refresh_snapshots();
                }
                Err(e) => show_msg(
                    chrome,
                    tr(lang, K::TitleDeleteFailed),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                ),
            }
        }
    }

    fn build_auto_config_from_ui(&self) -> AutoBackupConfig {
        // SAFETY: Reads UI schedule dropdowns & edit controls on the GUI thread.
        unsafe {
            let raw_root = clean_root_input(&get_window_text(self.ctrl.edit_root));
            let backup_root = normalize_backup_target_root(raw_root);
            let freq_idx = SendMessageW(self.ctrl.combo_adv_freq, CB_GETCURSEL, 0, 0);
            let frequency = match freq_idx {
                1 => ScheduleFrequency::Weekly,
                2 => ScheduleFrequency::OnLogon,
                _ => ScheduleFrequency::Daily,
            };
            let day_idx = SendMessageW(self.ctrl.combo_adv_day, CB_GETCURSEL, 0, 0);
            let weekly_day = WEEKLY_CODES[(day_idx.clamp(0, 6)) as usize].to_string();
            let time_hhmm = get_window_text(self.ctrl.edit_adv_time);
            let amode = SendMessageW(self.ctrl.combo_adv_amode, CB_GETCURSEL, 0, 0);
            let keep_idx = SendMessageW(self.ctrl.combo_adv_keep, CB_GETCURSEL, 0, 0);
            let keep_last_n = match keep_idx {
                0 => 0,
                1 => 3,
                2 => 5,
                _ => 10,
            };
            let builtin_ids: Vec<String> = self
                .backup
                .probed
                .iter()
                .enumerate()
                .filter(|(i, _)| self.backup.checked.get(*i).copied().unwrap_or(false))
                .map(|(_, p)| p.item.id.clone())
                .collect();
            let appdata: Vec<SavedAppData> = self
                .backup
                .appdata
                .iter()
                .filter(|a| a.checked)
                .map(|a| SavedAppData {
                    scope_roaming: a.scope_roaming,
                    folder: a.folder.clone(),
                })
                .collect();
            let custom_paths: Vec<PathBuf> = self
                .backup
                .custom
                .iter()
                .filter(|c| c.checked)
                .map(|c| c.path.clone())
                .collect();

            let encrypted_password_dpapi = if self.adv.encrypt_enabled {
                self.adv
                    .password
                    .as_deref()
                    .and_then(|pw| dpapi_protect_str(pw).ok())
                    .or_else(|| {
                        if self.adv.dpapi_saved {
                            load_auto_config(&default_config_path())
                                .ok()
                                .and_then(|c| c.encrypted_password_dpapi)
                        } else {
                            None
                        }
                    })
            } else {
                None
            };

            AutoBackupConfig {
                backup_root,
                incremental: amode == 0,
                mirror: self.adv.mirror,
                keep_last_n,
                frequency,
                weekly_day,
                time_hhmm,
                builtin_ids,
                fallback_to_recommended_if_empty: false,
                appdata,
                custom_paths,
                builtin_subkeys: self.collect_backup_subkeys(),
                appdata_subkeys: self.collect_appdata_subkeys(),
                custom_subkeys: self.collect_custom_subkeys(),
                encrypt: self.adv.encrypt_enabled && encrypted_password_dpapi.is_some(),
                encrypted_password_dpapi,
            }
        }
    }

    unsafe fn ensure_schedule_encryption_password(app: *mut AppState) -> bool {
        // SAFETY: Drops borrow across password modal before updating `AppState`.
        unsafe {
            let (needs_pw, chrome, lang) = {
                let st = &*app;
                (
                    st.adv.encrypt_enabled && st.adv.password.is_none() && !st.adv.dpapi_saved,
                    st.chrome(),
                    st.lang,
                )
            };
            if !needs_pw {
                return true;
            }
            let Some(pw) = prompt_password_dialog(
                chrome,
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
            ) else {
                return false;
            };
            let st = &mut *app;
            st.adv.password = Some(pw);
            st.update_advanced_buttons();
            st.update_backup_summary();
            st.layout();
            true
        }
    }

    pub unsafe fn save_and_enable_schedule(app: *mut AppState) {
        // SAFETY: Releases borrow across time validation, save error, and confirmation modals.
        unsafe {
            if !Self::ensure_schedule_encryption_password(app) {
                return;
            }
            let (chrome, lang, edit_time, mut cfg) = {
                let st = &*app;
                (
                    st.chrome(),
                    st.lang,
                    st.ctrl.edit_adv_time,
                    st.build_auto_config_from_ui(),
                )
            };
            let valid_time = if cfg.frequency == ScheduleFrequency::OnLogon {
                validate_hhmm_lang(&cfg.time_hhmm, lang).unwrap_or_else(|_| "03:00".to_string())
            } else {
                match validate_hhmm_lang(&cfg.time_hhmm, lang) {
                    Ok(t) => t,
                    Err(e) => {
                        show_msg(
                            chrome,
                            tr(lang, K::TitleInvalidTime),
                            &format!("{e}"),
                            MB_ICONWARNING,
                        );
                        return;
                    }
                }
            };
            cfg.time_hhmm = valid_time.clone();
            set_window_text(edit_time, &valid_time);

            let cfg_path = default_config_path();
            if let Err(e) = save_auto_config(&cfg_path, &cfg) {
                show_msg(
                    chrome,
                    tr(lang, K::TitleSaveCfgFailed),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                );
                return;
            }
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            match register_scheduled_task_with_day_lang(
                &exe,
                &cfg_path,
                cfg.frequency,
                &cfg.weekly_day,
                &valid_time,
                lang,
            ) {
                Ok(msg) => {
                    let cfg_str = cfg_path.display().to_string();
                    let target_str = cfg.backup_root.display().to_string();
                    {
                        let st = &mut *app;
                        st.adv.dpapi_saved = cfg.encrypted_password_dpapi.is_some();
                        st.append_log(&fmt_sched_ok_log(lang, &msg, &cfg_str));
                        st.refresh_schedule_status();
                        st.update_advanced_buttons();
                    }
                    let popup = fmt_auto_scheduled_msg(lang, &msg, &target_str, &cfg_str);
                    show_msg(
                        chrome,
                        tr(lang, K::TitleAutoScheduled),
                        &popup,
                        MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    (&mut *app).append_log(&format!("[Schedule] {e:#}"));
                    show_msg(
                        chrome,
                        tr(lang, K::TitleSchedError),
                        &format!("{:#}", e),
                        MB_ICONERROR,
                    );
                }
            }
        }
    }

    pub unsafe fn run_auto_backup_now(app: *mut AppState) {
        // SAFETY: Releases borrow across password prompt, then spawns cancellable auto-backup thread.
        unsafe {
            if !Self::ensure_schedule_encryption_password(app) {
                return;
            }
            let (lang, mut cfg, hwnd_raw, tx) = {
                let st = &*app;
                (
                    st.lang,
                    st.build_auto_config_from_ui(),
                    st.hwnd as isize,
                    st.tx.clone(),
                )
            };
            if let Ok(t) = validate_hhmm_lang(&cfg.time_hhmm, lang) {
                cfg.time_hhmm = t;
            }
            let cfg_path = default_config_path();
            let _ = save_auto_config(&cfg_path, &cfg);
            let cancel = CancelToken::new();
            {
                let st = &mut *app;
                st.active_cancel = Some(cancel.clone());
                st.begin_worker(1, tr(lang, K::LogAutoStarting));
            }
            std::thread::spawn(move || {
                let res = execute_auto_backup_with_cancel(&cfg, lang, Some(cancel));
                match res {
                    Ok(msg) => {
                        let _ = tx.send(WorkerEvent::Log(format!("[AutoBackup] {msg}")));
                        let _ = tx.send(WorkerEvent::Finished {
                            was_backup: true,
                            title: tr(lang, K::TitleAutoComplete).into(),
                            message: msg,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerEvent::Log(format!("[AutoBackup ERROR] {e:#}")));
                        let _ = tx.send(WorkerEvent::Finished {
                            was_backup: false,
                            title: tr(lang, K::TitleAutoFailed).into(),
                            message: format!("{:#}", e),
                        });
                    }
                }
                let _ = PostMessageW(
                    hwnd_raw as windows_sys::Win32::Foundation::HWND,
                    WM_APP_WORKER,
                    0,
                    0,
                );
            });
        }
    }

    pub unsafe fn sync_auto_backup_from_tab(app: *mut AppState) {
        // SAFETY: Drops borrow before showing any error dialog.
        unsafe {
            let (chrome, lang, cfg) = {
                let st = &*app;
                (st.chrome(), st.lang, st.build_auto_config_from_ui())
            };
            let cfg_path = default_config_path();
            match save_auto_config(&cfg_path, &cfg) {
                Ok(()) => {
                    let st = &mut *app;
                    st.adv.dpapi_saved = cfg.encrypted_password_dpapi.is_some();
                    st.append_log(&format!(
                        "[Schedule] Synced targets ({} built-in, {} AppData, {} custom) -> {}",
                        cfg.builtin_ids.len(),
                        cfg.appdata.len(),
                        cfg.custom_paths.len(),
                        cfg_path.display()
                    ));
                    st.refresh_schedule_status();
                    st.update_backup_summary();
                    st.update_advanced_buttons();
                }
                Err(e) => show_msg(
                    chrome,
                    tr(lang, K::TitleSaveCfgFailed),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                ),
            }
        }
    }

    pub unsafe fn disable_schedule(app: *mut AppState) {
        // SAFETY: Unregisters scheduled task and drops borrow before possible error dialog.
        unsafe {
            let (chrome, lang) = {
                let st = &*app;
                (st.chrome(), st.lang)
            };
            match unregister_scheduled_task() {
                Ok(()) => {
                    let st = &mut *app;
                    st.append_log(tr(lang, K::LogAutoRemoved));
                    st.refresh_schedule_status();
                }
                Err(e) => show_msg(
                    chrome,
                    tr(lang, K::TitleSchedError),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                ),
            }
        }
    }

    pub unsafe fn check_for_updates(app: *mut AppState) {
        // SAFETY: Begins cancellable GitHub Releases API check cleanly.
        unsafe {
            let st = &mut *app;
            if st.busy {
                return;
            }
            let lang = st.lang;
            let cancel = CancelToken::new();
            st.active_cancel = Some(cancel.clone());
            st.begin_worker(100, tr(lang, K::LogCheckingUpdate));
            set_window_text(st.ctrl.lbl_status, tr(lang, K::StatusCheckingUpdate));
            SendMessageW(st.ctrl.progress, PBM_SETPOS, 20, 0);
            spawn_check_update_worker(st.hwnd as isize, st.tx.clone(), cancel);
        }
    }

    pub unsafe fn handle_update_check_result(
        app: *mut AppState,
        res: Result<CheckOutcome, String>,
    ) {
        // SAFETY: Drops borrow across update status & confirmation dialogs.
        unsafe {
            let (chrome, lang, hwnd, tx, progress, lbl_status) = {
                let st = &mut *app;
                st.set_busy(false);
                SendMessageW(st.ctrl.progress, PBM_SETPOS, 0, 0);
                set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                (
                    st.chrome(),
                    st.lang,
                    st.hwnd as isize,
                    st.tx.clone(),
                    st.ctrl.progress,
                    st.ctrl.lbl_status,
                )
            };

            match res {
                Err(err) => {
                    let msg = fmt_update_check_failed(lang, &err);
                    (&mut *app).append_log(&format!("[Update] {err}"));
                    show_msg(chrome, tr(lang, K::TitleAppUpdate), &msg, MB_ICONWARNING);
                }
                Ok(CheckOutcome::NoReleasesYet) => {
                    let msg = fmt_update_no_releases(lang, CURRENT_VERSION);
                    (&mut *app).append_log(&format!(
                        "[Update] {} (v{CURRENT_VERSION})",
                        tr(lang, K::MsgNoReleasesYet)
                    ));
                    show_msg(
                        chrome,
                        tr(lang, K::TitleAppUpdate),
                        &msg,
                        MB_ICONINFORMATION,
                    );
                }
                Ok(CheckOutcome::Ready(info)) if !info.has_update => {
                    let msg =
                        fmt_update_up_to_date(lang, &info.current_version, &info.latest_version);
                    (&mut *app).append_log(&format!(
                        "[OK] Rust Restore v{} is up to date (GitHub: v{}).",
                        info.current_version, info.latest_version
                    ));
                    show_msg(
                        chrome,
                        tr(lang, K::TitleAppUpdate),
                        &msg,
                        MB_ICONINFORMATION,
                    );
                }
                Ok(CheckOutcome::Ready(info)) => {
                    let prompt = fmt_update_available_prompt(
                        lang,
                        &info.current_version,
                        &info.latest_version,
                        &info.release_name,
                        &info.published_date,
                        &info.notes_preview,
                    );
                    if !ask_yes_no(chrome, tr(lang, K::TitleAppUpdate), &prompt) {
                        (&mut *app).append_log(tr(lang, K::MsgUpdateCanceled));
                        return;
                    }
                    if let Ok(exe) = std::env::current_exe() {
                        if let Some(dir) = exe.parent() {
                            if let Err(err) = verify_dir_writable(dir) {
                                let err_str = format!("{err:#}");
                                let msg = fmt_update_failed_msg(lang, &err_str);
                                (&mut *app).append_log(&format!("[Update] {err_str}"));
                                show_msg(chrome, tr(lang, K::TitleAppUpdate), &msg, MB_ICONERROR);
                                return;
                            }
                        }
                    }
                    let start_log = format!(
                        "[Update] v{} -> v{}",
                        info.current_version, info.latest_version
                    );
                    let cancel = CancelToken::new();
                    {
                        let st = &mut *app;
                        st.active_cancel = Some(cancel.clone());
                        st.begin_worker(100, &start_log);
                    }
                    let _ = progress;
                    set_window_text(lbl_status, tr(lang, K::StatusDownloadingUpdate));
                    spawn_apply_update_worker(hwnd, tx, info.release, lang, cancel);
                }
            }
        }
    }

    pub unsafe fn drain_worker_events(app: *mut AppState) {
        // SAFETY: Re-entrancy-guarded worker queue drain; never holds `&mut AppState` across modal loops.
        unsafe {
            if (*app).draining_worker {
                return;
            }
            (*app).draining_worker = true;
            let _guard = DrainGuard(app);

            loop {
                let next_ev = (*app).rx.try_recv().ok();
                let Some(ev) = next_ev else {
                    break;
                };
                match ev {
                    WorkerEvent::Log(line) => (&mut *app).append_log(&line),
                    WorkerEvent::Progress(step, total, status) => {
                        let st = &*app;
                        SendMessageW(st.ctrl.progress, PBM_SETRANGE32, 0, total.max(1) as LPARAM);
                        SendMessageW(st.ctrl.progress, PBM_SETPOS, step as WPARAM, 0);
                        set_window_text(st.ctrl.lbl_status, &status);
                    }
                    WorkerEvent::Finished {
                        was_backup,
                        title,
                        message,
                    } => {
                        let lower = message.to_ascii_lowercase();
                        let failed = lower.contains("err:") || lower.contains("failed");
                        let (chrome, lang, progress) = {
                            let st = &mut *app;
                            st.set_busy(false);
                            set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                            let hi = SendMessageW(st.ctrl.progress, PBM_GETRANGE, 0, 0).max(1);
                            SendMessageW(
                                st.ctrl.progress,
                                PBM_SETPOS,
                                if failed { 0 } else { hi as WPARAM },
                                0,
                            );
                            st.trigger_snapshots_refresh();
                            if was_backup {
                                st.trigger_backup_scan();
                            }
                            (st.chrome(), st.lang, st.ctrl.progress)
                        };
                        let tone = if failed {
                            FluentDialogTone::Warning
                        } else {
                            FluentDialogTone::Success
                        };
                        let _ = show_fluent_dialog(FluentDialogOpts {
                            chrome,
                            title: &title,
                            body: &message,
                            tone,
                            checkbox: None,
                            buttons: vec![FluentDialogBtn {
                                id: IDOK,
                                label: tr(lang, K::DlgOk),
                                style: crate::theme::ButtonStyle::Primary,
                                is_default: true,
                            }],
                        });
                        SendMessageW(progress, PBM_SETPOS, 0, 0);
                    }
                    WorkerEvent::DryRunReady(res) => {
                        let (chrome, lang) = {
                            let st = &mut *app;
                            st.set_busy(false);
                            SendMessageW(st.ctrl.progress, PBM_SETPOS, 0, 0);
                            set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                            (st.chrome(), st.lang)
                        };
                        match res {
                            Ok(report) => {
                                show_text_viewer_dialog(chrome, tr(lang, K::TitleDryRun), &report)
                            }
                            Err(err) => {
                                show_msg(chrome, tr(lang, K::TitleDryRun), &err, MB_ICONWARNING)
                            }
                        }
                    }
                    WorkerEvent::VerifyReady(res) => {
                        let (chrome, lang) = {
                            let st = &mut *app;
                            st.set_busy(false);
                            SendMessageW(st.ctrl.progress, PBM_SETPOS, 0, 0);
                            set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                            (st.chrome(), st.lang)
                        };
                        match res {
                            Ok(msg) => {
                                (&mut *app).append_log(&format!("[OK] {msg}"));
                                show_msg(
                                    chrome,
                                    tr(lang, K::TitleVerifySnap),
                                    &msg,
                                    MB_ICONINFORMATION,
                                );
                            }
                            Err(err) => {
                                (&mut *app).append_log(&format!("[Verify ERROR] {err}"));
                                show_msg(chrome, tr(lang, K::TitleVerifySnap), &err, MB_ICONERROR);
                            }
                        }
                    }
                    WorkerEvent::UpdateCheckFinished(res) => {
                        Self::handle_update_check_result(app, res);
                    }
                    WorkerEvent::UpdateReadyToRestart { version } => {
                        let hwnd = {
                            let st = &mut *app;
                            st.append_log(&fmt_update_restarting_log(st.lang, &version));
                            st.persist_ui_prefs();
                            st.wipe_secrets();
                            st.set_busy(false);
                            st.hwnd
                        };
                        DestroyWindow(hwnd);
                    }
                    WorkerEvent::UpdateFailed(err) => {
                        let (chrome, lang) = {
                            let st = &mut *app;
                            st.set_busy(false);
                            SendMessageW(st.ctrl.progress, PBM_SETPOS, 0, 0);
                            set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                            st.append_log(&format!("[Update] {err}"));
                            (st.chrome(), st.lang)
                        };
                        let msg = fmt_update_failed_msg(lang, &err);
                        show_msg(chrome, tr(lang, K::TitleAppUpdate), &msg, MB_ICONERROR);
                    }
                    WorkerEvent::BackupScanReady { probed, expandable } => {
                        (&mut *app).apply_backup_scan_ready(probed, expandable);
                    }
                    WorkerEvent::SnapshotsReady {
                        root,
                        snaps,
                        free_bytes,
                    } => {
                        (&mut *app).apply_snapshots_ready(root, snaps, free_bytes);
                    }
                    WorkerEvent::AppDataReady {
                        choices,
                        open_picker,
                    } => {
                        let should_open = {
                            let st = &mut *app;
                            let was_cancelled = st
                                .active_cancel
                                .as_ref()
                                .is_some_and(CancelToken::is_cancelled);
                            if open_picker {
                                st.set_busy(false);
                                set_window_text(st.ctrl.lbl_status, tr(st.lang, K::Ready));
                            }
                            let prev_checked: HashSet<String> = st
                                .backup
                                .appdata
                                .iter()
                                .filter(|c| c.checked)
                                .map(AppDataChoice::label)
                                .collect();
                            let pending_ap = std::mem::take(&mut st.backup.pending_appdata);
                            let mut merged = choices;
                            for c in &mut merged {
                                let hit_prev = prev_checked.contains(&c.label());
                                let hit_saved = pending_ap.iter().any(|s| {
                                    s.scope_roaming == c.scope_roaming
                                        && s.folder.eq_ignore_ascii_case(&c.folder)
                                });
                                if hit_prev || hit_saved {
                                    c.checked = true;
                                }
                            }
                            st.backup.appdata = merged;
                            let has_checked = st.backup.appdata.iter().any(|c| c.checked);
                            let open =
                                open_picker && !was_cancelled && !st.backup.appdata.is_empty();
                            if !open && has_checked {
                                st.rebuild_backup_tree();
                            }
                            open
                        };
                        if should_open {
                            Self::open_appdata_picker(app);
                        }
                    }
                    WorkerEvent::ScheduleStatusReady(stat) => {
                        set_window_text((*app).ctrl.lbl_adv_sched_stat, &stat);
                    }
                    WorkerEvent::ToolsStatusReady(wg, sc_ok, ch) => {
                        (*app).adv.tools_status = Some((wg, sc_ok, ch));
                    }
                }
            }
            let _ = InvalidateRect((*app).ctrl.page_adv, std::ptr::null(), 0);
        }
    }
}
