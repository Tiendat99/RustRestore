//! UI actions for Backup, Restore, Auto-Backup, Settings, Pickers, Updater, and WorkerEvent handling.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::gpui::{App, ClipboardItem, Context, PathPromptOptions, SharedString, Window};

use crate::cng::dpapi_protect_str;
use crate::crypto::ENCRYPTED_ARCHIVE_FILE;
use crate::discovery::{
    clean_root_input, compare_snapshots_report, delete_entry_from_snapshot_lang,
    is_cloud_synced_path, is_same_drive_as_os, update_custom_entry_target_lang,
};
use crate::fs_ops::{format_bytes, probe_path, CACHE_DIR_EXCLUDES};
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
    normalize_backup_target_root, required_restore_temp_bytes, running_restore_processes,
    spawn_appdata_scan_worker, spawn_backup_worker, spawn_delete_snapshot_worker,
    spawn_dry_run_worker, spawn_restore_worker, spawn_schedule_disable_worker,
    spawn_schedule_save_worker, spawn_schedule_status_worker, spawn_snapshot_crypto_worker,
    spawn_tools_status_worker, spawn_verify_snapshot_worker, AppDataChoice, BackupOptions,
    BackupSelection, CustomChoice, RestoreOptions, VerifySnapshotRequest, WorkerEvent,
    WorkerOutcome,
};
use crate::schedule::{
    default_config_path, execute_auto_backup_with_callbacks, load_auto_config, save_auto_config,
    validate_hhmm_lang, warn_if_volatile_portable_path, AutoBackupConfig, SavedAppData,
    ScheduleFrequency, AUTO_LOG_FILENAME,
};
use crate::targets::{
    build_builtin_items, collect_tree_selection, find_steam_dir, EntryKind, ItemStrategy,
    ManifestEntry,
};
use crate::theme::apply_gpui_theme;
use crate::updater::{
    spawn_apply_update_worker, spawn_check_update_worker, verify_dir_writable, CheckOutcome,
    CURRENT_VERSION,
};
use crate::win::{
    appdata_local, appdata_roaming, atomic_write, disk_free_bytes, hosts_dir_path,
    local_timestamps, open_in_explorer, read_text_no_bom, remap_user_path, terminate_processes,
    to_wide, user_profile, CancelToken,
};

use super::modals::{
    open_alert_dialog, open_appdata_picker_dialog, open_confirm_dialog,
    open_custom_paths_picker_dialog, open_packages_picker_dialog, open_password_dialog,
    open_restore_confirm_dialog, open_text_prompt_dialog, open_text_viewer_dialog, DialogTone,
};
use super::state::{BackupFilter, RowKind, RustRestoreApp};
use super::tree::{appdata_tree_key, custom_tree_key, node_at};

const WEEKLY_CODES: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

fn weekly_code_to_idx(code: &str) -> u8 {
    WEEKLY_CODES
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code.trim()))
        .unwrap_or(0) as u8
}

fn launch_self_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb = to_wide("runas");
    let file = to_wide(&exe.to_string_lossy());
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            ) as isize
        };
        rc > 32
    }
    #[cfg(not(windows))]
    {
        let _ = (verb, file);
        false
    }
}

impl RustRestoreApp {
    pub fn push_toast_info(
        &self,
        title: impl Into<SharedString>,
        msg: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title: SharedString = title.into();
        let msg: SharedString = msg.into();
        window.push_notification(Notification::info(msg).title(title), cx);
    }

    pub fn push_toast_success(
        &self,
        title: impl Into<SharedString>,
        msg: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title: SharedString = title.into();
        let msg: SharedString = msg.into();
        window.push_notification(Notification::success(msg).title(title), cx);
    }

    pub fn begin_worker(
        &mut self,
        status: impl Into<String>,
        header_log: &str,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.progress_pct = 0.0;
        self.progress_indeterminate = true;
        self.status_text = status.into();
        if !header_log.is_empty() {
            self.append_log(header_log);
        }
        cx.notify();
    }

    pub fn finish_worker(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.busy = false;
        self.active_cancel = None;
        self.progress_indeterminate = false;
        self.progress_pct = if ok { 100.0 } else { 0.0 };
        self.status_text = tr(self.lang, K::Ready).to_string();
        cx.notify();
    }

    pub fn cancel_active_operation(&mut self, cx: &mut Context<Self>) {
        if let Some(ref tok) = self.active_cancel {
            tok.cancel();
            self.status_text = tr(self.lang, K::StatusCancelling).to_string();
            self.append_log(format!("[WARN] {}", tr(self.lang, K::StatusCancelling)));
            cx.notify();
        }
    }

    pub fn prompt_relaunch_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleRunAsAdmin),
            tr(lang, K::MsgRunAsAdminConfirm),
            DialogTone::Info,
            tr(lang, K::BtnYes),
            tr(lang, K::BtnNo),
            false,
            move |win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.persist_ui_prefs(Some(win), cx);
                    this.wipe_secrets();
                });
                if launch_self_as_admin() {
                    win.remove_window();
                }
            },
            window,
            cx,
        );
    }

    pub fn browse_backup_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let recv = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr(lang, K::SelectBackupRootTitle).into()),
        });
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = recv.await {
                    if let Some(chosen) = paths.into_iter().next() {
                        let _ = cx.update(|win, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                let norm = normalize_backup_target_root(chosen);
                                let disp = norm.to_string_lossy().to_string();
                                this.edit_root
                                    .update(cx, |inp, cx| inp.set_value(disp.clone(), win, cx));
                                this.record_recent_root(&disp);
                                this.trigger_snapshots_refresh(cx);
                                cx.notify();
                            });
                        });
                    }
                }
            })
            .detach();
    }

    pub fn open_backup_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = clean_root_input(&self.root_input_text(cx));
        if root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(self.lang, K::MainWindowTitle),
                tr(self.lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                self.lang,
                window,
                cx,
            );
            return;
        }
        let target = normalize_backup_target_root(root);
        let open_dir = if target.exists() {
            target
        } else if target.parent().is_some_and(|p| p.exists()) {
            target.parent().unwrap().to_path_buf()
        } else {
            open_alert_dialog(
                tr(self.lang, K::MainWindowTitle),
                tr(self.lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                self.lang,
                window,
                cx,
            );
            return;
        };
        open_in_explorer(&open_dir);
    }

    pub fn set_root_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let norm = normalize_backup_target_root(path);
        let disp = norm.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(disp.clone(), window, cx));
        self.record_recent_root(&disp);
        self.trigger_snapshots_refresh(cx);
        cx.notify();
    }

    pub fn switch_language(&mut self, lang: Lang, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        window.set_window_title(tr(lang, K::MainWindowTitle));
        self.sync_select_items(window, cx);
        self.status_text = if self.busy {
            self.status_text.clone()
        } else {
            tr(lang, K::Ready).to_string()
        };
        self.trigger_backup_scan();
        self.load_active_snapshot_rows(cx);
        self.refresh_backup_summary();
        self.refresh_schedule_status();
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_dark = !self.theme_dark;
        apply_gpui_theme(self.theme_dark, Some(window), cx);
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    pub fn toggle_log_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log_drawer_open = !self.log_drawer_open;
        if self.log_drawer_open {
            self.has_unread_log_alert = false;
            self.log_scroll.scroll_to_bottom();
        }
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    pub fn copy_log_to_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let txt = self.log_text_joined();
        if txt.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(txt));
        self.push_toast_info(
            tr(self.lang, K::MainWindowTitle),
            tr(self.lang, K::MsgLogCopied),
            window,
            cx,
        );
    }

    pub fn save_log_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let txt = self.log_text_joined();
        if txt.is_empty() {
            return;
        }
        let dir = clean_root_input(&self.root_input_text(cx));
        let start_dir = if dir.exists() { dir } else { user_profile() };
        let recv = cx.prompt_for_new_path(&start_dir, Some("RustRestore.log"));
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(path))) = recv.await {
                    let res = atomic_write(&path, txt.as_bytes());
                    let _ = cx.update(|win, cx| match res {
                        Ok(()) => {
                            let _ = entity.update(cx, |this, cx| {
                                this.append_log(format!("[Log saved] {}", path.display()));
                                this.push_toast_success(
                                    tr(lang, K::BtnSaveLog),
                                    path.display().to_string(),
                                    win,
                                    cx,
                                );
                            });
                        }
                        Err(e) => {
                            open_alert_dialog(
                                tr(lang, K::BtnSaveLog),
                                format!("{e:#}"),
                                DialogTone::Danger,
                                lang,
                                win,
                                cx,
                            );
                        }
                    });
                }
            })
            .detach();
    }

    pub fn show_help_about(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let body = format!(
            "Rust Restore v{CURRENT_VERSION}\n\n{}",
            tr(lang, K::HelpAboutBody)
        );
        open_alert_dialog(
            tr(lang, K::TitleHelpAbout),
            body,
            DialogTone::Info,
            lang,
            window,
            cx,
        );
    }

    pub fn show_readiness_checklist(&self, window: &mut Window, cx: &mut Context<Self>) {
        let root_raw = self.root_input_text(cx);
        let root_path = clean_root_input(&root_raw);
        let backup_root = root_path.to_string_lossy().to_string();
        let has_root = !root_path.as_os_str().is_empty();
        let same_drive_as_os = has_root && is_same_drive_as_os(&root_path);
        let cloud_synced = has_root && is_cloud_synced_path(&root_path);

        let mut wifi_selected = false;
        let mut chromium_selected = false;
        let mut ssh_selected = false;
        let mut package_list_selected = false;
        for (p, chk) in self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
        {
            if !chk {
                continue;
            }
            match p.item.strategy {
                ItemStrategy::WiFiProfiles => wifi_selected = true,
                ItemStrategy::ChromiumBrowser { .. } => chromium_selected = true,
                ItemStrategy::AppsList => package_list_selected = true,
                _ => {}
            }
            if p.item.id == "ssh" {
                ssh_selected = true;
            }
        }

        let latest = self.restore.snapshots.first();
        let input = crate::readiness::ReadinessInput {
            backup_root,
            same_drive_as_os,
            cloud_synced,
            encrypted_enabled: self.adv.encrypt_enabled,
            has_snapshot: latest.is_some(),
            latest_snapshot_name: latest.map(|s| s.display_name.clone()),
            latest_snapshot_encrypted: latest.is_some_and(|s| s.encrypted),
            latest_snapshot_incomplete: latest.is_some_and(|s| s.incomplete),
            wifi_selected,
            chromium_selected,
            ssh_selected,
            package_list_selected,
            winget_count: latest.map_or(0, |s| s.winget_packages.len()),
            scoop_count: latest.map_or(0, |s| s.scoop_packages.len()),
            choco_count: latest.map_or(0, |s| s.choco_packages.len()),
            is_admin: self.is_admin,
        };
        let report = crate::readiness::format_readiness_report(&input);
        open_text_viewer_dialog(
            "Pre-Format Readiness Checklist",
            &report,
            self.lang,
            window,
            cx,
        );
    }

    pub fn show_cli_tools_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let (wg, sc, ch) = self.adv.tools_status.unwrap_or((false, false, false));
        let flag = |ok: bool| {
            tr(
                lang,
                if ok {
                    K::ToolAvailable
                } else {
                    K::ToolNotFound
                },
            )
        };
        let body = fmt_cli_tools_status(lang, flag(wg), flag(sc), flag(ch));
        open_alert_dialog(
            tr(lang, K::MenuPackageTools),
            body,
            DialogTone::Info,
            lang,
            window,
            cx,
        );
    }

    pub fn open_auto_backup_log(&self, window: &mut Window, cx: &mut Context<Self>) {
        let mut candidates = Vec::new();
        if let Ok(cfg) = load_auto_config(&default_config_path()) {
            if !cfg.backup_root.as_os_str().is_empty() {
                candidates
                    .push(normalize_backup_target_root(cfg.backup_root).join(AUTO_LOG_FILENAME));
            }
        }
        let ui_root = clean_root_input(&self.root_input_text(cx));
        if !ui_root.as_os_str().is_empty() {
            candidates.push(normalize_backup_target_root(ui_root).join(AUTO_LOG_FILENAME));
        }
        candidates.push(appdata_local().join("RustRestore").join(AUTO_LOG_FILENAME));

        let Some(log_path) = candidates.into_iter().find(|p| p.is_file()) else {
            open_alert_dialog(
                tr(self.lang, K::TitleAutoLog),
                tr(self.lang, K::MsgAutoLogMissing),
                DialogTone::Info,
                self.lang,
                window,
                cx,
            );
            return;
        };
        match read_text_no_bom(&log_path) {
            Ok(txt) => {
                open_text_viewer_dialog(tr(self.lang, K::TitleAutoLog), &txt, self.lang, window, cx)
            }
            Err(e) => open_alert_dialog(
                tr(self.lang, K::TitleAutoLog),
                format!("{e:#}"),
                DialogTone::Danger,
                self.lang,
                window,
                cx,
            ),
        }
    }

    pub fn set_backup_filter(&mut self, filter: BackupFilter, cx: &mut Context<Self>) {
        self.backup.filter = filter;
        self.rebuild_backup_tree(cx);
        cx.notify();
    }

    pub fn toggle_hide_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backup.hide_missing = !self.backup.hide_missing;
        self.rebuild_backup_tree(cx);
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    pub fn toggle_or_set_backup_password(
        &mut self,
        always_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !always_prompt && !self.adv.encrypt_enabled {
            self.adv.encrypt_enabled = false;
            self.wipe_secrets();
            self.refresh_backup_summary();
            self.persist_ui_prefs(Some(window), cx);
            cx.notify();
            return;
        }
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        open_password_dialog(
            tr(lang, K::TitleSetPw),
            tr(lang, K::PromptSetPw),
            true,
            lang,
            move |pw, win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.adv.password = Some(pw);
                    this.adv.encrypt_enabled = true;
                    this.refresh_backup_summary();
                    this.persist_ui_prefs(Some(win), cx);
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn open_appdata_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backup.appdata.is_empty() {
            if self.busy {
                return;
            }
            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            self.begin_worker(
                tr(self.lang, K::ScanningAppData),
                tr(self.lang, K::ScanningAppData),
                cx,
            );
            spawn_appdata_scan_worker(self.tx.clone(), true, Some(cancel));
            return;
        }
        let lang = self.lang;
        let choices = self.backup.appdata.clone();
        let entity = cx.entity().downgrade();
        open_appdata_picker_dialog(
            &choices,
            lang,
            move |updated, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.backup.appdata = updated;
                    this.backup.appdata_tree.clear();
                    this.backup.appdata_expanded.clear();
                    this.rebuild_backup_tree(cx);
                    this.refresh_backup_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn open_custom_paths_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let choices = self.backup.custom.clone();
        let entity = cx.entity().downgrade();
        open_custom_paths_picker_dialog(
            &choices,
            lang,
            move |updated, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.backup.custom = updated;
                    this.backup.custom_tree.clear();
                    this.backup.custom_expanded.clear();
                    this.rebuild_backup_tree(cx);
                    this.refresh_backup_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn add_dropped_custom_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut added = 0usize;
        for path in paths {
            if !path.exists() {
                continue;
            }
            let exists = self
                .backup
                .custom
                .iter()
                .any(|c| c.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()));
            if let Some(existing) = self
                .backup
                .custom
                .iter_mut()
                .find(|c| c.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                existing.checked = true;
                added += 1;
                continue;
            }
            if !exists {
                let bytes = probe_path(path, CACHE_DIR_EXCLUDES, 256).bytes;
                let badge = if bytes > 0 {
                    format_bytes(bytes)
                } else {
                    tr(lang, K::BadgeReady).to_string()
                };
                self.backup.custom.push(CustomChoice {
                    path: path.clone(),
                    badge,
                    checked: true,
                    bytes,
                });
                added += 1;
            }
        }
        if added > 0 {
            self.rebuild_backup_tree(cx);
            self.refresh_backup_summary();
            self.persist_ui_prefs(Some(window), cx);
            self.push_toast_success(
                tr(lang, K::TitleCustomPicker),
                format!("+{added}"),
                window,
                cx,
            );
            cx.notify();
        }
    }

    pub fn open_packages_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let pkgs = snap.all_packages();
        if pkgs.is_empty() {
            return;
        }
        let lang = self.lang;
        let selected_keys = self.restore.package_keys.clone();
        let entity = cx.entity().downgrade();
        open_packages_picker_dialog(
            &pkgs,
            &selected_keys,
            lang,
            move |keys, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.restore.package_keys = keys;
                    this.refresh_restore_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn collect_backup_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for p in &self.backup.probed {
            if let Some(nodes) = self.backup.tree.get(&p.item.id) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(p.item.id.clone(), sel);
                }
            }
        }
        map
    }

    pub fn collect_appdata_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for ap in &self.backup.appdata {
            let k = appdata_tree_key(ap);
            if let Some(nodes) = self.backup.appdata_tree.get(&k) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(ap.label(), sel);
                }
            }
        }
        map
    }

    pub fn collect_custom_subkeys(&self) -> HashMap<PathBuf, HashSet<String>> {
        let mut map = HashMap::new();
        for cu in &self.backup.custom {
            let k = custom_tree_key(&cu.path);
            if let Some(nodes) = self.backup.custom_tree.get(&k) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(cu.path.clone(), sel);
                }
            }
        }
        map
    }

    pub fn collect_restore_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for (subdir, nodes) in &self.restore.tree {
            if let Some(sel) = collect_tree_selection(nodes) {
                map.insert(subdir.clone(), sel);
            }
        }
        map
    }

    fn build_backup_selection(&self, single: Option<RowKind>) -> BackupSelection {
        match single {
            Some(RowKind::BuiltIn(i)) => {
                let mut mask = vec![false; self.backup.probed.len()];
                if i < mask.len() {
                    mask[i] = true;
                }
                collect_backup_selection(&self.backup.probed, &mask, &[], &[])
            }
            Some(RowKind::AppData(i)) => BackupSelection {
                builtin: Vec::new(),
                appdata: self.backup.appdata.get(i).cloned().into_iter().collect(),
                custom: Vec::new(),
            },
            Some(RowKind::Custom(i)) => BackupSelection {
                builtin: Vec::new(),
                appdata: Vec::new(),
                custom: self.backup.custom.get(i).cloned().into_iter().collect(),
            },
            None => collect_backup_selection(
                &self.backup.probed,
                &self.backup.checked,
                &self.backup.appdata,
                &self.backup.custom,
            ),
        }
    }

    pub fn start_backup(
        &mut self,
        single_row: Option<RowKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let raw_root = clean_root_input(&self.root_input_text(cx));
        if raw_root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(lang, K::MainWindowTitle),
                tr(lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                lang,
                window,
                cx,
            );
            return;
        }
        let backup_root = normalize_backup_target_root(raw_root);
        let root_disp = backup_root.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(root_disp.clone(), window, cx));
        self.record_recent_root(&root_disp);

        let selection = self.build_backup_selection(single_row);
        let total = selection.total();
        if total == 0 {
            return;
        }

        if self.adv.encrypt_enabled && self.adv.password.is_none() {
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.adv.password = Some(pw);
                        this.refresh_backup_summary();
                        this.start_backup(single_row, win, cx);
                    });
                },
                window,
                cx,
            );
            return;
        }

        let password = if self.adv.encrypt_enabled {
            self.adv.password.clone()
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
        )
        .to_string();
        let dir_disp = backup_dir.display().to_string();

        let downgrade_encrypted =
            inc_active && password.is_none() && backup_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file();
        let mut confirm_msg =
            if let Some(free) = disk_free_bytes(&backup_root).filter(|&f| f < 256 * 1024 * 1024) {
                format!(
                    "{}\n\n{}",
                    fmt_low_disk_space_confirm(lang, &format_bytes(free), ">= 256 MB", &dir_disp),
                    fmt_confirm_backup(lang, total, &dir_disp, &mode_desc)
                )
            } else {
                fmt_confirm_backup(lang, total, &dir_disp, &mode_desc)
            };
        let same_os_drive = is_same_drive_as_os(&backup_root);
        let cloud_synced = is_cloud_synced_path(&backup_root);
        let has_dest_warning = downgrade_encrypted || same_os_drive || cloud_synced;
        if same_os_drive {
            confirm_msg.push_str(
                "\n\n[WARN] Destination is on the OS drive. Formatting or losing the OS drive will also lose this backup.",
            );
        }
        if cloud_synced {
            if password.is_some() {
                confirm_msg.push_str(
                    "\n\n[WARN] Destination appears to be inside a cloud-synced folder (OneDrive/Dropbox/Google Drive/iCloud).",
                );
            } else {
                confirm_msg.push_str(
                    "\n\n[WARN] Destination is inside a cloud-synced folder without encryption. Sensitive files may be uploaded in plaintext.",
                );
            }
        }
        if downgrade_encrypted {
            confirm_msg.push_str(&format!(
                "\n\nWARNING: '{}' currently contains an encrypted snapshot (snapshot.rrbak). Proceeding without encryption will replace and remove the encrypted archive.",
                dir_disp
            ));
        }

        let opts = BackupOptions {
            incremental: inc_active,
            mirror: inc_active && self.adv.mirror,
            password,
            builtin_subkeys: self.collect_backup_subkeys(),
            appdata_subkeys: self.collect_appdata_subkeys(),
            custom_subkeys: self.collect_custom_subkeys(),
            lang,
            cancel: None,
            allow_downgrade_encrypted: downgrade_encrypted,
        };
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleConfirmBackup),
            confirm_msg,
            if has_dest_warning {
                DialogTone::Warning
            } else {
                DialogTone::Info
            },
            tr(lang, K::BtnStartBackup),
            tr(lang, K::BtnCancel),
            downgrade_encrypted,
            move |_, cx| {
                let _ = entity.update(cx, |this, cx| {
                    let cancel = CancelToken::new();
                    let mut run_opts = opts.clone();
                    run_opts.cancel = Some(cancel.clone());
                    this.active_cancel = Some(cancel);
                    let hdr = fmt_log_starting_backup(lang, total, &mode_desc, &dir_disp);
                    this.begin_worker(tr(lang, K::BtnStartBackup), &hdr, cx);
                    spawn_backup_worker(
                        this.tx.clone(),
                        backup_dir.clone(),
                        created_iso.clone(),
                        selection.clone(),
                        run_opts,
                    );
                });
            },
            window,
            cx,
        );
    }

    pub fn run_dry_run_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let raw_root = clean_root_input(&self.root_input_text(cx));
        if raw_root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(lang, K::MainWindowTitle),
                tr(lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                lang,
                window,
                cx,
            );
            return;
        }
        let backup_root = normalize_backup_target_root(raw_root);
        let root_disp = backup_root.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(root_disp.clone(), window, cx));
        self.record_recent_root(&root_disp);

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
        )
        .to_string();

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
            allow_downgrade_encrypted: false,
        };
        let header = format!("[{}] {}", tr(lang, K::BtnDryRun), dest_dir.display());
        self.begin_worker(tr(lang, K::BtnDryRun), &header, cx);
        spawn_dry_run_worker(self.tx.clone(), dest_dir, mode_desc, selection, opts);
    }

    pub fn verify_selected_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

        if encrypted {
            let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleVerifySnap),
                prompt,
                false,
                lang,
                move |pw, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.launch_verify_worker(
                            snap_dir.clone(),
                            snap_name.clone(),
                            Some(pw),
                            true,
                            cx,
                        );
                    });
                },
                window,
                cx,
            );
        } else {
            self.launch_verify_worker(snap_dir, snap_name, None, false, cx);
        }
    }

    fn launch_verify_worker(
        &mut self,
        snap_dir: PathBuf,
        snap_name: String,
        password: Option<String>,
        encrypted: bool,
        cx: &mut Context<Self>,
    ) {
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        let lang = self.lang;
        self.begin_worker(
            tr(lang, K::BtnVerifySnap),
            &format!("[Verify] {}", snap_dir.display()),
            cx,
        );
        spawn_verify_snapshot_worker(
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

    pub fn compare_snapshots(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.restore.snapshots.len() < 2 {
            open_alert_dialog(
                tr(lang, K::TitleCompareSnap),
                tr(lang, K::MsgNeedTwoSnapshots),
                DialogTone::Info,
                lang,
                window,
                cx,
            );
            return;
        }
        let a_idx = self.restore.active.min(self.restore.snapshots.len() - 1);
        let b_idx = if a_idx + 1 < self.restore.snapshots.len() {
            a_idx + 1
        } else {
            0
        };
        let report = compare_snapshots_report(
            &self.restore.snapshots[b_idx],
            &self.restore.snapshots[a_idx],
            lang,
        );
        open_text_viewer_dialog(tr(lang, K::TitleCompareSnap), &report, lang, window, cx);
    }

    pub fn start_restore(
        &mut self,
        single_entry: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let entries: Vec<ManifestEntry> = if let Some(idx) = single_entry {
            let Some(e) = snap.manifest.items.get(idx) else {
                return;
            };
            vec![e.clone()]
        } else {
            collect_restore_entries(&snap.manifest.items, &self.restore.checked)
        };
        if entries.is_empty() {
            return;
        }

        let snap_dir = snap.snapshot_dir.clone();
        let snap_name = snap.display_name.clone();
        let old_user = snap.manifest.username.clone();
        let snap_encrypted = snap.encrypted;
        let snap_bytes = snap.size_bytes;
        let all_pkgs = snap.all_packages();
        let selected_keys: HashSet<String> = self.restore.package_keys.iter().cloned().collect();
        let selected_packages: Vec<_> = all_pkgs
            .into_iter()
            .filter(|p| selected_keys.contains(&p.key()))
            .collect();
        let item_subkeys = self.collect_restore_subkeys();

        if snap_encrypted {
            let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleUnlockSnap),
                prompt,
                false,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.confirm_and_run_restore(
                            snap_dir.clone(),
                            snap_name.clone(),
                            old_user.clone(),
                            snap_bytes,
                            entries.clone(),
                            RestoreOptions {
                                password: Some(pw),
                                selected_packages: selected_packages.clone(),
                                item_subkeys: item_subkeys.clone(),
                                lang,
                                cancel: None,
                                allow_low_temp_space: false,
                            },
                            win,
                            cx,
                        );
                    });
                },
                window,
                cx,
            );
        } else {
            self.confirm_and_run_restore(
                snap_dir,
                snap_name,
                old_user,
                snap_bytes,
                entries,
                RestoreOptions {
                    password: None,
                    selected_packages,
                    item_subkeys,
                    lang,
                    cancel: None,
                    allow_low_temp_space: false,
                },
                window,
                cx,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_and_run_restore(
        &mut self,
        snap_dir: PathBuf,
        snap_name: String,
        old_username: String,
        snap_bytes: u64,
        entries: Vec<ManifestEntry>,
        opts: RestoreOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut warn = build_restore_warning_lang(&snap_name, &entries, self.is_admin, lang);
        let running = running_restore_processes(&entries);
        let close_label = if running.is_empty() {
            None
        } else {
            warn.push_str("\n\n");
            warn.push_str(&fmt_running_apps_warn(lang, &running.join(", ")));
            Some(SharedString::from(tr(lang, K::ChkCloseRunningApps)))
        };

        let entity = cx.entity().downgrade();
        open_restore_confirm_dialog(
            tr(lang, K::TitleConfirmRestore),
            warn,
            close_label,
            lang,
            move |should_close, win, cx| {
                if opts.password.is_some() {
                    let need = required_restore_temp_bytes(snap_bytes);
                    let tmp = std::env::temp_dir();
                    if let Some(free) = disk_free_bytes(&tmp).filter(|&f| f < need) {
                        let msg = fmt_low_disk_space_confirm(
                            lang,
                            &format_bytes(free),
                            &format_bytes(need),
                            &tmp.display().to_string(),
                        );
                        let ent2 = entity.clone();
                        let running2 = running.clone();
                        let snap_dir2 = snap_dir.clone();
                        let old_u2 = old_username.clone();
                        let entries2 = entries.clone();
                        let mut opts2 = opts.clone();
                        opts2.allow_low_temp_space = true;
                        open_confirm_dialog(
                            tr(lang, K::TitleLowDiskSpace),
                            msg,
                            DialogTone::Warning,
                            tr(lang, K::BtnYes),
                            tr(lang, K::BtnNo),
                            false,
                            move |_, cx| {
                                let _ = ent2.update(cx, |this, cx| {
                                    this.spawn_restore_with_options(
                                        &running2,
                                        should_close,
                                        snap_dir2.clone(),
                                        old_u2.clone(),
                                        entries2.clone(),
                                        opts2.clone(),
                                        cx,
                                    );
                                });
                            },
                            win,
                            cx,
                        );
                        return;
                    }
                }
                let _ = entity.update(cx, |this, cx| {
                    this.spawn_restore_with_options(
                        &running,
                        should_close,
                        snap_dir.clone(),
                        old_username.clone(),
                        entries.clone(),
                        opts.clone(),
                        cx,
                    );
                });
            },
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_restore_with_options(
        &mut self,
        running: &[String],
        should_close: bool,
        snap_dir: PathBuf,
        old_username: String,
        entries: Vec<ManifestEntry>,
        mut opts: RestoreOptions,
        cx: &mut Context<Self>,
    ) {
        if should_close && !running.is_empty() {
            let refs: Vec<&str> = running.iter().map(|s| s.as_str()).collect();
            let closed = terminate_processes(&refs);
            if closed > 0 {
                self.append_log(format!(
                    "[Pre-Restore] Closed {closed} running app process(es): {}",
                    running.join(", ")
                ));
            }
        }
        let lang = self.lang;
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        opts.cancel = Some(cancel);
        let dir_disp = snap_dir.display().to_string();
        let hdr = fmt_log_starting_restore(lang, entries.len(), &dir_disp);
        self.begin_worker(tr(lang, K::BtnRestoreSelected), &hdr, cx);
        spawn_restore_worker(self.tx.clone(), snap_dir, old_username, entries, opts);
    }

    pub fn open_backup_item_source(
        &self,
        row_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.backup.rows.get(row_idx) else {
            return;
        };
        if !row.path.is_empty() {
            let nested = match row.kind {
                RowKind::BuiltIn(i) => self
                    .backup
                    .probed
                    .get(i)
                    .and_then(|p| self.backup.tree.get(&p.item.id))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
                RowKind::AppData(i) => self
                    .backup
                    .appdata
                    .get(i)
                    .and_then(|a| self.backup.appdata_tree.get(&appdata_tree_key(a)))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
                RowKind::Custom(i) => self
                    .backup
                    .custom
                    .get(i)
                    .and_then(|c| self.backup.custom_tree.get(&custom_tree_key(&c.path)))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
            };
            if let Some(p) = nested.filter(|d| d.exists()) {
                let target = if p.is_file() {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                };
                open_in_explorer(&target);
                return;
            }
        }

        let dir: Option<PathBuf> = match row.kind {
            RowKind::BuiltIn(i) => {
                let Some(p) = self.backup.probed.get(i) else {
                    return;
                };
                match &p.item.strategy {
                    ItemStrategy::FolderPairs { pairs, .. } => pairs
                        .iter()
                        .map(|(_, path)| {
                            if path.is_file() {
                                path.parent().unwrap_or(path).to_path_buf()
                            } else {
                                path.clone()
                            }
                        })
                        .find(|d| d.exists()),
                    ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                        user_data_dir.exists().then(|| user_data_dir.clone())
                    }
                    ItemStrategy::GeckoBrowser { root_dir, .. } => {
                        root_dir.exists().then(|| root_dir.clone())
                    }
                    ItemStrategy::SteamConfig => find_steam_dir(),
                    ItemStrategy::UserFonts => {
                        let f = appdata_local().join("Microsoft\\Windows\\Fonts");
                        f.exists().then_some(f)
                    }
                    ItemStrategy::HostsFile => Some(hosts_dir_path()),
                    ItemStrategy::CodeEditor { user_dir, .. } => {
                        user_dir.exists().then(|| user_dir.clone())
                    }
                    _ => None,
                }
            }
            RowKind::AppData(i) => self.backup.appdata.get(i).map(|a| {
                if a.scope_roaming {
                    appdata_roaming().join(&a.folder)
                } else {
                    appdata_local().join(&a.folder)
                }
            }),
            RowKind::Custom(i) => self.backup.custom.get(i).map(|c| {
                if c.path.is_file() {
                    c.path.parent().unwrap_or(&c.path).to_path_buf()
                } else {
                    c.path.clone()
                }
            }),
        };

        if let Some(d) = dir.filter(|p| p.exists()) {
            open_in_explorer(&d);
        } else {
            open_alert_dialog(
                tr(self.lang, K::TitleOpenSource),
                tr(self.lang, K::MsgNoLocalFolder),
                DialogTone::Info,
                self.lang,
                window,
                cx,
            );
        }
    }

    pub fn open_restore_item_backup_folder(&self, row_idx: usize) {
        let Some(row) = self.restore.rows.get(row_idx) else {
            return;
        };
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return;
        };
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        if !row.path.is_empty() {
            if let Some(node) = self
                .restore
                .tree
                .get(&entry.subdir)
                .and_then(|r| node_at(r, &row.path))
            {
                if let Some(p) = node.fs_path.as_ref().filter(|d| d.exists()) {
                    let target = if p.is_file() {
                        p.parent().unwrap_or(p).to_path_buf()
                    } else {
                        p.clone()
                    };
                    open_in_explorer(&target);
                    return;
                }
            }
        }
        let sub = snap.snapshot_dir.join(&entry.subdir);
        if sub.exists() {
            open_in_explorer(&sub);
        } else {
            open_in_explorer(&snap.snapshot_dir);
        }
    }

    pub fn open_restore_item_target(
        &self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let old_u = &snap.manifest.username;
        let builtins = build_builtin_items();
        let target: Option<PathBuf> = match entry.kind {
            EntryKind::AppDataRoaming => entry
                .target_name
                .as_deref()
                .map(|n| appdata_roaming().join(n)),
            EntryKind::AppDataLocal => entry
                .target_name
                .as_deref()
                .map(|n| appdata_local().join(n)),
            EntryKind::CustomPath => entry.original_path.as_deref().map(|orig| {
                let p = remap_user_path(Path::new(orig), old_u.trim());
                if p.is_file() {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                }
            }),
            EntryKind::BuiltIn => builtins
                .iter()
                .find(|b| b.id == entry.id)
                .and_then(|b| match &b.strategy {
                    ItemStrategy::FolderPairs { pairs, .. } => pairs
                        .iter()
                        .map(|(_, path)| {
                            if path.is_file() {
                                path.parent().unwrap_or(path).to_path_buf()
                            } else {
                                path.clone()
                            }
                        })
                        .find(|d| d.exists()),
                    ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                        Some(user_data_dir.clone())
                    }
                    ItemStrategy::GeckoBrowser { root_dir, .. } => Some(root_dir.clone()),
                    ItemStrategy::SteamConfig => find_steam_dir(),
                    ItemStrategy::UserFonts => {
                        Some(appdata_local().join("Microsoft\\Windows\\Fonts"))
                    }
                    ItemStrategy::HostsFile => Some(hosts_dir_path()),
                    ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
                    _ => None,
                }),
        };

        if let Some(d) = target.filter(|p| p.exists()) {
            open_in_explorer(&d);
        } else {
            open_alert_dialog(
                tr(self.lang, K::TitleOpenTarget),
                tr(self.lang, K::MsgTargetNotExist),
                DialogTone::Info,
                self.lang,
                window,
                cx,
            );
        }
    }

    pub fn edit_restore_custom_target(
        &mut self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(e) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let curr = e.original_path.clone().unwrap_or_default();
        let label = e.display.clone();
        let entity = cx.entity().downgrade();
        open_text_prompt_dialog(
            tr(lang, K::TitleEditTargetPath),
            fmt_edit_target_prompt(lang, &label),
            &curr,
            true,
            lang,
            move |new_p, win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if let Some(s) = this.restore.snapshots.get_mut(this.restore.active) {
                        match update_custom_entry_target_lang(s, entry_idx, &new_p, lang) {
                            Ok(()) => {
                                this.append_log(fmt_log_updated_target(lang, &new_p));
                                this.load_active_snapshot_rows(cx);
                                cx.notify();
                            }
                            Err(e) => {
                                open_alert_dialog(
                                    tr(lang, K::TitleUpdateFailed),
                                    format!("{e:#}"),
                                    DialogTone::Danger,
                                    lang,
                                    win,
                                    cx,
                                );
                            }
                        }
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn delete_restore_snapshot_entry(
        &mut self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(e) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let item_name = snap.format_restore_row_lang(e, lang).0;
        let msg = fmt_confirm_delete_item(lang, &item_name);
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleDeleteFromSnap),
            msg,
            DialogTone::Danger,
            tr(lang, K::BtnYes),
            tr(lang, K::BtnNo),
            true,
            move |win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if let Some(s) = this.restore.snapshots.get_mut(this.restore.active) {
                        match delete_entry_from_snapshot_lang(s, entry_idx, lang) {
                            Ok(()) => {
                                this.append_log(fmt_log_deleted_item(lang, &item_name));
                                this.trigger_snapshots_refresh(cx);
                                cx.notify();
                            }
                            Err(e) => {
                                open_alert_dialog(
                                    tr(lang, K::TitleDeleteFailed),
                                    format!("{e:#}"),
                                    DialogTone::Danger,
                                    lang,
                                    win,
                                    cx,
                                );
                            }
                        }
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn encrypt_or_unlock_selected_snapshot(
        &mut self,
        encrypt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let snap_name = snap.display_name.clone();
        let dir = snap.snapshot_dir.clone();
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

        let entity = cx.entity().downgrade();
        open_password_dialog(
            title,
            prompt,
            encrypt,
            lang,
            move |pw, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    let cancel = CancelToken::new();
                    this.active_cancel = Some(cancel.clone());
                    this.begin_worker(title, "", cx);
                    spawn_snapshot_crypto_worker(
                        this.tx.clone(),
                        dir.clone(),
                        pw,
                        encrypt,
                        lang,
                        Some(cancel),
                    );
                });
            },
            window,
            cx,
        );
    }

    pub fn delete_selected_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let dir = snap.snapshot_dir.clone();
        let msg = fmt_confirm_delete_snap(lang, &dir.display().to_string());
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleDeleteSnap),
            msg,
            DialogTone::Danger,
            tr(lang, K::BtnDeleteSnap),
            tr(lang, K::BtnCancel),
            true,
            move |_, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if this.busy {
                        return;
                    }
                    this.begin_worker(
                        tr(lang, K::BtnDeleteSnap),
                        &format!("[Delete] {}", dir.display()),
                        cx,
                    );
                    spawn_delete_snapshot_worker(this.tx.clone(), dir.clone(), lang);
                });
            },
            window,
            cx,
        );
    }

    pub fn refresh_schedule_status(&self) {
        spawn_schedule_status_worker(self.tx.clone(), self.lang);
    }

    pub fn refresh_tools_status(&mut self) {
        if !self.adv.tools_checked {
            self.adv.tools_checked = true;
            spawn_tools_status_worker(self.tx.clone());
        }
    }

    pub fn load_advanced_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = load_auto_config(&default_config_path()).ok();
        let (freq_idx, weekly_day, amode_idx, keep_idx, hhmm, dpapi_saved) = match loaded {
            Some(c) => {
                let fi = match c.frequency {
                    ScheduleFrequency::Daily => 0,
                    ScheduleFrequency::Weekly => 1,
                    ScheduleFrequency::OnLogon => 2,
                };
                let wd = weekly_code_to_idx(&c.weekly_day);
                let am = if c.incremental { 0 } else { 1 };
                let ki = match c.keep_last_n {
                    0 => 0,
                    1..=3 => 1,
                    4..=5 => 2,
                    _ => 3,
                };
                if c.encrypt {
                    self.adv.encrypt_enabled = true;
                }
                self.adv.incremental = c.incremental;
                self.adv.mirror = c.incremental && c.mirror;
                if !c.backup_root.as_os_str().is_empty()
                    && self.root_input_text(cx).trim().is_empty()
                {
                    let s = c.backup_root.to_string_lossy().to_string();
                    self.edit_root
                        .update(cx, |inp, cx| inp.set_value(s, window, cx));
                }
                let dpapi = c.encrypt && c.encrypted_password_dpapi.is_some();
                (fi, wd, am, ki, c.time_hhmm, dpapi)
            }
            None => (
                0,
                0,
                if self.adv.incremental { 0 } else { 1 },
                2,
                "22:00".to_string(),
                false,
            ),
        };
        self.adv.freq_idx = freq_idx;
        self.adv.weekly_day = weekly_day;
        self.adv.amode_idx = amode_idx;
        self.adv.incremental = amode_idx == 0;
        if !self.adv.incremental {
            self.adv.mirror = false;
        }
        self.adv.keep_idx = keep_idx;
        self.adv.dpapi_saved = dpapi_saved;
        self.edit_adv_time
            .update(cx, |inp, cx| inp.set_value(hhmm, window, cx));
        self.sync_select_items(window, cx);
        self.refresh_backup_summary();
        self.refresh_schedule_status();
    }

    pub fn build_auto_config_from_ui(&self, cx: &App) -> Result<AutoBackupConfig, String> {
        let freq_idx = self
            .select_adv_freq
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(self.adv.freq_idx);
        let weekly_idx = self
            .select_adv_day
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(self.adv.weekly_day as usize);
        let amode_idx = self
            .select_adv_amode
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(self.adv.amode_idx);
        let keep_idx = self
            .select_adv_keep
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(self.adv.keep_idx);

        let frequency = match freq_idx {
            1 => ScheduleFrequency::Weekly,
            2 => ScheduleFrequency::OnLogon,
            _ => ScheduleFrequency::Daily,
        };
        let weekly_day = WEEKLY_CODES
            .get(weekly_idx)
            .copied()
            .unwrap_or("SUN")
            .to_string();
        let keep_last_n = match keep_idx {
            0 => 0,
            1 => 3,
            2 => 5,
            _ => 10,
        };
        let time_hhmm = self.edit_adv_time.read(cx).value().trim().to_string();
        let backup_root = normalize_backup_target_root(clean_root_input(&self.root_input_text(cx)));
        let builtin_ids: Vec<String> = self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
            .filter(|&(_, c)| c)
            .map(|(p, _)| p.item.id.clone())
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
            if let Some(pw) = self.adv.password.as_deref() {
                let protected = dpapi_protect_str(pw).map_err(|e| {
                    format!("Failed to protect auto-backup password with DPAPI: {e:#}")
                })?;
                Some(protected)
            } else if self.adv.dpapi_saved {
                let saved = load_auto_config(&default_config_path())
                    .ok()
                    .and_then(|c| c.encrypted_password_dpapi);
                if saved.is_none() {
                    return Err(
                        "Encrypted auto-backup is enabled, but no saved DPAPI password was found. Please set the password again."
                            .to_string(),
                    );
                }
                saved
            } else {
                return Err("Encrypted auto-backup is enabled, but no password is set.".to_string());
            }
        } else {
            None
        };

        let incremental = amode_idx == 0;
        Ok(AutoBackupConfig {
            backup_root,
            incremental,
            mirror: incremental && self.adv.mirror,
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
            encrypt: self.adv.encrypt_enabled,
            encrypted_password_dpapi,
        })
    }

    pub fn save_and_enable_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        if self.adv.encrypt_enabled && self.adv.password.is_none() && !self.adv.dpapi_saved {
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.adv.password = Some(pw);
                        this.refresh_backup_summary();
                        this.save_and_enable_schedule(win, cx);
                    });
                },
                window,
                cx,
            );
            return;
        }

        let mut cfg = match self.build_auto_config_from_ui(cx) {
            Ok(c) => c,
            Err(e) => {
                open_alert_dialog(
                    tr(lang, K::TitleSaveCfgFailed),
                    e,
                    DialogTone::Danger,
                    lang,
                    window,
                    cx,
                );
                return;
            }
        };
        let valid_time = if cfg.frequency == ScheduleFrequency::OnLogon {
            validate_hhmm_lang(&cfg.time_hhmm, lang).unwrap_or_else(|_| "03:00".to_string())
        } else {
            match validate_hhmm_lang(&cfg.time_hhmm, lang) {
                Ok(t) => t,
                Err(e) => {
                    open_alert_dialog(
                        tr(lang, K::TitleInvalidTime),
                        format!("{e:#}"),
                        DialogTone::Warning,
                        lang,
                        window,
                        cx,
                    );
                    return;
                }
            }
        };
        cfg.time_hhmm = valid_time.clone();
        self.edit_adv_time
            .update(cx, |inp, cx| inp.set_value(valid_time, window, cx));

        let cfg_path = default_config_path();
        if let Err(e) = save_auto_config(&cfg_path, &cfg) {
            open_alert_dialog(
                tr(lang, K::TitleSaveCfgFailed),
                format!("{e:#}"),
                DialogTone::Danger,
                lang,
                window,
                cx,
            );
            return;
        }
        self.adv.dpapi_saved = cfg.encrypt && cfg.encrypted_password_dpapi.is_some();

        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };
        if is_same_drive_as_os(&cfg.backup_root) {
            self.append_log(
                "[WARN] Scheduled backup destination is on the OS drive. Formatting or losing the OS drive will also lose these backups.",
            );
        }
        if is_cloud_synced_path(&cfg.backup_root) {
            self.append_log(if cfg.encrypt {
                "[WARN] Scheduled backup destination appears to be inside a cloud-synced folder."
            } else {
                "[WARN] Scheduled backup destination is inside a cloud-synced folder without encryption."
            });
        }
        if let Some(warn) = warn_if_volatile_portable_path(&exe_path) {
            self.append_log(format!("[WARN] {warn}"));
        }
        self.begin_worker(
            tr(lang, K::BtnSaveEnable),
            &format!(
                "[AutoBackup] Registering scheduled task -> {}",
                cfg_path.display()
            ),
            cx,
        );
        spawn_schedule_save_worker(self.tx.clone(), exe_path, cfg_path, cfg, lang);
        cx.notify();
    }

    pub fn run_auto_backup_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        if self.adv.encrypt_enabled && self.adv.password.is_none() && !self.adv.dpapi_saved {
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.adv.password = Some(pw);
                        this.refresh_backup_summary();
                        this.run_auto_backup_now(win, cx);
                    });
                },
                window,
                cx,
            );
            return;
        }

        let cfg = match self.build_auto_config_from_ui(cx) {
            Ok(c) => c,
            Err(e) => {
                open_alert_dialog(
                    tr(lang, K::TitleAutoFailed),
                    e,
                    DialogTone::Danger,
                    lang,
                    window,
                    cx,
                );
                return;
            }
        };
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        self.begin_worker(tr(lang, K::BtnRunNow), tr(lang, K::LogAutoStarting), cx);

        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = execute_auto_backup_with_callbacks(
                &cfg,
                lang,
                Some(cancel.clone()),
                |step, total, status| {
                    let _ =
                        tx.send_blocking(WorkerEvent::Progress(step, total, status.to_string()));
                },
                |line| {
                    let _ = tx.send_blocking(WorkerEvent::Log(line.to_string()));
                },
            );
            match res {
                Ok(msg) => {
                    let _ = tx.send_blocking(WorkerEvent::Log(format!("[AutoBackup OK] {msg}")));
                    let _ = tx.send_blocking(WorkerEvent::Finished {
                        was_backup: true,
                        outcome: WorkerOutcome::Success,
                        title: tr(lang, K::TitleAutoComplete).into(),
                        message: msg,
                    });
                }
                Err(_) if cancel.is_cancelled() => {
                    let _ = tx.send_blocking(WorkerEvent::Finished {
                        was_backup: true,
                        outcome: WorkerOutcome::Cancelled,
                        title: tr(lang, K::TitleCancelled).into(),
                        message: tr(lang, K::MsgOperationCancelled).into(),
                    });
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    let _ = tx.send_blocking(WorkerEvent::Log(format!("[AutoBackup ERROR] {msg}")));
                    let _ = tx.send_blocking(WorkerEvent::Finished {
                        was_backup: true,
                        outcome: WorkerOutcome::Error,
                        title: tr(lang, K::TitleAutoFailed).into(),
                        message: msg,
                    });
                }
            }
        });
    }

    pub fn sync_auto_backup_from_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.adv.encrypt_enabled && self.adv.password.is_none() && !self.adv.dpapi_saved {
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.adv.password = Some(pw);
                        this.refresh_backup_summary();
                        this.sync_auto_backup_from_tab(win, cx);
                    });
                },
                window,
                cx,
            );
            return;
        }
        let cfg = match self.build_auto_config_from_ui(cx) {
            Ok(c) => c,
            Err(e) => {
                open_alert_dialog(
                    tr(lang, K::TitleSaveCfgFailed),
                    e,
                    DialogTone::Danger,
                    lang,
                    window,
                    cx,
                );
                return;
            }
        };
        let cfg_path = default_config_path();
        match save_auto_config(&cfg_path, &cfg) {
            Ok(()) => {
                self.adv.incremental = cfg.incremental;
                self.adv.amode_idx = if cfg.incremental { 0 } else { 1 };
                self.adv.mirror = cfg.incremental && cfg.mirror;
                self.adv.dpapi_saved = cfg.encrypt && cfg.encrypted_password_dpapi.is_some();
                self.refresh_backup_summary();
                if is_same_drive_as_os(&cfg.backup_root) {
                    self.append_log(
                        "[WARN] Scheduled backup destination is on the OS drive. Formatting or losing the OS drive will also lose these backups.",
                    );
                }
                if is_cloud_synced_path(&cfg.backup_root) {
                    self.append_log(if cfg.encrypt {
                        "[WARN] Scheduled backup destination appears to be inside a cloud-synced folder."
                    } else {
                        "[WARN] Scheduled backup destination is inside a cloud-synced folder without encryption."
                    });
                }
                self.append_log(format!("[AutoBackup] Synced -> {}", cfg_path.display()));
                self.push_toast_success(
                    tr(lang, K::BtnSyncFromBackup),
                    self.bk_sync_summary.clone(),
                    window,
                    cx,
                );
            }
            Err(e) => open_alert_dialog(
                tr(lang, K::TitleSaveCfgFailed),
                format!("{e:#}"),
                DialogTone::Danger,
                lang,
                window,
                cx,
            ),
        }
        cx.notify();
    }

    pub fn disable_schedule(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        self.begin_worker(
            tr(lang, K::BtnDisable),
            "[AutoBackup] Removing scheduled task...",
            cx,
        );
        spawn_schedule_disable_worker(self.tx.clone());
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        self.begin_worker(
            tr(lang, K::StatusCheckingUpdate),
            tr(lang, K::LogCheckingUpdate),
            cx,
        );
        self.progress_pct = 20.0;
        self.progress_indeterminate = false;
        spawn_check_update_worker(self.tx.clone(), cancel);
    }

    fn handle_update_check_result(
        &mut self,
        res: Result<CheckOutcome, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        self.finish_worker(res.is_ok(), cx);
        match res {
            Err(err) => {
                let msg = fmt_update_check_failed(lang, &err);
                self.append_log(format!("[Update] {err}"));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Warning,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::NoReleasesYet) => {
                let msg = fmt_update_no_releases(lang, CURRENT_VERSION);
                self.append_log(format!(
                    "[Update] {} (v{CURRENT_VERSION})",
                    tr(lang, K::MsgNoReleasesYet)
                ));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Info,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::Ready(info)) if !info.has_update => {
                let msg = fmt_update_up_to_date(lang, &info.current_version, &info.latest_version);
                self.append_log(format!(
                    "[OK] Rust Restore v{} is up to date (GitHub: v{}).",
                    info.current_version, info.latest_version
                ));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Success,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::Ready(info)) => {
                if let Err(e) = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(verify_dir_writable))
                    .transpose()
                {
                    let msg = fmt_update_failed_msg(lang, &format!("{e:#}"));
                    open_alert_dialog(
                        tr(lang, K::TitleUpdateFailed),
                        msg,
                        DialogTone::Danger,
                        lang,
                        window,
                        cx,
                    );
                    return;
                }
                let prompt = fmt_update_available_prompt(
                    lang,
                    &info.current_version,
                    &info.latest_version,
                    &info.release_name,
                    &info.published_date,
                    &info.notes_preview,
                );
                let entity = cx.entity().downgrade();
                let rel = info.release;
                let cur = info.current_version;
                let lat = info.latest_version;
                open_confirm_dialog(
                    tr(lang, K::TitleAppUpdate),
                    prompt,
                    DialogTone::Info,
                    tr(lang, K::BtnYes),
                    tr(lang, K::BtnNo),
                    false,
                    move |_, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            let cancel = CancelToken::new();
                            this.active_cancel = Some(cancel.clone());
                            this.begin_worker(
                                tr(lang, K::StatusDownloadingUpdate),
                                &format!("[Update] v{cur} -> v{lat}"),
                                cx,
                            );
                            spawn_apply_update_worker(this.tx.clone(), rel.clone(), lang, cancel);
                        });
                    },
                    window,
                    cx,
                );
            }
        }
    }

    pub fn handle_worker_event(
        &mut self,
        ev: WorkerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        match ev {
            WorkerEvent::Log(line) => {
                self.append_log(line);
                cx.notify();
            }
            WorkerEvent::Progress(step, total, status) => {
                self.progress_indeterminate = total == 0;
                self.progress_pct = if total > 0 {
                    ((step as f32 / total as f32) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                self.status_text = status;
                cx.notify();
            }
            WorkerEvent::Finished {
                was_backup,
                outcome,
                title,
                message,
            } => {
                let ok = outcome == WorkerOutcome::Success;
                self.finish_worker(ok, cx);
                self.trigger_snapshots_refresh(cx);
                if was_backup {
                    self.trigger_backup_scan();
                }
                let tone = match outcome {
                    WorkerOutcome::Success => DialogTone::Success,
                    WorkerOutcome::Warning | WorkerOutcome::Cancelled => DialogTone::Warning,
                    WorkerOutcome::Error => DialogTone::Danger,
                };
                open_alert_dialog(title, message, tone, lang, window, cx);
            }
            WorkerEvent::DryRunReady(res) => {
                self.finish_worker(res.is_ok(), cx);
                match res {
                    Ok(report) => {
                        open_text_viewer_dialog(tr(lang, K::TitleDryRun), &report, lang, window, cx)
                    }
                    Err(err) => {
                        open_alert_dialog(
                            tr(lang, K::TitleDryRun),
                            err,
                            DialogTone::Warning,
                            lang,
                            window,
                            cx,
                        );
                    }
                }
            }
            WorkerEvent::VerifyReady(res) => {
                self.finish_worker(res.is_ok(), cx);
                match res {
                    Ok(msg) => {
                        self.append_log(format!("[OK] {msg}"));
                        open_alert_dialog(
                            tr(lang, K::TitleVerifySnap),
                            msg,
                            DialogTone::Success,
                            lang,
                            window,
                            cx,
                        );
                    }
                    Err(err) => {
                        self.append_log(format!("[Verify ERROR] {err}"));
                        open_alert_dialog(
                            tr(lang, K::TitleVerifySnap),
                            err,
                            DialogTone::Danger,
                            lang,
                            window,
                            cx,
                        );
                    }
                }
            }
            WorkerEvent::UpdateCheckFinished(res) => {
                self.handle_update_check_result(res, window, cx);
            }
            WorkerEvent::UpdateReadyToRestart { version } => {
                self.append_log(fmt_update_restarting_log(lang, &version));
                self.persist_ui_prefs(Some(window), cx);
                self.wipe_secrets();
                self.finish_worker(true, cx);
                window.remove_window();
            }
            WorkerEvent::UpdateFailed(err) => {
                self.finish_worker(false, cx);
                self.append_log(format!("[Update] {err}"));
                let msg = fmt_update_failed_msg(lang, &err);
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Danger,
                    lang,
                    window,
                    cx,
                );
            }
            WorkerEvent::BackupScanReady { probed, expandable } => {
                self.apply_backup_scan_ready(probed, expandable, cx);
                cx.notify();
            }
            WorkerEvent::SnapshotsReady {
                root,
                snaps,
                free_bytes,
            } => {
                self.apply_snapshots_ready(root, snaps, free_bytes, window, cx);
                cx.notify();
            }
            WorkerEvent::AppDataReady {
                choices,
                open_picker,
            } => {
                let was_cancelled = self
                    .active_cancel
                    .as_ref()
                    .is_some_and(CancelToken::is_cancelled);
                if open_picker {
                    self.finish_worker(!was_cancelled, cx);
                    if was_cancelled {
                        cx.notify();
                        return;
                    }
                }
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
                let has_checked = self.backup.appdata.iter().any(|c| c.checked);
                let should_open = open_picker && !was_cancelled && !self.backup.appdata.is_empty();
                if !should_open && has_checked {
                    self.rebuild_backup_tree(cx);
                    self.refresh_backup_summary();
                }
                if should_open {
                    self.open_appdata_picker(window, cx);
                }
                cx.notify();
            }
            WorkerEvent::ScheduleStatusReady(status) => {
                self.adv.sched_status = status;
                cx.notify();
            }
            WorkerEvent::ScheduleSaveFinished(res) => {
                self.finish_worker(res.is_ok(), cx);
                match res {
                    Ok((msg, backup_root, cfg_path)) => {
                        self.append_log(fmt_sched_ok_log(
                            lang,
                            &msg,
                            &cfg_path.display().to_string(),
                        ));
                        self.refresh_schedule_status();
                        let popup = fmt_auto_scheduled_msg(
                            lang,
                            &msg,
                            &backup_root.display().to_string(),
                            &cfg_path.display().to_string(),
                        );
                        open_alert_dialog(
                            tr(lang, K::TitleAutoScheduled),
                            popup,
                            DialogTone::Success,
                            lang,
                            window,
                            cx,
                        );
                    }
                    Err(e) => open_alert_dialog(
                        tr(lang, K::TitleSchedError),
                        e,
                        DialogTone::Danger,
                        lang,
                        window,
                        cx,
                    ),
                }
                cx.notify();
            }
            WorkerEvent::ScheduleDisableFinished(res) => {
                self.finish_worker(res.is_ok(), cx);
                match res {
                    Ok(()) => {
                        self.append_log(tr(lang, K::LogAutoRemoved));
                        self.refresh_schedule_status();
                        self.push_toast_info(
                            tr(lang, K::BtnDisable),
                            tr(lang, K::LogAutoRemoved),
                            window,
                            cx,
                        );
                    }
                    Err(e) => open_alert_dialog(
                        tr(lang, K::TitleSchedError),
                        e,
                        DialogTone::Danger,
                        lang,
                        window,
                        cx,
                    ),
                }
                cx.notify();
            }
            WorkerEvent::SnapshotDeleteFinished(res) => {
                self.finish_worker(res.is_ok(), cx);
                match res {
                    Ok(dir) => {
                        self.append_log(fmt_log_deleted_snap(lang, &dir.display().to_string()));
                        self.trigger_snapshots_refresh(cx);
                    }
                    Err(e) => open_alert_dialog(
                        tr(lang, K::TitleDeleteFailed),
                        e,
                        DialogTone::Danger,
                        lang,
                        window,
                        cx,
                    ),
                }
                cx.notify();
            }
            WorkerEvent::ToolsStatusReady(wg, sc, ch) => {
                self.adv.tools_status = Some((wg, sc, ch));
                cx.notify();
            }
        }
    }
}
