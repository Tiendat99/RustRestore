use std::path::PathBuf;
use std::thread;
use std::time::Instant;

use async_channel::Sender;

use super::backup::run_backup_sync;
use super::lock::BackupLockGuard;
use super::preflight::scan_appdata_choices_cancellable;
use super::verify::{estimate_backup_dry_run, verify_snapshot_dir};
use super::{BackupOptions, BackupSelection, WorkerEvent, WorkerOutcome};
use crate::cng::zeroize_string;
use crate::discovery::discover_snapshots;
use crate::fs_ops::format_bytes;
use crate::i18n::{
    fmt_log_backup_complete, fmt_log_backup_failed, fmt_msg_backup_failed, tr, Lang, K,
};
use crate::schedule::query_scheduled_task_status_lang;
use crate::targets::{build_builtin_items, has_expandable_subitems, probe_all_lang};
use crate::win::{disk_free_bytes, has_choco, has_scoop, has_winget, CancelToken};

pub fn spawn_backup_worker(
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    created_iso: String,
    selection: BackupSelection,
    mut opts: BackupOptions,
) {
    thread::spawn(move || {
        let lang = opts.lang;
        let res = run_backup_sync(
            &backup_dir,
            &created_iso,
            selection,
            &opts,
            |step, total, status| {
                let _ = tx.send_blocking(WorkerEvent::Progress(step, total, status.to_string()));
            },
            |line| {
                let _ = tx.send_blocking(WorkerEvent::Log(line.to_string()));
            },
        );
        match res {
            Ok((msg, sz)) => {
                let outcome = if msg.contains("\n\nWarnings/Errors:") {
                    WorkerOutcome::Warning
                } else {
                    WorkerOutcome::Success
                };
                let _ = tx.send_blocking(WorkerEvent::Log(fmt_log_backup_complete(
                    lang,
                    &format_bytes(sz),
                )));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: true,
                    outcome,
                    title: tr(lang, K::TitleBackupComplete).into(),
                    message: msg,
                });
            }
            Err(_) if opts.cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                let _ = tx.send_blocking(WorkerEvent::Log(format!(
                    "[WARN] {}",
                    tr(lang, K::TitleCancelled)
                )));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: true,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleCancelled).into(),
                    message: tr(lang, K::MsgOperationCancelled).into(),
                });
            }
            Err(e) => {
                let err_str = format!("{:#}", e);
                let _ = tx.send_blocking(WorkerEvent::Log(fmt_log_backup_failed(lang, &err_str)));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: true,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleBackupFailed).into(),
                    message: fmt_msg_backup_failed(lang, &err_str),
                });
            }
        }
        if let Some(ref mut pw) = opts.password {
            zeroize_string(pw);
        }
    });
}

pub fn spawn_backup_scan_worker(tx: Sender<WorkerEvent>, lang: Lang) {
    thread::spawn(move || {
        let probed = probe_all_lang(build_builtin_items(), lang);
        let expandable = probed.iter().map(has_expandable_subitems).collect();
        let _ = tx.send_blocking(WorkerEvent::BackupScanReady { probed, expandable });
    });
}

pub fn spawn_snapshots_worker(tx: Sender<WorkerEvent>, root: PathBuf) {
    thread::spawn(move || {
        let snaps = discover_snapshots(&root);
        let free_bytes = disk_free_bytes(&root);
        let _ = tx.send_blocking(WorkerEvent::SnapshotsReady {
            root,
            snaps,
            free_bytes,
        });
    });
}

pub fn spawn_appdata_scan_worker(
    tx: Sender<WorkerEvent>,
    open_picker: bool,
    cancel: Option<CancelToken>,
) {
    thread::spawn(move || {
        let choices = scan_appdata_choices_cancellable(cancel.as_ref());
        let _ = tx.send_blocking(WorkerEvent::AppDataReady {
            choices,
            open_picker,
        });
    });
}

pub fn spawn_schedule_status_worker(tx: Sender<WorkerEvent>, lang: Lang) {
    thread::spawn(move || {
        let status = query_scheduled_task_status_lang(lang);
        let _ = tx.send_blocking(WorkerEvent::ScheduleStatusReady(status));
    });
}

pub fn spawn_schedule_save_worker(
    tx: Sender<WorkerEvent>,
    exe_path: PathBuf,
    cfg_path: PathBuf,
    cfg: crate::schedule::AutoBackupConfig,
    lang: Lang,
) {
    thread::spawn(move || {
        let res = crate::schedule::register_scheduled_task_with_day_lang(
            &exe_path,
            &cfg_path,
            cfg.frequency,
            &cfg.weekly_day,
            &cfg.time_hhmm,
            lang,
        )
        .map(|msg| (msg, cfg.backup_root, cfg_path))
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(WorkerEvent::ScheduleSaveFinished(res));
    });
}

pub fn spawn_schedule_disable_worker(tx: Sender<WorkerEvent>) {
    thread::spawn(move || {
        let res = crate::schedule::unregister_scheduled_task().map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(WorkerEvent::ScheduleDisableFinished(res));
    });
}

pub fn spawn_delete_snapshot_worker(tx: Sender<WorkerEvent>, dir: PathBuf, lang: Lang) {
    thread::spawn(move || {
        let res = (|| {
            let _lock = BackupLockGuard::acquire_if_exists(&dir)?;
            crate::discovery::delete_snapshot_dir_lang(&dir, lang)?;
            Ok::<PathBuf, anyhow::Error>(dir)
        })()
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(WorkerEvent::SnapshotDeleteFinished(res));
    });
}

pub fn spawn_tools_status_worker(tx: Sender<WorkerEvent>) {
    thread::spawn(move || {
        let (wg, sc, ch) = (has_winget(), has_scoop(), has_choco());
        let _ = tx.send_blocking(WorkerEvent::ToolsStatusReady(wg, sc, ch));
    });
}

pub fn spawn_dry_run_worker(
    tx: Sender<WorkerEvent>,
    dest_dir: PathBuf,
    mode_desc: String,
    selection: BackupSelection,
    opts: BackupOptions,
) {
    thread::spawn(move || {
        let res = estimate_backup_dry_run(&dest_dir, &mode_desc, &selection, &opts)
            .map_err(|e| format!("{:#}", e));
        let _ = tx.send_blocking(WorkerEvent::DryRunReady(res));
    });
}

pub struct VerifySnapshotRequest {
    pub snap_dir: PathBuf,
    pub snap_name: String,
    pub password: Option<String>,
    pub encrypted: bool,
    pub lang: Lang,
    pub cancel: Option<CancelToken>,
}

pub fn spawn_verify_snapshot_worker(tx: Sender<WorkerEvent>, mut req: VerifySnapshotRequest) {
    thread::spawn(move || {
        let mut last_tick = Instant::now();
        let lang = req.lang;
        let res = verify_snapshot_dir(
            &req.snap_dir,
            &req.snap_name,
            req.password.as_deref(),
            req.encrypted,
            lang,
            req.cancel.as_ref(),
            |done, total| {
                if last_tick.elapsed().as_millis() >= 60 {
                    last_tick = Instant::now();
                    let scaled = if total > 0 {
                        ((done as u128 * 1000) / total as u128).min(1000) as usize
                    } else {
                        0
                    };
                    let _ = tx.send_blocking(WorkerEvent::Progress(
                        scaled,
                        1000,
                        format!(
                            "{} ({} / {})",
                            tr(lang, K::BtnVerifySnap),
                            format_bytes(done),
                            format_bytes(total)
                        ),
                    ));
                }
            },
        )
        .map_err(|e| format!("{:#}", e));
        if let Some(ref mut pw) = req.password {
            zeroize_string(pw);
        }
        let _ = tx.send_blocking(WorkerEvent::VerifyReady(res));
    });
}
