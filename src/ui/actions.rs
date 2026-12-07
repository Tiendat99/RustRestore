//! UI actions: backup/restore/dry-run/verify/compare, pickers, MRU, log toolbar, schedules, updates.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::Result;
use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Controls::{EM_SCROLLCARET, EM_SETSEL, PBM_SETPOS, PBM_SETRANGE32};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow, GetWindowRect, GetWindowTextLengthW,
    PostMessageW, SendMessageW, SetForegroundWindow, TrackPopupMenu, CB_GETCURSEL, CB_SETCURSEL,
    IDNO, IDOK, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CLOSE,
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
    fmt_update_restarting_log, fmt_update_up_to_date, tr, K,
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
    default_config_path, execute_auto_backup_with_config_lang, load_auto_config,
    register_scheduled_task_lang, save_auto_config, unregister_scheduled_task, validate_hhmm_lang,
    AutoBackupConfig, SavedAppData, ScheduleFrequency,
};
use crate::targets::{
    build_builtin_items, collect_tree_selection, EntryKind, ItemStrategy, ManifestEntry,
};
use crate::updater::{
    spawn_apply_update_worker, spawn_check_update_worker, verify_dir_writable, CheckOutcome,
    CURRENT_VERSION,
};
use crate::win::{
    appdata_local, appdata_roaming, atomic_write, disk_free_bytes, local_timestamps,
    open_in_explorer, program_data, remap_user_path, terminate_processes, to_wide, user_profile,
    CancelToken, PackageSource,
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

impl AppState {
    pub unsafe fn prompt_relaunch_admin(&self) {
        if self.busy {
            return;
        }
        // SAFETY: Prompts confirmation with themed Fluent dialog and triggers UAC relaunch if accepted.
        unsafe {
            if self.is_admin {
                show_msg(
                    self.chrome(),
                    tr(self.lang, K::PrivAdmin),
                    tr(self.lang, K::PrivAdmin),
                    MB_ICONINFORMATION,
                );
                return;
            }
            if ask_yes_no(
                self.chrome(),
                tr(self.lang, K::TitleRunAsAdmin),
                tr(self.lang, K::MsgRunAsAdminConfirm),
            ) && relaunch_as_admin()
            {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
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

    pub unsafe fn set_tools_status_label(&self, wg: bool, sc_ok: bool, ch: bool) {
        let lang = self.lang;
        let yes = tr(lang, K::ToolAvailable);
        let no = tr(lang, K::ToolNotFound);
        let txt = fmt_cli_tools_status(
            lang,
            if wg { yes } else { no },
            if sc_ok { yes } else { no },
            if ch { yes } else { no },
        );
        // SAFETY: Sets text on owned status static control.
        unsafe {
            set_window_text(self.ctrl.lbl_adv_tools, &txt);
        }
    }

    pub unsafe fn update_advanced_buttons(&self) {
        let has_snap = !self.restore.snapshots.is_empty();
        let snap_enc = self
            .restore
            .snapshots
            .get(self.restore.active)
            .is_some_and(|s| s.encrypted);
        // SAFETY: Updates Advanced Tab control enablement & password status cleanly.
        unsafe {
            set_enabled(
                self.ctrl.btn_adv_enc_snap,
                !self.busy && has_snap && !snap_enc,
            );
            set_enabled(
                self.ctrl.btn_adv_dec_snap,
                !self.busy && has_snap && snap_enc,
            );
            set_enabled(self.ctrl.btn_adv_del_snap, !self.busy && has_snap);

            let pw_stat = tr(
                self.lang,
                if !self.adv.encrypt_enabled {
                    K::PwStatOff
                } else if self.adv.password.is_some() {
                    K::PwStatSet
                } else {
                    K::PwStatPrompt
                },
            );
            set_window_text(self.ctrl.lbl_adv_pw_stat, pw_stat);
        }
    }

    pub unsafe fn load_advanced_defaults(&mut self) {
        let cfg_path = default_config_path();
        // SAFETY: Initializes schedule dropdowns/textboxes and updates Advanced status labels.
        unsafe {
            if let Ok(cfg) = load_auto_config(&cfg_path) {
                let freq_idx = match cfg.frequency {
                    ScheduleFrequency::Daily => 0,
                    ScheduleFrequency::Weekly => 1,
                    ScheduleFrequency::OnLogon => 2,
                };
                SendMessageW(self.ctrl.combo_adv_freq, CB_SETCURSEL, freq_idx, 0);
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
        // SAFETY: Updates tools status label cleanly and launches probe thread.
        unsafe {
            set_window_text(self.ctrl.lbl_adv_tools, tr(self.lang, K::CheckingCliTools));
        }
        spawn_tools_status_worker(self.hwnd as isize, self.tx.clone());
    }

    pub unsafe fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        let c = &self.ctrl;
        let extra = [
            c.edit_root,
            c.btn_history,
            c.btn_browse,
            c.btn_update,
            c.combo_rs_snap,
            c.combo_lang,
            c.tab,
        ];
        // SAFETY: Toggles control interactability consistently across all tabs cleanly.
        unsafe {
            for h in extra
                .into_iter()
                .chain(c.bk_buttons())
                .chain(c.bk_filter_controls())
                .chain(c.rs_buttons())
                .chain(c.adv_controls())
                .chain(c.adv_footer_controls())
                .chain(c.phase3_buttons())
            {
                set_enabled(h, !busy);
            }
            set_enabled(c.btn_cancel, busy && self.active_cancel.is_some());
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

    pub unsafe fn save_log_to_file(&mut self) {
        let (_, stamp) = local_timestamps();
        let default_name = format!("RustRestore_{stamp}.log");
        // SAFETY: Shows native Save dialog and writes UTF-8 log atomically.
        unsafe {
            if let Some(dest) =
                save_text_file_dialog(self.hwnd, tr(self.lang, K::BtnSaveLog), &default_name)
            {
                if let Err(e) = atomic_write(&dest, self.log_text.as_bytes()) {
                    show_msg(
                        self.chrome(),
                        tr(self.lang, K::MainWindowTitle),
                        &format!("{e:#}"),
                        MB_ICONERROR,
                    );
                } else {
                    self.append_log(&format!("[OK] Saved log: {}", dest.display()));
                }
            }
        }
    }

    pub unsafe fn show_help_about(&self) {
        // SAFETY: Displays scrollable themed Help / Keyboard Shortcuts modal.
        unsafe {
            show_text_viewer_dialog(
                self.chrome(),
                tr(self.lang, K::TitleHelpAbout),
                tr(self.lang, K::HelpAboutBody),
            );
        }
    }

    pub unsafe fn show_recent_roots_menu(&mut self) {
        let lang = self.lang;
        // SAFETY: Displays popup MRU dropdown directly beneath `btn_history`.
        unsafe {
            let menu = CreatePopupMenu();
            if self.recent_roots.is_empty() {
                let w = to_wide(tr(lang, K::NoRecentRoots));
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
            } else {
                for (i, path) in self.recent_roots.iter().enumerate() {
                    let w = to_wide(path);
                    AppendMenuW(menu, MF_STRING, 4000 + i, w.as_ptr());
                }
            }
            let mut rc: RECT = std::mem::zeroed();
            GetWindowRect(self.ctrl.btn_history, &mut rc);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                rc.left,
                rc.bottom,
                0,
                self.hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);
            if cmd >= 4000 {
                if let Some(picked) = self.recent_roots.get(cmd - 4000).cloned() {
                    set_window_text(self.ctrl.edit_root, &picked);
                    self.record_recent_root(&picked);
                    self.refresh_snapshots();
                }
            }
        }
    }

    unsafe fn show_modal_opts(
        &self,
        title: &str,
        cols: (&str, &str),
        rows: Vec<ChecklistRow>,
        allow_add: bool,
        enable_source_filters: bool,
    ) -> Option<Vec<ChecklistRow>> {
        // SAFETY: Opens synchronous checklist dialog owned by `self.hwnd`.
        unsafe {
            show_checklist_dialog(ChecklistDialogOpts {
                chrome: self.chrome(),
                title,
                cols,
                rows,
                allow_add_paths: allow_add,
                enable_source_filters,
            })
        }
    }

    unsafe fn show_modal(
        &self,
        title: &str,
        cols: (&str, &str),
        rows: Vec<ChecklistRow>,
        allow_add: bool,
    ) -> Option<Vec<ChecklistRow>> {
        // SAFETY: Delegates to `show_modal_opts` cleanly on GUI thread.
        unsafe { self.show_modal_opts(title, cols, rows, allow_add, false) }
    }

    pub unsafe fn open_appdata_picker(&mut self) {
        let lang = self.lang;
        // SAFETY: Shows AppData checklist or scans AppData on worker thread first.
        unsafe {
            if self.backup.appdata.is_empty() {
                set_window_text(self.ctrl.lbl_status, tr(lang, K::ScanningAppData));
                self.set_busy(true);
                spawn_appdata_scan_worker(self.hwnd as isize, self.tx.clone(), true);
                return;
            }
            let rows: Vec<_> = self
                .backup
                .appdata
                .iter()
                .map(|c| ChecklistRow::with_bytes(c.label(), &c.badge, c.checked, c.bytes))
                .collect();
            let title = tr(lang, K::TitleAppDataPicker);
            if let Some(updated) = self.show_modal(
                title,
                (tr(lang, K::ColAppDataFolder), tr(lang, K::ColDetectedSize)),
                rows,
                false,
            ) {
                for (i, r) in updated.into_iter().enumerate() {
                    if let Some(c) = self.backup.appdata.get_mut(i) {
                        c.checked = r.checked;
                    }
                }
                self.rebuild_backup_tree();
            }
        }
    }

    pub unsafe fn open_custom_paths_picker(&mut self) {
        let lang = self.lang;
        let rows: Vec<_> = self
            .backup
            .custom
            .iter()
            .map(|c| {
                ChecklistRow::with_bytes(c.path.to_string_lossy(), &c.badge, c.checked, c.bytes)
            })
            .collect();
        let title = tr(lang, K::TitleCustomPicker);
        // SAFETY: Shows Custom Paths checklist and syncs selections back into Backup Tree.
        unsafe {
            if let Some(updated) = self.show_modal(
                title,
                (tr(lang, K::ColSourcePath), tr(lang, K::ColSize)),
                rows,
                true,
            ) {
                self.backup.custom = updated
                    .into_iter()
                    .map(|r| CustomChoice {
                        path: PathBuf::from(r.col1),
                        badge: r.col2,
                        checked: r.checked,
                        bytes: r.bytes,
                    })
                    .collect();
                self.rebuild_backup_tree();
            }
        }
    }

    pub unsafe fn open_packages_picker(&mut self) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let all_pkgs = snap.all_packages();
        if all_pkgs.is_empty() {
            return;
        }
        let latest = tr(lang, K::VerLatest);
        let inst_tag = tr(lang, K::PkgInstalledTag);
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
                    self.restore.package_keys.iter().any(|x| x == &k),
                )
            })
            .collect();
        let keys_map: Vec<String> = all_pkgs.iter().map(|p| p.key()).collect();
        let title = tr(lang, K::TitlePackagesPicker);
        // SAFETY: Shows Winget/Scoop/Choco reinstall picker dialog with source filters.
        unsafe {
            if let Some(updated) = self.show_modal_opts(
                title,
                (tr(lang, K::ColPackage), tr(lang, K::ColVersion)),
                rows,
                false,
                true,
            ) {
                self.restore.package_keys = updated
                    .into_iter()
                    .enumerate()
                    .filter(|(_, r)| r.checked)
                    .filter_map(|(i, _)| keys_map.get(i).cloned())
                    .collect();
                self.update_restore_summary();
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

    pub unsafe fn start_backup(&mut self, single_row: Option<RowKind>) {
        let lang = self.lang;
        // SAFETY: Validates backup destination, confirms with user, and spawns backup worker.
        unsafe {
            let raw_root = clean_root_input(&get_window_text(self.ctrl.edit_root));
            if raw_root.as_os_str().is_empty() {
                show_msg(
                    self.chrome(),
                    tr(lang, K::MainWindowTitle),
                    tr(lang, K::MsgChooseValidFolder),
                    MB_ICONWARNING,
                );
                return;
            }
            let backup_root = normalize_backup_target_root(raw_root);
            let root_disp = backup_root.to_string_lossy().to_string();
            set_window_text(self.ctrl.edit_root, &root_disp);
            self.record_recent_root(&root_disp);

            let selection = self.build_backup_selection(single_row);
            let total = selection.total();
            if total == 0 {
                return;
            }

            let password = if self.adv.encrypt_enabled {
                if let Some(pw) = &self.adv.password {
                    Some(pw.clone())
                } else {
                    let Some(pw) = prompt_password_dialog(
                        self.chrome(),
                        tr(lang, K::TitleSetProtectPw),
                        tr(lang, K::PromptSetProtectPw),
                        true,
                    ) else {
                        return;
                    };
                    self.adv.password = Some(pw.clone());
                    self.update_advanced_buttons();
                    Some(pw)
                }
            } else {
                None
            };

            let (stamp, created_iso) = local_timestamps();
            let inc_active = self.adv.incremental && single_row.is_none();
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
                    if !ask_yes_no(self.chrome(), tr(lang, K::TitleLowDiskSpace), &warn) {
                        return;
                    }
                }
            }
            let confirm = fmt_confirm_backup(lang, total, &dir_disp, mode_desc);
            if !ask_yes_no(self.chrome(), tr(lang, K::TitleConfirmBackup), &confirm) {
                return;
            }

            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            let opts = BackupOptions {
                incremental: inc_active,
                mirror: inc_active && self.adv.mirror,
                password,
                builtin_subkeys: self.collect_backup_subkeys(),
                appdata_subkeys: self.collect_appdata_subkeys(),
                custom_subkeys: self.collect_custom_subkeys(),
                lang,
                cancel: Some(cancel),
            };

            let hdr = fmt_log_starting_backup(lang, total, mode_desc, &dir_disp);
            self.begin_worker(total, &hdr);
            spawn_backup_worker(
                self.hwnd as isize,
                self.tx.clone(),
                backup_dir,
                created_iso,
                selection,
                opts,
            );
        }
    }

    pub unsafe fn run_dry_run_preview(&mut self) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        // SAFETY: Spawns non-mutating dry-run size estimation worker on background thread.
        unsafe {
            let raw_root = clean_root_input(&get_window_text(self.ctrl.edit_root));
            if raw_root.as_os_str().is_empty() {
                show_msg(
                    self.chrome(),
                    tr(lang, K::MainWindowTitle),
                    tr(lang, K::MsgChooseValidFolder),
                    MB_ICONWARNING,
                );
                return;
            }
            let backup_root = normalize_backup_target_root(raw_root);
            let selection = self.build_backup_selection(None);
            if selection.total() == 0 {
                return;
            }
            let inc_active = self.adv.incremental;
            let (stamp, _) = local_timestamps();
            let dest_dir = if inc_active {
                backup_root.join("Backup_Latest")
            } else {
                backup_root.join(format!("Backup_{stamp}"))
            };
            let mode_desc = tr(
                lang,
                if inc_active {
                    if self.adv.encrypt_enabled {
                        K::ModeDescEncInc
                    } else {
                        K::ModeDescInc
                    }
                } else if self.adv.encrypt_enabled {
                    K::ModeDescEncSnap
                } else {
                    K::ModeDescSnap
                },
            );
            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            let opts = BackupOptions {
                incremental: inc_active,
                mirror: inc_active && self.adv.mirror,
                password: None,
                builtin_subkeys: self.collect_backup_subkeys(),
                appdata_subkeys: self.collect_appdata_subkeys(),
                custom_subkeys: self.collect_custom_subkeys(),
                lang,
                cancel: Some(cancel),
            };
            self.begin_worker(1, &format!("=== {} ===", tr(lang, K::BtnDryRun)));
            set_window_text(self.ctrl.lbl_status, tr(lang, K::StatusScanningTargets));
            spawn_dry_run_worker(
                self.hwnd as isize,
                self.tx.clone(),
                dest_dir,
                mode_desc.to_string(),
                selection,
                opts,
            );
        }
    }

    pub unsafe fn verify_selected_snapshot(&mut self) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let snap_dir = snap.snapshot_dir.clone();
        let snap_name = snap.display_name.clone();
        let encrypted = snap.encrypted;
        // SAFETY: Prompts password if needed, spawns integrity check thread with CancelToken.
        unsafe {
            let password = if encrypted {
                let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
                let Some(pw) = prompt_password_dialog(
                    self.chrome(),
                    tr(lang, K::TitleVerifySnap),
                    &prompt,
                    false,
                ) else {
                    return;
                };
                Some(pw)
            } else {
                None
            };
            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            self.begin_worker(
                1,
                &format!("=== {} '{}' ===", tr(lang, K::BtnVerifySnap), snap_name),
            );
            set_window_text(self.ctrl.lbl_status, tr(lang, K::BtnVerifySnap));
            spawn_verify_snapshot_worker(
                self.hwnd as isize,
                self.tx.clone(),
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

    pub unsafe fn compare_snapshots(&self) {
        let lang = self.lang;
        let snaps = &self.restore.snapshots;
        // SAFETY: Picks comparison partner (directly if 2 snapshots, via popup menu if >=3) and opens text viewer.
        unsafe {
            if snaps.len() < 2 {
                show_msg(
                    self.chrome(),
                    tr(lang, K::TitleCompareSnap),
                    tr(lang, K::MsgNeedTwoSnapshots),
                    MB_ICONINFORMATION,
                );
                return;
            }
            let active = self.restore.active.min(snaps.len() - 1);
            let other_idx = if snaps.len() == 2 {
                if active == 0 {
                    1
                } else {
                    0
                }
            } else {
                let menu = CreatePopupMenu();
                for (i, s) in snaps.iter().enumerate() {
                    if i == active {
                        continue;
                    }
                    let w = to_wide(&s.combo_label_lang(lang));
                    AppendMenuW(menu, MF_STRING, 5000 + i, w.as_ptr());
                }
                let mut rc: RECT = std::mem::zeroed();
                GetWindowRect(self.ctrl.btn_rs_compare, &mut rc);
                SetForegroundWindow(self.hwnd);
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    rc.left,
                    rc.bottom,
                    0,
                    self.hwnd,
                    std::ptr::null(),
                ) as usize;
                DestroyMenu(menu);
                if cmd < 5000 {
                    return;
                }
                cmd - 5000
            };

            let Some(snap_a) = snaps.get(other_idx) else {
                return;
            };
            let Some(snap_b) = snaps.get(active) else {
                return;
            };
            let report = compare_snapshots_report(snap_a, snap_b, lang);
            show_text_viewer_dialog(self.chrome(), tr(lang, K::TitleCompareSnap), &report);
        }
    }

    pub unsafe fn start_restore(&mut self, single_entry: Option<usize>) {
        let lang = self.lang;
        let (snap_dir, snap_name, snap_user, snap_encrypted, all_pkgs) = {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            (
                snap.snapshot_dir.clone(),
                snap.display_name.clone(),
                snap.manifest.username.clone(),
                snap.encrypted,
                snap.all_packages(),
            )
        };
        let entries: Vec<ManifestEntry> = if let Some(idx) = single_entry {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            let Some(e) = snap.manifest.items.get(idx) else {
                return;
            };
            vec![e.clone()]
        } else {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            collect_restore_entries(&snap.manifest.items, &self.restore.checked)
        };
        if entries.is_empty() {
            return;
        }

        // SAFETY: Prompts decryption password, confirms overwrite risks, checks running processes, and launches worker.
        unsafe {
            let password = if snap_encrypted {
                let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
                let Some(pw) = prompt_password_dialog(
                    self.chrome(),
                    tr(lang, K::TitleUnlockSnap),
                    &prompt,
                    false,
                ) else {
                    return;
                };
                Some(pw)
            } else {
                None
            };

            let mut warn = build_restore_warning_lang(&snap_name, &entries, self.is_admin, lang);
            let running = running_restore_processes(&entries);
            if !running.is_empty() {
                warn.push_str("\n\n");
                warn.push_str(&fmt_running_apps_warn(lang, &running.join(", ")));
                let dlg = show_fluent_dialog(FluentDialogOpts {
                    chrome: self.chrome(),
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
                        self.append_log(&format!(
                            "[Pre-Restore] Closed {closed} running app process(es): {}",
                            running.join(", ")
                        ));
                    }
                }
            } else if !ask_yes_no(self.chrome(), tr(lang, K::TitleConfirmRestore), &warn) {
                if let Some(mut pw) = password {
                    zeroize_string(&mut pw);
                }
                return;
            }

            if snap_encrypted {
                let est = self
                    .restore
                    .snapshots
                    .get(self.restore.active)
                    .map(|s| s.size_bytes)
                    .unwrap_or(0);
                let need = est.saturating_add(128 * 1024 * 1024);
                let tmp = std::env::temp_dir();
                if let Some(free) = disk_free_bytes(&tmp) {
                    if free < need {
                        let msg = fmt_low_disk_space_confirm(
                            lang,
                            &format_bytes(free),
                            &format_bytes(need),
                            &tmp.display().to_string(),
                        );
                        if !ask_yes_no(self.chrome(), tr(lang, K::TitleLowDiskSpace), &msg) {
                            if let Some(mut pw) = password {
                                zeroize_string(&mut pw);
                            }
                            return;
                        }
                    }
                }
            }

            let selected_keys: HashSet<&str> = self
                .restore
                .package_keys
                .iter()
                .map(|s| s.as_str())
                .collect();
            let selected_packages = if entries.iter().any(|e| e.id == "apps_list") {
                all_pkgs
                    .into_iter()
                    .filter(|p| selected_keys.contains(p.key().as_str()))
                    .collect()
            } else {
                Vec::new()
            };

            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            let opts = RestoreOptions {
                password,
                selected_packages,
                item_subkeys: self.collect_restore_subkeys(),
                lang,
                cancel: Some(cancel),
            };
            let hdr =
                fmt_log_starting_restore(lang, entries.len(), &snap_dir.display().to_string());
            self.begin_worker(entries.len(), &hdr);
            spawn_restore_worker(
                self.hwnd as isize,
                self.tx.clone(),
                snap_dir,
                snap_user,
                entries,
                opts,
            );
        }
    }

    pub unsafe fn open_backup_item_source(&self, kind: RowKind) {
        let path: Option<PathBuf> = match kind {
            RowKind::BuiltIn(idx) => {
                let Some(p) = self.backup.probed.get(idx) else {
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
                    ItemStrategy::HostsFile => {
                        Some(PathBuf::from(r"C:\Windows\System32\drivers\etc"))
                    }
                    _ => None,
                }
            }
            RowKind::AppData(ap_idx) => self.backup.appdata.get(ap_idx).map(|ap| {
                if ap.scope_roaming {
                    appdata_roaming().join(&ap.folder)
                } else {
                    appdata_local().join(&ap.folder)
                }
            }),
            RowKind::Custom(cu_idx) => self.backup.custom.get(cu_idx).map(|cu| cu.path.clone()),
        };
        // SAFETY: Launches Explorer if folder exists or informs user gracefully.
        unsafe {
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
                    self.chrome(),
                    tr(self.lang, K::TitleOpenSource),
                    tr(self.lang, K::MsgNoLocalFolder),
                    MB_ICONINFORMATION,
                ),
            }
        }
    }

    pub unsafe fn open_restore_item_target(&self, entry_idx: usize) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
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
            EntryKind::AppDataLocal => entry.target_name.as_ref().map(|n| appdata_local().join(n)),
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
                        ItemStrategy::GeckoBrowser { root_dir, .. } => Some(root_dir.clone()),
                        ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
                        ItemStrategy::HostsFile => {
                            Some(PathBuf::from(r"C:\Windows\System32\drivers\etc"))
                        }
                        _ => Some(user_profile()),
                    }
                } else {
                    None
                }
            }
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
        // SAFETY: Shows friendly notice when target directory does not exist.
        unsafe {
            show_msg(
                self.chrome(),
                tr(self.lang, K::TitleOpenTarget),
                tr(self.lang, K::MsgTargetNotExist),
                MB_ICONINFORMATION,
            );
        }
    }

    pub unsafe fn show_backup_context_menu(&mut self, lv_row: usize, pt: POINT) {
        let Some(row) = self.backup.rows.get(lv_row).cloned() else {
            return;
        };
        let lang = self.lang;
        let (expandable, is_exp, nested_src) = match row.kind {
            RowKind::BuiltIn(item_idx) => {
                let Some(p) = self.backup.probed.get(item_idx) else {
                    return;
                };
                if row.path.is_empty() {
                    let exp = self.backup.expandable[item_idx];
                    (exp, exp && self.backup.expanded.contains(&p.item.id), None)
                } else if let Some(node) = self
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
                let Some(ap) = self.backup.appdata.get(ap_idx) else {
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
                        dir.is_dir() && self.backup.appdata_expanded.contains(&k),
                        Some(dir),
                    )
                } else if let Some(node) = self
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
                let Some(cu) = self.backup.custom.get(cu_idx) else {
                    return;
                };
                let k = custom_tree_key(&cu.path);
                if row.path.is_empty() {
                    (
                        cu.path.is_dir(),
                        cu.path.is_dir() && self.backup.custom_expanded.contains(&k),
                        Some(cu.path.clone()),
                    )
                } else if let Some(node) = self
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

        // SAFETY: Displays popup menu at `pt` and dispatches chosen action on GUI thread.
        unsafe {
            let is_chk = lv_is_checked(self.ctrl.lv_backup, lv_row);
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

            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                CTX_BK_TOGGLE => {
                    lv_set_checked(self.ctrl.lv_backup, lv_row, !is_chk);
                    self.on_backup_row_checked(lv_row, !is_chk);
                }
                CTX_BK_EXPAND => {
                    self.toggle_backup_expand(lv_row);
                }
                CTX_BK_RUN_ONE => self.start_backup(Some(row.kind)),
                CTX_BK_OPEN_SRC => {
                    if let Some(dir) = nested_src.filter(|d| d.exists()) {
                        let target = if dir.is_file() {
                            dir.parent().unwrap_or(&dir).to_path_buf()
                        } else {
                            dir
                        };
                        open_in_explorer(&target);
                    } else {
                        self.open_backup_item_source(row.kind);
                    }
                }
                _ => {}
            }
        }
    }

    pub unsafe fn show_restore_context_menu(&mut self, lv_row: usize, pt: POINT) {
        let Some(row) = self.restore.rows.get(lv_row).cloned() else {
            return;
        };
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return;
        };
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let is_custom = entry.kind == EntryKind::CustomPath;
        let is_plain = !snap.encrypted;
        let (expandable, is_exp, nested_bak) = if row.path.is_empty() {
            let exp = self.restore.expandable[entry_idx];
            (exp, exp && self.restore.expanded.contains(&entry.id), None)
        } else if let Some(node) = self
            .restore
            .tree
            .get(&entry.id)
            .and_then(|r| node_at(r, &row.path))
        {
            (node.expandable, node.expanded, node.fs_path.clone())
        } else {
            (false, false, None)
        };
        let restorable = entry.restorable;

        // SAFETY: Shows Restore item context menu cleanly at cursor coordinates.
        unsafe {
            let is_chk = lv_is_checked(self.ctrl.lv_restore, lv_row);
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

            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                CTX_RS_TOGGLE => {
                    lv_set_checked(self.ctrl.lv_restore, lv_row, !is_chk);
                    self.on_restore_row_checked(lv_row, !is_chk);
                }
                CTX_RS_EXPAND => {
                    self.toggle_restore_expand(lv_row);
                }
                CTX_RS_RUN_ONE => self.start_restore(Some(entry_idx)),
                CTX_RS_OPEN_BAK => {
                    if let Some(dir) = nested_bak.filter(|d| d.exists()) {
                        let target = if dir.is_file() {
                            dir.parent().unwrap_or(&dir).to_path_buf()
                        } else {
                            dir
                        };
                        open_in_explorer(&target);
                    } else if let Some(s) = self.restore.snapshots.get(self.restore.active) {
                        if let Some(e) = s.manifest.items.get(entry_idx) {
                            let p = s.snapshot_dir.join(&e.subdir);
                            if p.exists() {
                                open_in_explorer(&p);
                            }
                        }
                    }
                }
                CTX_RS_OPEN_DST => self.open_restore_item_target(entry_idx),
                CTX_RS_EDIT_PATH => {
                    let (curr, label) = {
                        let Some(s) = self.restore.snapshots.get(self.restore.active) else {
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
                        self.chrome(),
                        tr(lang, K::TitleEditTargetPath),
                        &fmt_edit_target_prompt(lang, &label),
                        &curr,
                    ) {
                        if let Some(s) = self.restore.snapshots.get_mut(self.restore.active) {
                            match update_custom_entry_target_lang(s, entry_idx, &new_p, lang) {
                                Ok(()) => {
                                    self.append_log(&fmt_log_updated_target(lang, &new_p));
                                    self.load_active_snapshot_rows();
                                }
                                Err(e) => show_msg(
                                    self.chrome(),
                                    tr(lang, K::TitleUpdateFailed),
                                    &format!("{:#}", e),
                                    MB_ICONERROR,
                                ),
                            }
                        }
                    }
                }
                CTX_RS_DELETE_ITEM => {
                    let item_name = {
                        let Some(s) = self.restore.snapshots.get(self.restore.active) else {
                            return;
                        };
                        let Some(e) = s.manifest.items.get(entry_idx) else {
                            return;
                        };
                        s.format_restore_row_lang(e, lang).0
                    };
                    let msg = fmt_confirm_delete_item(lang, &item_name);
                    if ask_yes_no(self.chrome(), tr(lang, K::TitleDeleteFromSnap), &msg) {
                        if let Some(s) = self.restore.snapshots.get_mut(self.restore.active) {
                            match delete_entry_from_snapshot_lang(s, entry_idx, lang) {
                                Ok(()) => {
                                    self.append_log(&fmt_log_deleted_item(lang, &item_name));
                                    self.refresh_snapshots();
                                }
                                Err(e) => show_msg(
                                    self.chrome(),
                                    tr(lang, K::TitleDeleteFailed),
                                    &format!("{:#}", e),
                                    MB_ICONERROR,
                                ),
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub unsafe fn encrypt_or_unlock_selected_snapshot(&mut self, encrypt: bool) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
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
            fmt_encrypt_snap_prompt(lang, &snap.display_name)
        } else {
            fmt_decrypt_snap_prompt(lang, &snap.display_name)
        };
        // SAFETY: Prompts password and spawns snapshot crypto worker cleanly.
        unsafe {
            let Some(pw) = prompt_password_dialog(self.chrome(), title, &prompt, encrypt) else {
                return;
            };
            let dir = snap.snapshot_dir.clone();
            self.begin_worker(1, &format!("=== {title} {} ===", dir.display()));
            spawn_snapshot_crypto_worker(
                self.hwnd as isize,
                self.tx.clone(),
                dir,
                pw,
                encrypt,
                lang,
            );
        }
    }

    pub unsafe fn delete_selected_snapshot(&mut self) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let dir = snap.snapshot_dir.clone();
        let dir_str = dir.display().to_string();
        let warn = fmt_confirm_delete_snap(lang, &dir_str);
        // SAFETY: Prompts destructive delete confirmation before deleting snapshot directory.
        unsafe {
            if !ask_yes_no(self.chrome(), tr(lang, K::TitleDeleteSnap), &warn) {
                return;
            }
            match delete_snapshot_dir_lang(&dir, lang) {
                Ok(()) => {
                    self.append_log(&fmt_log_deleted_snap(lang, &dir_str));
                    self.refresh_snapshots();
                }
                Err(e) => show_msg(
                    self.chrome(),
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
            } else {
                None
            };

            AutoBackupConfig {
                backup_root,
                incremental: amode == 0,
                keep_last_n,
                frequency,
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

    unsafe fn ensure_schedule_encryption_password(&mut self) -> bool {
        if !self.adv.encrypt_enabled || self.adv.password.is_some() {
            return true;
        }
        let lang = self.lang;
        // SAFETY: `self.chrome()` owns the parent HWND on the UI thread.
        let Some(pw) = (unsafe {
            prompt_password_dialog(
                self.chrome(),
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
            )
        }) else {
            return false;
        };
        self.adv.password = Some(pw);
        // SAFETY: Updates button labels on the UI thread after setting encryption password.
        unsafe { self.update_advanced_buttons() };
        true
    }

    pub unsafe fn save_and_enable_schedule(&mut self) {
        let lang = self.lang;
        // SAFETY: Prompts for encryption password when encryption is enabled without an active password.
        if !unsafe { self.ensure_schedule_encryption_password() } {
            return;
        }
        let mut cfg = self.build_auto_config_from_ui();
        // SAFETY: Validates schedule time, persists config atomically, and registers Windows Scheduled Task.
        unsafe {
            let valid_time = match validate_hhmm_lang(&cfg.time_hhmm, lang) {
                Ok(t) => t,
                Err(e) => {
                    show_msg(
                        self.chrome(),
                        tr(lang, K::TitleInvalidTime),
                        &format!("{e}"),
                        MB_ICONWARNING,
                    );
                    return;
                }
            };
            cfg.time_hhmm = valid_time.clone();
            set_window_text(self.ctrl.edit_adv_time, &valid_time);

            let cfg_path = default_config_path();
            if let Err(e) = save_auto_config(&cfg_path, &cfg) {
                show_msg(
                    self.chrome(),
                    tr(lang, K::TitleSaveCfgFailed),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                );
                return;
            }
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            match register_scheduled_task_lang(&exe, &cfg_path, cfg.frequency, &valid_time, lang) {
                Ok(msg) => {
                    let cfg_str = cfg_path.display().to_string();
                    let target_str = cfg.backup_root.display().to_string();
                    self.append_log(&fmt_sched_ok_log(lang, &msg, &cfg_str));
                    self.refresh_schedule_status();
                    let popup = fmt_auto_scheduled_msg(lang, &msg, &target_str, &cfg_str);
                    show_msg(
                        self.chrome(),
                        tr(lang, K::TitleAutoScheduled),
                        &popup,
                        MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    self.append_log(&format!("[Schedule] {e:#}"));
                    show_msg(
                        self.chrome(),
                        tr(lang, K::TitleSchedError),
                        &format!("{:#}", e),
                        MB_ICONERROR,
                    );
                }
            }
        }
    }

    pub unsafe fn run_auto_backup_now(&mut self) {
        let lang = self.lang;
        // SAFETY: Prompts for encryption password when encryption is enabled without an active password.
        if !unsafe { self.ensure_schedule_encryption_password() } {
            return;
        }
        let mut cfg = self.build_auto_config_from_ui();
        if let Ok(t) = validate_hhmm_lang(&cfg.time_hhmm, lang) {
            cfg.time_hhmm = t;
        }
        let cfg_path = default_config_path();
        let _ = save_auto_config(&cfg_path, &cfg);
        // SAFETY: Runs silent/headless auto-backup in background thread cleanly.
        unsafe {
            self.begin_worker(1, tr(lang, K::LogAutoStarting));
            let hwnd_raw = self.hwnd as isize;
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = execute_auto_backup_with_config_lang(&cfg, lang);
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

    pub unsafe fn sync_auto_backup_from_tab(&mut self) {
        let cfg = self.build_auto_config_from_ui();
        let cfg_path = default_config_path();
        // SAFETY: Persists live Backup tab targets to scheduled auto-backup config JSON and updates UI.
        unsafe {
            match save_auto_config(&cfg_path, &cfg) {
                Ok(()) => {
                    self.append_log(&format!(
                        "[Schedule] Synced targets ({} built-in, {} AppData, {} custom) -> {}",
                        cfg.builtin_ids.len(),
                        cfg.appdata.len(),
                        cfg.custom_paths.len(),
                        cfg_path.display()
                    ));
                    self.refresh_schedule_status();
                    self.update_backup_summary();
                }
                Err(e) => show_msg(
                    self.chrome(),
                    tr(self.lang, K::TitleSaveCfgFailed),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                ),
            }
        }
    }

    pub unsafe fn disable_schedule(&mut self) {
        let lang = self.lang;
        // SAFETY: Unregisters scheduled task and updates status banner cleanly.
        unsafe {
            match unregister_scheduled_task() {
                Ok(()) => {
                    self.append_log(tr(lang, K::LogAutoRemoved));
                    self.refresh_schedule_status();
                }
                Err(e) => show_msg(
                    self.chrome(),
                    tr(lang, K::TitleSchedError),
                    &format!("{:#}", e),
                    MB_ICONERROR,
                ),
            }
        }
    }

    pub unsafe fn check_for_updates(&mut self) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        // SAFETY: Begins background GitHub Releases API check cleanly.
        unsafe {
            self.begin_worker(100, tr(lang, K::LogCheckingUpdate));
            set_window_text(self.ctrl.lbl_status, tr(lang, K::StatusCheckingUpdate));
            SendMessageW(self.ctrl.progress, PBM_SETPOS, 20, 0);
            spawn_check_update_worker(self.hwnd as isize, self.tx.clone());
        }
    }

    pub unsafe fn handle_update_check_result(&mut self, res: Result<CheckOutcome, String>) {
        let lang = self.lang;
        // SAFETY: Processes GitHub update response on GUI thread cleanly.
        unsafe {
            self.set_busy(false);
            SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
            set_window_text(self.ctrl.lbl_status, tr(lang, K::Ready));

            match res {
                Err(err) => {
                    let msg = fmt_update_check_failed(lang, &err);
                    self.append_log(&format!("[Update] {err}"));
                    show_msg(
                        self.chrome(),
                        tr(lang, K::TitleAppUpdate),
                        &msg,
                        MB_ICONWARNING,
                    );
                }
                Ok(CheckOutcome::NoReleasesYet) => {
                    let msg = fmt_update_no_releases(lang, CURRENT_VERSION);
                    self.append_log(&format!(
                        "[Update] {} (v{CURRENT_VERSION})",
                        tr(lang, K::MsgNoReleasesYet)
                    ));
                    show_msg(
                        self.chrome(),
                        tr(lang, K::TitleAppUpdate),
                        &msg,
                        MB_ICONINFORMATION,
                    );
                }
                Ok(CheckOutcome::Ready(info)) if !info.has_update => {
                    let msg =
                        fmt_update_up_to_date(lang, &info.current_version, &info.latest_version);
                    self.append_log(&format!(
                        "[OK] Rust Restore v{} is up to date (GitHub: v{}).",
                        info.current_version, info.latest_version
                    ));
                    show_msg(
                        self.chrome(),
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
                    if !ask_yes_no(self.chrome(), tr(lang, K::TitleAppUpdate), &prompt) {
                        self.append_log(tr(lang, K::MsgUpdateCanceled));
                        return;
                    }
                    if let Ok(exe) = std::env::current_exe() {
                        if let Some(dir) = exe.parent() {
                            if let Err(err) = verify_dir_writable(dir) {
                                let err_str = format!("{err:#}");
                                let msg = fmt_update_failed_msg(lang, &err_str);
                                self.append_log(&format!("[Update] {err_str}"));
                                show_msg(
                                    self.chrome(),
                                    tr(lang, K::TitleAppUpdate),
                                    &msg,
                                    MB_ICONERROR,
                                );
                                return;
                            }
                        }
                    }
                    let start_log = format!(
                        "[Update] v{} -> v{}",
                        info.current_version, info.latest_version
                    );
                    let cancel = CancelToken::new();
                    self.active_cancel = Some(cancel.clone());
                    self.begin_worker(100, &start_log);
                    set_window_text(self.ctrl.lbl_status, tr(lang, K::StatusDownloadingUpdate));
                    spawn_apply_update_worker(
                        self.hwnd as isize,
                        self.tx.clone(),
                        info.release,
                        lang,
                        cancel,
                    );
                }
            }
        }
    }

    pub unsafe fn drain_worker_events(&mut self) {
        // SAFETY: Runs exclusively on GUI thread responding to `WM_APP_WORKER`.
        unsafe {
            while let Ok(ev) = self.rx.try_recv() {
                match ev {
                    WorkerEvent::Log(line) => self.append_log(&line),
                    WorkerEvent::Progress(step, total, status) => {
                        SendMessageW(
                            self.ctrl.progress,
                            PBM_SETRANGE32,
                            0,
                            total.max(1) as LPARAM,
                        );
                        SendMessageW(self.ctrl.progress, PBM_SETPOS, step as WPARAM, 0);
                        set_window_text(self.ctrl.lbl_status, &status);
                    }
                    WorkerEvent::Finished {
                        was_backup,
                        title,
                        message,
                    } => {
                        self.set_busy(false);
                        set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                        self.trigger_snapshots_refresh();
                        if was_backup {
                            self.trigger_backup_scan();
                        }
                        let lower = message.to_ascii_lowercase();
                        let tone = if lower.contains("err:") || lower.contains("failed") {
                            FluentDialogTone::Warning
                        } else {
                            FluentDialogTone::Success
                        };
                        let _ = show_fluent_dialog(FluentDialogOpts {
                            chrome: self.chrome(),
                            title: &title,
                            body: &message,
                            tone,
                            checkbox: None,
                            buttons: vec![FluentDialogBtn {
                                id: IDOK,
                                label: tr(self.lang, K::DlgOk),
                                style: crate::theme::ButtonStyle::Primary,
                                is_default: true,
                            }],
                        });
                    }
                    WorkerEvent::DryRunReady(res) => {
                        self.set_busy(false);
                        SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
                        set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                        match res {
                            Ok(report) => {
                                show_text_viewer_dialog(
                                    self.chrome(),
                                    tr(self.lang, K::TitleDryRun),
                                    &report,
                                );
                            }
                            Err(err) => {
                                show_msg(
                                    self.chrome(),
                                    tr(self.lang, K::TitleDryRun),
                                    &err,
                                    MB_ICONWARNING,
                                );
                            }
                        }
                    }
                    WorkerEvent::VerifyReady(res) => {
                        self.set_busy(false);
                        SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
                        set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                        match res {
                            Ok(msg) => {
                                self.append_log(&format!("[OK] {msg}"));
                                show_msg(
                                    self.chrome(),
                                    tr(self.lang, K::TitleVerifySnap),
                                    &msg,
                                    MB_ICONINFORMATION,
                                );
                            }
                            Err(err) => {
                                self.append_log(&format!("[Verify ERROR] {err}"));
                                show_msg(
                                    self.chrome(),
                                    tr(self.lang, K::TitleVerifySnap),
                                    &err,
                                    MB_ICONERROR,
                                );
                            }
                        }
                    }
                    WorkerEvent::UpdateCheckFinished(res) => {
                        self.handle_update_check_result(res);
                    }
                    WorkerEvent::UpdateReadyToRestart { version } => {
                        self.append_log(&fmt_update_restarting_log(self.lang, &version));
                        self.persist_ui_prefs();
                        self.wipe_secrets();
                        self.set_busy(false);
                        DestroyWindow(self.hwnd);
                    }
                    WorkerEvent::UpdateFailed(err) => {
                        self.set_busy(false);
                        SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
                        set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                        self.append_log(&format!("[Update] {err}"));
                        let msg = fmt_update_failed_msg(self.lang, &err);
                        show_msg(
                            self.chrome(),
                            tr(self.lang, K::TitleAppUpdate),
                            &msg,
                            MB_ICONERROR,
                        );
                    }
                    WorkerEvent::BackupScanReady { probed, expandable } => {
                        self.apply_backup_scan_ready(probed, expandable);
                    }
                    WorkerEvent::SnapshotsReady {
                        root,
                        snaps,
                        free_bytes,
                    } => {
                        self.apply_snapshots_ready(root, snaps, free_bytes);
                    }
                    WorkerEvent::AppDataReady {
                        choices,
                        open_picker,
                    } => {
                        self.set_busy(false);
                        set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                        let prev_checked: HashSet<String> = self
                            .backup
                            .appdata
                            .iter()
                            .filter(|c| c.checked)
                            .map(AppDataChoice::label)
                            .collect();
                        let pending_ap = std::mem::take(&mut self.backup.pending_appdata);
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
                        self.backup.appdata = merged;
                        if open_picker && !self.backup.appdata.is_empty() {
                            self.open_appdata_picker();
                        } else if self.backup.appdata.iter().any(|c| c.checked) {
                            self.rebuild_backup_tree();
                        }
                    }
                    WorkerEvent::ScheduleStatusReady(stat) => {
                        set_window_text(self.ctrl.lbl_adv_sched_stat, &stat);
                    }
                    WorkerEvent::ToolsStatusReady(wg, sc_ok, ch) => {
                        self.adv.tools_status = Some((wg, sc_ok, ch));
                        self.set_tools_status_label(wg, sc_ok, ch);
                    }
                }
            }
            let _ = InvalidateRect(self.ctrl.page_adv, std::ptr::null(), 0);
        }
    }
}
