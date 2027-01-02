mod backup;
mod lock;
mod preflight;
mod restore;
mod verify;
mod workers;

#[cfg(test)]
mod tests;

pub use backup::run_backup_sync;
#[cfg(test)]
pub use lock::{BackupLockGuard, BACKUP_LOCK_FILE};
#[cfg(test)]
pub use preflight::required_backup_free_bytes;
pub use preflight::{
    required_restore_temp_bytes, running_restore_processes, scan_appdata_choices,
    ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES, MIN_BACKUP_FREE_BYTES,
};
pub use restore::{spawn_restore_worker, spawn_snapshot_crypto_worker};
pub use verify::{estimate_backup_dry_run, verify_snapshot_dir};
pub use workers::{
    spawn_appdata_scan_worker, spawn_backup_scan_worker, spawn_backup_worker,
    spawn_delete_snapshot_worker, spawn_dry_run_worker, spawn_schedule_disable_worker,
    spawn_schedule_save_worker, spawn_schedule_status_worker, spawn_snapshots_worker,
    spawn_tools_status_worker, spawn_verify_snapshot_worker, VerifySnapshotRequest,
};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::discovery::SnapshotInfo;
use crate::fs_ops::{format_bytes, CopyStats};
use crate::i18n::{builtin_item_texts, fmt_copy_summary, fmt_restore_warning_text, tr, Lang, K};
use crate::targets::{
    BackupItem, EntryKind, ItemOutcome, ManifestEntry, OutcomeStatus, ProbedItem, MANIFEST_FILE,
};
use crate::win::{AppPackage, CancelToken};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerOutcome {
    Success,
    Warning,
    Error,
    Cancelled,
}

pub enum WorkerEvent {
    Log(String),
    Progress(usize, usize, String),
    Finished {
        was_backup: bool,
        outcome: WorkerOutcome,
        title: String,
        message: String,
    },
    UpdateCheckFinished(Result<crate::updater::CheckOutcome, String>),
    UpdateReadyToRestart {
        version: String,
    },
    UpdateFailed(String),
    BackupScanReady {
        probed: Vec<ProbedItem>,
        expandable: Vec<bool>,
    },
    SnapshotsReady {
        root: PathBuf,
        snaps: Vec<SnapshotInfo>,
        free_bytes: Option<u64>,
    },
    AppDataReady {
        choices: Vec<AppDataChoice>,
        open_picker: bool,
    },
    ScheduleStatusReady(String),
    ScheduleSaveFinished(Result<(String, PathBuf, PathBuf), String>),
    ScheduleDisableFinished(Result<(), String>),
    SnapshotDeleteFinished(Result<PathBuf, String>),
    ToolsStatusReady(bool, bool, bool),
    DryRunReady(Result<String, String>),
    VerifyReady(Result<String, String>),
}

#[derive(Clone)]
pub struct AppDataChoice {
    pub scope_roaming: bool,
    pub folder: String,
    pub badge: String,
    pub checked: bool,
    pub bytes: u64,
}

impl AppDataChoice {
    pub fn label(&self) -> String {
        let scope = if self.scope_roaming {
            "Roaming"
        } else {
            "Local"
        };
        format!("{}\\{}", scope, self.folder)
    }
}

#[derive(Clone)]
pub struct CustomChoice {
    pub path: PathBuf,
    pub badge: String,
    pub checked: bool,
    pub bytes: u64,
}

#[derive(Clone, Default)]
pub struct BackupOptions {
    pub incremental: bool,
    pub mirror: bool,
    pub password: Option<String>,
    pub builtin_subkeys: HashMap<String, HashSet<String>>,
    pub appdata_subkeys: HashMap<String, HashSet<String>>,
    pub custom_subkeys: HashMap<PathBuf, HashSet<String>>,
    pub lang: Lang,
    pub cancel: Option<CancelToken>,
    pub allow_downgrade_encrypted: bool,
}

#[derive(Clone, Default)]
pub struct RestoreOptions {
    pub password: Option<String>,
    pub selected_packages: Vec<AppPackage>,
    pub item_subkeys: HashMap<String, HashSet<String>>,
    pub lang: Lang,
    pub cancel: Option<CancelToken>,
    pub allow_low_temp_space: bool,
}

#[cfg(test)]
pub fn stats_to_outcome(verb: &str, stats: CopyStats) -> ItemOutcome {
    stats_to_outcome_lang(verb, stats, Lang::En)
}

pub fn stats_to_outcome_lang(verb: &str, stats: CopyStats, lang: Lang) -> ItemOutcome {
    if stats.cancelled {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }
    if stats.files == 0 && stats.unchanged == 0 && stats.errors.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNothingToCopy));
    }
    let (clean, msg) = fmt_copy_summary(
        lang,
        verb,
        stats.files,
        &format_bytes(stats.bytes),
        stats.unchanged,
        &stats.errors,
    );
    if clean {
        ItemOutcome::ok(msg)
    } else {
        ItemOutcome::warn(msg)
    }
}

pub fn status_tag(status: &OutcomeStatus) -> &'static str {
    match status {
        OutcomeStatus::Ok => "OK",
        OutcomeStatus::Skipped => "SKIP",
        OutcomeStatus::Warning => "WARN",
        OutcomeStatus::Error => "ERR",
    }
}

#[derive(Clone)]
pub struct BackupSelection {
    pub builtin: Vec<BackupItem>,
    pub appdata: Vec<AppDataChoice>,
    pub custom: Vec<CustomChoice>,
}

impl BackupSelection {
    pub fn total(&self) -> usize {
        self.builtin.len() + self.appdata.len() + self.custom.len()
    }
}

pub fn collect_backup_selection(
    probed: &[ProbedItem],
    backup_checked: &[bool],
    appdata_choices: &[AppDataChoice],
    custom_choices: &[CustomChoice],
) -> BackupSelection {
    BackupSelection {
        builtin: probed
            .iter()
            .enumerate()
            .filter(|(i, _)| backup_checked.get(*i).copied().unwrap_or(false))
            .map(|(_, p)| p.item.clone())
            .collect(),
        appdata: appdata_choices
            .iter()
            .filter(|c| c.checked)
            .cloned()
            .collect(),
        custom: custom_choices
            .iter()
            .filter(|c| c.checked)
            .cloned()
            .collect(),
    }
}

pub fn normalize_backup_target_root(mut root: PathBuf) -> PathBuf {
    // Avoid nesting a new Backup_* inside an existing snapshot when user browsed directly to one.
    if root.join(MANIFEST_FILE).is_file() {
        if let Some(parent) = root.parent() {
            root = parent.to_path_buf();
        }
    }
    root
}

pub fn collect_restore_entries(items: &[ManifestEntry], checked: &[bool]) -> Vec<ManifestEntry> {
    items
        .iter()
        .enumerate()
        .filter(|(i, _)| checked.get(*i).copied().unwrap_or(false))
        .map(|(_, e)| e.clone())
        .collect()
}

#[cfg(test)]
pub fn build_restore_warning(snap_name: &str, entries: &[ManifestEntry], is_admin: bool) -> String {
    build_restore_warning_lang(snap_name, entries, is_admin, Lang::En)
}

pub fn build_restore_warning_lang(
    snap_name: &str,
    entries: &[ManifestEntry],
    is_admin: bool,
    lang: Lang,
) -> String {
    let admin_items: Vec<&str> = entries
        .iter()
        .filter(|e| e.needs_admin && e.restorable)
        .map(|e| {
            if lang != Lang::En && e.kind == EntryKind::BuiltIn {
                builtin_item_texts(lang, &e.id)
                    .map(|t| t.short_name)
                    .unwrap_or(e.display.as_str())
            } else {
                e.display.as_str()
            }
        })
        .collect();
    fmt_restore_warning_text(lang, snap_name, entries.len(), &admin_items, is_admin)
}
