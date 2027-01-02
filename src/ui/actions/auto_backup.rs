use super::weekly_code_to_idx;
use super::WEEKLY_CODES;
use crate::cng::dpapi_protect_str;
use crate::discovery::{clean_root_input, is_cloud_synced_path, is_same_drive_as_os};
use crate::i18n::{tr, K};
use crate::runner::{
    normalize_backup_target_root, spawn_schedule_disable_worker, spawn_schedule_save_worker,
    spawn_schedule_status_worker, spawn_tools_status_worker, WorkerEvent, WorkerOutcome,
};
use crate::schedule::{
    default_config_path, execute_auto_backup_with_callbacks, load_auto_config, save_auto_config,
    validate_hhmm_lang, warn_if_volatile_portable_path, AutoBackupConfig, SavedAppData,
    ScheduleFrequency, AUTO_LOG_FILENAME,
};
use crate::ui::modals::{
    open_alert_dialog, open_password_dialog, open_text_viewer_dialog, DialogTone,
};
use crate::ui::state::RustRestoreApp;
use crate::win::{appdata_local, read_text_no_bom, CancelToken};
use gpui_kit::gpui::{App, Context, Window};
use std::path::PathBuf;

impl RustRestoreApp {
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
}
