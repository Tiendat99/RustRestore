//! UI actions for Backup, Restore, Auto-Backup, Settings, Pickers, Updater, and WorkerEvent handling.

mod auto_backup;
mod backup;
mod dialogs;
mod restore;
mod updater;

use super::modals::{open_alert_dialog, open_confirm_dialog, open_text_viewer_dialog, DialogTone};
use super::state::RustRestoreApp;
use crate::discovery::clean_root_input;
use crate::i18n::{
    fmt_auto_scheduled_msg, fmt_log_deleted_snap, fmt_sched_ok_log, fmt_update_failed_msg,
    fmt_update_restarting_log, tr, Lang, K,
};
use crate::runner::{AppDataChoice, WorkerEvent, WorkerOutcome};
use crate::theme::apply_gpui_theme;
use crate::win::{atomic_write, to_wide, user_profile, CancelToken};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::gpui::{ClipboardItem, Context, SharedString, Window};
use std::collections::HashSet;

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
