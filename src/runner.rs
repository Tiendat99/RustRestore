use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::cng::zeroize_string;
use crate::crypto::{
    decrypt_snapshot_archive_filtered, encrypt_snapshot_dir_with_progress, verify_snapshot_archive,
    ENCRYPTED_ARCHIVE_FILE, PBKDF2_ITERATIONS,
};
use crate::discovery::{
    discover_snapshots, is_cloud_synced_path, is_same_drive_as_os, save_manifest, SnapshotInfo,
};
use crate::fs_ops::{
    copy_path_with_options_excluding_root, copy_selected_entries_with_options, dir_size,
    dir_size_and_count, format_bytes, is_reparse_point, is_same_or_inside, probe_path,
    probe_path_excluding_root, CopyMode, CopyOptions, CopyStats, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    builtin_item_texts, fmt_backup_finished_msg, fmt_copy_summary, fmt_dry_run_report,
    fmt_log_backup_complete, fmt_log_backup_failed, fmt_log_decrypt_failed,
    fmt_log_decrypted_files, fmt_log_encrypted_files, fmt_msg_backup_failed,
    fmt_msg_decrypt_failed, fmt_prog_applying, fmt_prog_backing_up, fmt_prog_copying,
    fmt_restore_warning_text, fmt_snap_crypto_log, fmt_snap_crypto_progress,
    fmt_snap_encrypted_msg, fmt_snap_unlocked_msg, fmt_summary_created, fmt_summary_dest,
    fmt_summary_machine, fmt_summary_mode, fmt_verify_snap_ok, tr, Lang, K,
};
use crate::schedule::query_scheduled_task_status_lang;
use crate::targets::{
    build_builtin_items, exclude_rel_set, execute_backup_with_ctx,
    execute_dynamic_restore_with_ctx, execute_restore_with_ctx, find_steam_dir,
    has_expandable_subitems, probe_all_lang, BackupExecCtx, BackupItem, EntryKind, ItemOutcome,
    ItemStrategy, Manifest, ManifestEntry, OutcomeStatus, ProbedItem, MANIFEST_FILE,
};
use crate::win::{
    appdata_local, appdata_roaming, atomic_write, disk_free_bytes, find_running_processes,
    has_choco, has_scoop, has_winget, hosts_file_path, read_text_no_bom, safe_file_stem,
    unique_temp_path, validate_manifest_subdir, AppPackage, CancelToken, TempDirGuard,
};

pub const WM_APP_WORKER: u32 = WM_APP + 1;

const LOCAL_APPDATA_SYSTEM_SKIP: &[&str] = &[
    "microsoft",
    "packages",
    "temp",
    "d3dscache",
    "connecteddevicesplatform",
    "publishers",
    "elevateddiagnostics",
    "peerdistrepub",
    "virtualstore",
    "programs",
    "squirreltemp",
    "crashdumps",
];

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

pub const ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES: u64 = 128 * 1024 * 1024;
pub const MIN_BACKUP_FREE_BYTES: u64 = 64 * 1024 * 1024;
pub const BACKUP_LOCK_FILE: &str = ".rr.lock";
const STALE_LOCK_AGE_SECS: u64 = 24 * 60 * 60;

pub fn required_restore_temp_bytes(archive_bytes: u64) -> u64 {
    archive_bytes.saturating_add(ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES)
}

/// Minimum free space required on the backup destination drive for a given estimated size.
/// Plaintext backups require 1.05x headroom; encrypted backups require 2.0x because
/// `snapshot.rrbak` is staged or rewritten alongside plaintext/previous data.
/// Always enforces at least `MIN_BACKUP_FREE_BYTES` (64 MB) when the estimate is tiny or zero.
pub fn required_backup_free_bytes(estimated_bytes: u64, encrypted: bool) -> u64 {
    let scaled = if encrypted {
        estimated_bytes.saturating_mul(2)
    } else {
        estimated_bytes.saturating_add(estimated_bytes / 20)
    };
    scaled.max(MIN_BACKUP_FREE_BYTES)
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

/// RAII lockfile guard (`.rr.lock`) preventing concurrent backup, restore, crypto, or delete
/// operations on the same snapshot directory across GUI and `--auto-backup` instances.
pub struct BackupLockGuard {
    path: PathBuf,
}

fn current_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_lock_field(content: &str, key: &str) -> Option<u64> {
    content.lines().find_map(|line| {
        line.trim()
            .strip_prefix(key)
            .and_then(|rest| rest.trim().parse::<u64>().ok())
    })
}

fn is_lock_stale(lock_path: &Path, now_secs: u64) -> bool {
    if let Ok(content) = fs::read_to_string(lock_path) {
        if let Some(ts) = parse_lock_field(&content, "ts=") {
            return now_secs.saturating_sub(ts) >= STALE_LOCK_AGE_SECS;
        }
    }
    fs::metadata(lock_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mt| mt.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|d| now_secs.saturating_sub(d.as_secs()) >= STALE_LOCK_AGE_SECS)
}

fn try_create_lock_file(lock_path: &Path, now_secs: u64) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock_path)?;
    if let Err(e) =
        writeln!(file, "pid={}\nts={now_secs}", std::process::id()).and_then(|()| file.flush())
    {
        drop(file);
        let _ = fs::remove_file(lock_path);
        return Err(e);
    }
    Ok(())
}

impl BackupLockGuard {
    pub fn acquire(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        Self::acquire_inner(dir)
    }

    pub fn acquire_if_exists(dir: &Path) -> Result<Option<Self>> {
        if !dir.is_dir() {
            return Ok(None);
        }
        Self::acquire_inner(dir).map(Some)
    }

    fn acquire_inner(dir: &Path) -> Result<Self> {
        let lock_path = dir.join(BACKUP_LOCK_FILE);
        let now_secs = current_epoch_secs();
        match try_create_lock_file(&lock_path, now_secs) {
            Ok(()) => Ok(Self { path: lock_path }),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if is_lock_stale(&lock_path, now_secs) {
                    let _ = fs::remove_file(&lock_path);
                    try_create_lock_file(&lock_path, now_secs).with_context(|| {
                        format!("Failed to reclaim stale lockfile '{}'", lock_path.display())
                    })?;
                    return Ok(Self { path: lock_path });
                }
                let holder = fs::read_to_string(&lock_path)
                    .ok()
                    .and_then(|s| parse_lock_field(&s, "pid="))
                    .map_or_else(|| "unknown PID".to_string(), |p| format!("PID {p}"));
                bail!(
                    "Backup folder '{}' is locked by another running instance ({holder}). Wait for it to finish, or remove '{}' if no operation is active.",
                    dir.display(),
                    lock_path.display()
                );
            }
            Err(e) => Err(e)
                .with_context(|| format!("Failed to create lockfile '{}'", lock_path.display())),
        }
    }
}

impl Drop for BackupLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct InProgressMarker(PathBuf);
impl InProgressMarker {
    fn arm(dir: &Path) -> Self {
        let p = dir.join(".backup_in_progress");
        let _ = fs::write(&p, format!("pid={}\r\n", std::process::id()));
        Self(p)
    }

    fn commit(self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stable_path_hash(path: &Path) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let norm = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    fnv1a_step(&mut h, norm.as_bytes());
    h
}

fn post_worker_wakeup(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0);
    }
}

pub fn scan_appdata_choices() -> Vec<AppDataChoice> {
    scan_appdata_choices_cancellable(None)
}

pub fn scan_appdata_choices_cancellable(cancel: Option<&CancelToken>) -> Vec<AppDataChoice> {
    let mut choices = Vec::new();
    for (scope_roaming, base, skip) in [
        (true, appdata_roaming(), &["microsoft"][..]),
        (false, appdata_local(), LOCAL_APPDATA_SYSTEM_SKIP),
    ] {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            break;
        }
        if let Ok(entries) = fs::read_dir(&base) {
            for entry in entries.flatten() {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    break;
                }
                let p = entry.path();
                let Ok(meta) = fs::symlink_metadata(&p) else {
                    continue;
                };
                if is_reparse_point(&meta) || !meta.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if skip.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                    continue;
                }
                let probe = probe_path(&p, CACHE_DIR_EXCLUDES, 350);
                if probe.files > 0 || probe.truncated {
                    choices.push(AppDataChoice {
                        scope_roaming,
                        folder: name,
                        badge: probe.format_badge(),
                        checked: false,
                        bytes: probe.bytes,
                    });
                }
            }
        }
    }
    choices.sort_by(|a, b| {
        b.scope_roaming.cmp(&a.scope_roaming).then_with(|| {
            a.folder
                .to_ascii_lowercase()
                .cmp(&b.folder.to_ascii_lowercase())
        })
    });
    choices
}

fn sub_entry_names(set: &HashSet<String>) -> HashSet<String> {
    set.iter()
        .filter_map(|k| k.strip_prefix("entry::"))
        .map(str::to_string)
        .collect()
}

fn fnv1a_step(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x100000001b3);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(0x100000001b3);
}

fn dir_latest_mtime_secs(
    path: &Path,
    seen: &mut usize,
    max_entries: usize,
    best: &mut u64,
) -> bool {
    if *seen >= max_entries {
        return false;
    }
    *seen += 1;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if is_reparse_point(&meta) {
        return true;
    }
    if let Ok(mt) = meta.modified() {
        if let Ok(dur) = mt.duration_since(std::time::UNIX_EPOCH) {
            *best = (*best).max(dur.as_secs());
        }
    }
    if meta.is_dir() {
        let Ok(rd) = fs::read_dir(path) else {
            return false;
        };
        for ent in rd {
            let Ok(ent) = ent else {
                return false;
            };
            if !dir_latest_mtime_secs(&ent.path(), seen, max_entries, best) {
                return false;
            }
        }
    }
    true
}

fn feed_sorted_subkeys(h: &mut u64, set: Option<&HashSet<String>>) {
    let Some(s) = set else {
        fnv1a_step(h, b"NONE");
        return;
    };
    let mut sorted: Vec<&str> = s.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    fnv1a_step(h, &sorted.len().to_le_bytes());
    for item in sorted {
        fnv1a_step(h, item.as_bytes());
    }
}

fn compute_selection_fingerprint(
    builtin: &[BackupItem],
    appdata: &[AppDataChoice],
    custom: &[CustomChoice],
    opts: &BackupOptions,
) -> Option<String> {
    // Built-in items include registry, env vars, scheduled tasks, and package lists
    // whose state cannot be safely fingerprinted by directory metadata alone.
    if !builtin.is_empty() {
        return None;
    }
    let mut h = 0xcbf29ce484222325u64;
    fnv1a_step(&mut h, if opts.mirror { b"M1" } else { b"M0" });
    for app in appdata {
        let k = app.label();
        fnv1a_step(&mut h, k.as_bytes());
        feed_sorted_subkeys(&mut h, opts.appdata_subkeys.get(&k));
        let src = if app.scope_roaming {
            appdata_roaming().join(&app.folder)
        } else {
            appdata_local().join(&app.folder)
        };
        let pr = probe_path(&src, CACHE_DIR_EXCLUDES, 2500);
        if pr.truncated {
            return None;
        }
        let mut latest = 0u64;
        let mut seen = 0usize;
        if !dir_latest_mtime_secs(&src, &mut seen, 2500, &mut latest) {
            return None;
        }
        fnv1a_step(&mut h, &pr.files.to_le_bytes());
        fnv1a_step(&mut h, &pr.bytes.to_le_bytes());
        fnv1a_step(&mut h, &latest.to_le_bytes());
    }
    for cus in custom {
        fnv1a_step(&mut h, cus.path.to_string_lossy().as_bytes());
        feed_sorted_subkeys(&mut h, opts.custom_subkeys.get(&cus.path));
        let pr = probe_path(&cus.path, &[], 2500);
        if pr.truncated {
            return None;
        }
        let mut latest = 0u64;
        let mut seen = 0usize;
        if !dir_latest_mtime_secs(&cus.path, &mut seen, 2500, &mut latest) {
            return None;
        }
        fnv1a_step(&mut h, &pr.files.to_le_bytes());
        fnv1a_step(&mut h, &pr.bytes.to_le_bytes());
        fnv1a_step(&mut h, &latest.to_le_bytes());
    }
    Some(format!("{h:016x}"))
}

fn check_cancelled(cancel: Option<&CancelToken>, lang: Lang) -> Result<()> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        bail!("{}", tr(lang, K::MsgOperationCancelled));
    }
    Ok(())
}

fn normalize_abs_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    let stripped = s
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| s.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or(s);
    stripped.trim_end_matches('\\').to_ascii_lowercase()
}

fn relative_exclude_key(src: &Path, target: &Path) -> Option<String> {
    if !is_same_or_inside(target, src) || is_same_or_inside(src, target) {
        return None;
    }
    let src_norm = normalize_abs_key(src);
    let tgt_norm = normalize_abs_key(target);
    let rel = tgt_norm.strip_prefix(&src_norm)?.strip_prefix('\\')?;
    if rel.is_empty() {
        return None;
    }
    Some(rel.replace('\\', "/"))
}

fn self_exclude_for_source<'a>(src: &Path, backup_dir: &'a Path) -> Option<&'a Path> {
    if !is_same_or_inside(backup_dir, src) || is_same_or_inside(src, backup_dir) {
        return None;
    }
    if let Some(parent) = backup_dir.parent() {
        if is_same_or_inside(parent, src) && !is_same_or_inside(src, parent) {
            let parent_is_backup_root = parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("backup"));
            if parent_is_backup_root {
                return Some(parent);
            }
        }
    }
    Some(backup_dir)
}

fn collect_source_folders(
    builtin: &[BackupItem],
    appdata: &[AppDataChoice],
    custom: &[CustomChoice],
) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    for item in builtin {
        match &item.strategy {
            ItemStrategy::FolderPairs { pairs, .. } => {
                for (_, p) in pairs {
                    sources.push(p.clone());
                }
            }
            ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                sources.push(user_data_dir.clone());
            }
            ItemStrategy::GeckoBrowser { root_dir, .. } => {
                sources.push(root_dir.clone());
            }
            ItemStrategy::SteamConfig => {
                if let Some(steam) = find_steam_dir() {
                    sources.push(steam.join("config"));
                    sources.push(steam.join("userdata"));
                }
            }
            ItemStrategy::CodeEditor { user_dir, .. } => {
                sources.push(user_dir.clone());
            }
            ItemStrategy::UserFonts => {
                sources.push(
                    appdata_local()
                        .join("Microsoft")
                        .join("Windows")
                        .join("Fonts"),
                );
            }
            _ => {}
        }
    }
    for ap in appdata {
        let base = if ap.scope_roaming {
            appdata_roaming()
        } else {
            appdata_local()
        };
        sources.push(base.join(&ap.folder));
    }
    for cu in custom {
        sources.push(cu.path.clone());
    }
    sources
}

fn check_self_backup_guard(
    backup_dir: &Path,
    builtin: &[BackupItem],
    appdata: &[AppDataChoice],
    custom: &[CustomChoice],
    mut on_log: impl FnMut(&str),
) -> Result<()> {
    let mut warned = HashSet::new();
    for src in collect_source_folders(builtin, appdata, custom) {
        if is_same_or_inside(&src, backup_dir) {
            bail!(
                "Backup folder '{}' overlaps selected source folder '{}'. Choose a backup destination outside your source folders.",
                backup_dir.display(),
                src.display()
            );
        }
        if let Some(excl) = self_exclude_for_source(&src, backup_dir) {
            let key = (normalize_abs_key(&src), normalize_abs_key(excl));
            if warned.insert(key) {
                on_log(&format!(
                    "[WARN] Backup folder '{}' is inside selected source '{}'; excluding '{}' to prevent recursive self-backup.",
                    backup_dir.display(),
                    src.display(),
                    excl.display()
                ));
            }
        }
    }
    Ok(())
}

fn builtin_subkeys_with_self_excludes(
    item: &BackupItem,
    base_sub: Option<&HashSet<String>>,
    backup_dir: &Path,
) -> Option<HashSet<String>> {
    let ItemStrategy::FolderPairs { pairs, .. } = &item.strategy else {
        return None;
    };
    let mut extras = Vec::new();
    for (sub, src) in pairs {
        if let Some(rel) =
            self_exclude_for_source(src, backup_dir).and_then(|ex| relative_exclude_key(src, ex))
        {
            if sub.is_empty() {
                extras.push(format!("exclude::{rel}"));
            } else {
                extras.push(format!("exclude::{sub}/{rel}"));
            }
        }
    }
    if extras.is_empty() {
        return None;
    }
    let mut merged = base_sub.cloned().unwrap_or_default();
    let is_single_root = pairs.len() == 1 && pairs[0].0.is_empty();
    if base_sub.is_none() && !is_single_root {
        // Multi-pair FolderPairs checks `subkey_allowed("pair::<sub>")`; preserve all pairs when
        // transitioning from `None` (all allowed) to `Some(set)` solely to carry `exclude::` keys.
        for (sub, _) in pairs {
            merged.insert(format!("pair::{sub}"));
        }
    }
    for ex in extras {
        merged.insert(ex);
    }
    Some(merged)
}

/// Core synchronous backup execution shared by GUI worker and headless `--auto-backup`.
pub fn run_backup_sync(
    backup_dir: &Path,
    created_iso: &str,
    selection: BackupSelection,
    opts: &BackupOptions,
    mut on_progress: impl FnMut(usize, usize, &str),
    mut on_log: impl FnMut(&str),
) -> Result<(String, u64)> {
    let lang = opts.lang;
    let cancel = opts.cancel.as_ref();
    check_cancelled(cancel, lang)?;

    let total = selection.total();
    let BackupSelection {
        builtin: picked_builtin,
        appdata: picked_appdata,
        custom: picked_custom,
    } = selection;

    check_self_backup_guard(
        backup_dir,
        &picked_builtin,
        &picked_appdata,
        &picked_custom,
        &mut on_log,
    )?;

    fs::create_dir_all(backup_dir)?;
    let _backup_lock = BackupLockGuard::acquire(backup_dir)?;

    let is_enc = opts.password.is_some();
    if is_same_drive_as_os(backup_dir) {
        on_log(&format!(
            "[WARN] Backup destination '{}' is on the Windows OS drive. Formatting or reinstalling Windows on this drive will erase your backups — prefer a separate drive (e.g. D:\\).",
            backup_dir.display()
        ));
    }
    if is_cloud_synced_path(backup_dir) {
        if is_enc {
            on_log(&format!(
                "[WARN] Backup destination '{}' is inside a cloud-synced folder. Cloud placeholders may be skipped and large archives can exhaust cloud quota.",
                backup_dir.display()
            ));
        } else {
            on_log(&format!(
                "[WARN] Backup destination '{}' is inside a cloud-synced folder with encryption OFF! Unencrypted secrets (SSH keys, configs, WiFi keys) may sync to the cloud.",
                backup_dir.display()
            ));
        }
    }

    let estimated_bytes = estimate_selection_bytes(
        &picked_builtin,
        &picked_appdata,
        &picked_custom,
        backup_dir,
        cancel,
    );
    let required_free = required_backup_free_bytes(estimated_bytes, is_enc);
    if let Some(free) = disk_free_bytes(backup_dir) {
        if free < required_free {
            let msg = format!(
                "{} ({} free < {} required for ~{} estimated{})",
                tr(lang, K::TitleLowDiskSpace),
                format_bytes(free),
                format_bytes(required_free),
                format_bytes(estimated_bytes),
                if is_enc {
                    ", encrypted 2.0x"
                } else {
                    ", 1.05x"
                }
            );
            on_log(&format!("[ERR] {msg}"));
            bail!("{msg}");
        } else if free < required_free.saturating_add(required_free / 10) {
            on_log(&format!(
                "[WARN] Tight disk space on '{}': {} free (estimated need {}).",
                backup_dir.display(),
                format_bytes(free),
                format_bytes(required_free)
            ));
        }
    }

    let curr_fp =
        compute_selection_fingerprint(&picked_builtin, &picked_appdata, &picked_custom, opts);

    let rrbak = backup_dir.join(ENCRYPTED_ARCHIVE_FILE);
    let mpath = backup_dir.join(MANIFEST_FILE);

    // Smart Incremental + Encrypted fast-path & staging workspace.
    // Never write `.backup_in_progress` or delete prior `snapshot.rrbak` before auth/decrypt succeeds!
    let mut staging_guard: Option<TempDirGuard> = None;
    let work_dir: PathBuf;
    let copy_mode: CopyMode;
    let mut remove_rrbak_after_plain_save = false;
    let marker: InProgressMarker;
    if opts.incremental && opts.password.is_some() && rrbak.is_file() && mpath.is_file() {
        let pw = opts.password.as_deref().unwrap_or_default();
        let prev_fp_matches = read_text_no_bom(&mpath)
            .ok()
            .and_then(|raw| serde_json::from_str::<Manifest>(&raw).ok())
            .is_some_and(|prev_m| {
                prev_m.encrypted
                    && prev_m
                        .fingerprint
                        .as_deref()
                        .zip(curr_fp.as_deref())
                        .is_some_and(|(prev_fp, new_fp)| prev_fp == new_fp)
            });

        if prev_fp_matches {
            verify_snapshot_archive(&rrbak, pw, cancel, |_, _| {})
                .context("Failed to verify existing incremental archive before updating")?;
            let sz = fs::metadata(&rrbak).map(|m| m.len()).unwrap_or(0);
            on_progress(total.max(1), total.max(1), tr(lang, K::ProgDone));
            on_log("[OK] Source fingerprint unchanged (encrypted snapshot kept).");
            let msg = fmt_backup_finished_msg(
                lang,
                &backup_dir.display().to_string(),
                &format_bytes(sz),
                true,
            );
            return Ok((msg, sz));
        }

        let st_dir = backup_dir.join(".inc_staging");
        let _ = fs::remove_dir_all(&st_dir);
        fs::create_dir_all(&st_dir)?;
        let st_cleanup = TempDirGuard(st_dir.clone());
        decrypt_snapshot_archive_filtered(&rrbak, &st_dir, pw, None, cancel, |_, _| {})
            .context("Failed to decrypt existing incremental snapshot for update")?;
        staging_guard = Some(st_cleanup);
        marker = InProgressMarker::arm(backup_dir);
        work_dir = st_dir;
        copy_mode = CopyMode::Incremental;
    } else {
        if opts.password.is_none() && rrbak.exists() {
            if !opts.allow_downgrade_encrypted {
                bail!(
                    "Refusing to overwrite encrypted snapshot '{}' with an unencrypted backup. Enable encryption or explicitly allow downgrade.",
                    backup_dir.display()
                );
            }
            remove_rrbak_after_plain_save = true;
        }
        marker = InProgressMarker::arm(backup_dir);
        work_dir = backup_dir.to_path_buf();
        copy_mode = if opts.incremental && opts.password.is_none() {
            CopyMode::Incremental
        } else {
            CopyMode::Full
        };
    }

    let mirror_active = opts.mirror && copy_mode == CopyMode::Incremental;
    let mut warn_or_err_items = 0usize;

    let mut manifest_items = Vec::new();
    let mut summary_lines = vec![
        fmt_summary_created(lang, created_iso),
        fmt_summary_mode(
            lang,
            copy_mode == CopyMode::Incremental,
            opts.password.is_some(),
        ),
        fmt_summary_machine(
            lang,
            &env::var("COMPUTERNAME").unwrap_or_default(),
            &env::var("USERNAME").unwrap_or_default(),
        ),
        fmt_summary_dest(lang, &backup_dir.display().to_string()),
        String::new(),
        tr(lang, K::SummaryDpapi1).into(),
        tr(lang, K::SummaryDpapi2).into(),
        String::new(),
    ];

    let start_instant = Instant::now();
    let mut cum_bytes = 0u64;
    let mut cum_files = 0usize;
    let mut last_emit = Instant::now();
    let mut step = 0usize;

    for item in picked_builtin {
        check_cancelled(cancel, lang)?;
        step += 1;
        let base_prog = fmt_prog_backing_up(lang, &item.display);
        on_progress(step, total, &base_prog);

        let item_dest = work_dir.join(&item.subdir);
        let _ = fs::create_dir_all(&item_dest);
        let base_sub = opts.builtin_subkeys.get(&item.id);
        let merged_sub = builtin_subkeys_with_self_excludes(&item, base_sub, backup_dir);
        let sub = merged_sub.as_ref().or(base_sub);
        let ctx = BackupExecCtx {
            mode: copy_mode,
            mirror: mirror_active,
            subkeys: sub,
            lang,
            cancel,
        };
        let mut item_last_files = 0usize;
        let mut item_last_bytes = 0u64;
        let outcome = execute_backup_with_ctx(&item, &item_dest, &ctx, &mut |st| {
            let df = st.files.saturating_sub(item_last_files);
            let db = st.bytes.saturating_sub(item_last_bytes);
            item_last_files = st.files;
            item_last_bytes = st.bytes;
            cum_files += df;
            cum_bytes += db;
            if last_emit.elapsed().as_millis() >= 150 {
                last_emit = Instant::now();
                let secs = start_instant.elapsed().as_secs_f64().max(0.05);
                let mb_s = (cum_bytes as f64 / (1024.0 * 1024.0)) / secs;
                on_progress(
                    step,
                    total,
                    &format!(
                        "{base_prog} ({cum_files} files, {} · {mb_s:.1} MB/s)",
                        format_bytes(cum_bytes)
                    ),
                );
            }
        });
        check_cancelled(cancel, lang)?;
        if matches!(
            outcome.status,
            OutcomeStatus::Warning | OutcomeStatus::Error
        ) {
            warn_or_err_items += 1;
        }
        let line = format!(
            "[{}] {}: {}",
            status_tag(&outcome.status),
            item.display,
            outcome.message
        );
        on_log(&line);
        summary_lines.push(line);

        if !matches!(outcome.status, OutcomeStatus::Skipped) {
            manifest_items.push(ManifestEntry {
                id: item.id,
                display: item.display,
                category: item.category,
                subdir: item.subdir,
                restorable: item.restorable,
                restore_note: item.restore_note,
                kind: EntryKind::BuiltIn,
                target_name: None,
                original_path: None,
                needs_admin: item.needs_admin_restore,
            });
        } else {
            let _ = fs::remove_dir(&item_dest);
        }
    }

    for app in picked_appdata {
        check_cancelled(cancel, lang)?;
        step += 1;
        let scope_label = if app.scope_roaming {
            "Roaming"
        } else {
            "Local"
        };
        let label = format!("AppData| {}\\{}", scope_label, app.folder);
        let base_prog = fmt_prog_copying(lang, &label);
        on_progress(step, total, &base_prog);

        let src = if app.scope_roaming {
            appdata_roaming().join(&app.folder)
        } else {
            appdata_local().join(&app.folder)
        };
        let prefix = if app.scope_roaming {
            "AppData_Roaming"
        } else {
            "AppData_Local"
        };
        let subdir = format!(r"{}\{}", prefix, app.folder);
        let dst = work_dir.join(&subdir);
        let app_key = app.label();
        let mut item_last_files = 0usize;
        let mut item_last_bytes = 0u64;
        let mut on_cb = |st: &CopyStats| {
            cum_files += st.files.saturating_sub(item_last_files);
            cum_bytes += st.bytes.saturating_sub(item_last_bytes);
            item_last_files = st.files;
            item_last_bytes = st.bytes;
            if last_emit.elapsed().as_millis() >= 150 {
                last_emit = Instant::now();
                let secs = start_instant.elapsed().as_secs_f64().max(0.05);
                let mb_s = (cum_bytes as f64 / (1024.0 * 1024.0)) / secs;
                on_progress(
                    step,
                    total,
                    &format!(
                        "{base_prog} ({cum_files} files, {} · {mb_s:.1} MB/s)",
                        format_bytes(cum_bytes)
                    ),
                );
            }
        };
        let excl_root = self_exclude_for_source(&src, backup_dir);
        let stats = match opts.appdata_subkeys.get(&app_key) {
            Some(set) => {
                let names = sub_entry_names(set);
                let mut excl_rels = exclude_rel_set(Some(set));
                if let Some(rel) = excl_root.and_then(|ex| relative_exclude_key(&src, ex)) {
                    excl_rels.insert(rel);
                }
                let copy_opts = CopyOptions {
                    exclude_dirs: CACHE_DIR_EXCLUDES,
                    exclude_exts: &["log", "tmp"],
                    exclude_rel_paths: &excl_rels,
                    rel_prefix: "",
                    mode: copy_mode,
                    mirror: mirror_active,
                    cancel,
                };
                if names.is_empty() {
                    copy_path_with_options_excluding_root(
                        &src, &dst, excl_root, &copy_opts, &mut on_cb,
                    )
                } else {
                    copy_selected_entries_with_options(&src, &dst, &names, &copy_opts, &mut on_cb)
                }
            }
            None => {
                let mut excl_rels = HashSet::new();
                if let Some(rel) = excl_root.and_then(|ex| relative_exclude_key(&src, ex)) {
                    excl_rels.insert(rel);
                }
                let copy_opts = CopyOptions {
                    exclude_dirs: CACHE_DIR_EXCLUDES,
                    exclude_exts: &["log", "tmp"],
                    exclude_rel_paths: &excl_rels,
                    rel_prefix: "",
                    mode: copy_mode,
                    mirror: mirror_active,
                    cancel,
                };
                copy_path_with_options_excluding_root(&src, &dst, excl_root, &copy_opts, &mut on_cb)
            }
        };
        if stats.cancelled {
            check_cancelled(cancel, lang)?;
        }
        let outcome = stats_to_outcome_lang(tr(lang, K::VerbCopied), stats, lang);
        if matches!(
            outcome.status,
            OutcomeStatus::Warning | OutcomeStatus::Error
        ) {
            warn_or_err_items += 1;
        }
        let line = format!(
            "[{}] {}: {}",
            status_tag(&outcome.status),
            label,
            outcome.message
        );
        on_log(&line);
        summary_lines.push(line);

        if !matches!(outcome.status, OutcomeStatus::Skipped) {
            manifest_items.push(ManifestEntry {
                id: format!("appdata::{}::{}", scope_label, app.folder),
                display: label,
                category: "AppData".into(),
                subdir,
                restorable: true,
                restore_note: format!("copy to AppData\\{}", scope_label),
                kind: if app.scope_roaming {
                    EntryKind::AppDataRoaming
                } else {
                    EntryKind::AppDataLocal
                },
                target_name: Some(app.folder),
                original_path: None,
                needs_admin: false,
            });
        }
    }

    for custom in picked_custom {
        check_cancelled(cancel, lang)?;
        step += 1;
        let name = custom
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("item")
            .to_string();
        let label = format!("Custom | {}", custom.path.display());
        let base_prog = fmt_prog_copying(lang, &label);
        on_progress(step, total, &base_prog);

        let path_hash = stable_path_hash(&custom.path);
        let subdir = format!(r"Custom\{}_{:08x}", safe_file_stem(&name), path_hash as u32);
        let dst = work_dir.join(&subdir);
        let mut item_last_files = 0usize;
        let mut item_last_bytes = 0u64;
        let mut on_cb = |st: &CopyStats| {
            cum_files += st.files.saturating_sub(item_last_files);
            cum_bytes += st.bytes.saturating_sub(item_last_bytes);
            item_last_files = st.files;
            item_last_bytes = st.bytes;
            if last_emit.elapsed().as_millis() >= 150 {
                last_emit = Instant::now();
                let secs = start_instant.elapsed().as_secs_f64().max(0.05);
                let mb_s = (cum_bytes as f64 / (1024.0 * 1024.0)) / secs;
                on_progress(
                    step,
                    total,
                    &format!(
                        "{base_prog} ({cum_files} files, {} · {mb_s:.1} MB/s)",
                        format_bytes(cum_bytes)
                    ),
                );
            }
        };
        let excl_root = self_exclude_for_source(&custom.path, backup_dir);
        let stats = match opts.custom_subkeys.get(&custom.path) {
            Some(set) if custom.path.is_dir() => {
                let names = sub_entry_names(set);
                let mut excl_rels = exclude_rel_set(Some(set));
                if let Some(rel) = excl_root.and_then(|ex| relative_exclude_key(&custom.path, ex)) {
                    excl_rels.insert(rel);
                }
                let copy_opts = CopyOptions {
                    exclude_dirs: &[],
                    exclude_exts: &[],
                    exclude_rel_paths: &excl_rels,
                    rel_prefix: "",
                    mode: copy_mode,
                    mirror: mirror_active,
                    cancel,
                };
                if names.is_empty() {
                    copy_path_with_options_excluding_root(
                        &custom.path,
                        &dst,
                        excl_root,
                        &copy_opts,
                        &mut on_cb,
                    )
                } else {
                    copy_selected_entries_with_options(
                        &custom.path,
                        &dst,
                        &names,
                        &copy_opts,
                        &mut on_cb,
                    )
                }
            }
            _ => {
                let mut excl_rels = HashSet::new();
                if let Some(rel) = excl_root.and_then(|ex| relative_exclude_key(&custom.path, ex)) {
                    excl_rels.insert(rel);
                }
                let copy_opts = CopyOptions {
                    exclude_dirs: &[],
                    exclude_exts: &[],
                    exclude_rel_paths: &excl_rels,
                    rel_prefix: "",
                    mode: copy_mode,
                    mirror: mirror_active,
                    cancel,
                };
                copy_path_with_options_excluding_root(
                    &custom.path,
                    &dst,
                    excl_root,
                    &copy_opts,
                    &mut on_cb,
                )
            }
        };
        if stats.cancelled {
            check_cancelled(cancel, lang)?;
        }
        let outcome = stats_to_outcome_lang(tr(lang, K::VerbCopied), stats, lang);
        if matches!(
            outcome.status,
            OutcomeStatus::Warning | OutcomeStatus::Error
        ) {
            warn_or_err_items += 1;
        }
        let line = format!(
            "[{}] {}: {}",
            status_tag(&outcome.status),
            label,
            outcome.message
        );
        on_log(&line);
        summary_lines.push(line);

        if !matches!(outcome.status, OutcomeStatus::Skipped) {
            manifest_items.push(ManifestEntry {
                id: format!("custom::{:08x}", path_hash as u32),
                display: label,
                category: "Custom".into(),
                subdir,
                restorable: true,
                restore_note: "restore to original path".into(),
                kind: EntryKind::CustomPath,
                target_name: Some(name),
                original_path: Some(custom.path.to_string_lossy().to_string()),
                needs_admin: false,
            });
        }
    }

    check_cancelled(cancel, lang)?;

    let mut manifest = Manifest {
        schema_version: 2,
        created_at: created_iso.to_string(),
        hostname: env::var("COMPUTERNAME").unwrap_or_default(),
        username: env::var("USERNAME").unwrap_or_default(),
        encrypted: false,
        total_bytes: None,
        file_count: None,
        fingerprint: curr_fp,
        items: manifest_items,
    };
    let _ = atomic_write(
        &backup_dir.join("BACKUP_SUMMARY.txt"),
        summary_lines.join("\r\n").as_bytes(),
    );

    if let Some(pw) = &opts.password {
        on_progress(total, total, tr(lang, K::ProgCompressing));
        on_log(tr(lang, K::LogCompressing));
        let estats = encrypt_snapshot_dir_with_progress(
            &work_dir,
            pw,
            PBKDF2_ITERATIONS,
            cancel,
            |done, raw_tot| {
                let pct_steps = total.max(1);
                if raw_tot > 0 {
                    let scaled = ((done as u128 * pct_steps as u128) / raw_tot as u128) as usize;
                    on_progress(
                        scaled.min(pct_steps),
                        pct_steps,
                        tr(lang, K::ProgCompressing),
                    );
                }
            },
        )?;
        let prev_rrbak = backup_dir.join("snapshot.rrbak.prev");
        let mut had_prev = false;
        if staging_guard.is_some() {
            let staged_rrbak = work_dir.join(ENCRYPTED_ARCHIVE_FILE);
            let _ = fs::remove_file(&prev_rrbak);
            had_prev = if rrbak.exists() {
                fs::rename(&rrbak, &prev_rrbak).context("stage prior snapshot.rrbak")?;
                true
            } else {
                false
            };
            if let Err(e) = fs::rename(&staged_rrbak, &rrbak) {
                if had_prev {
                    let _ = fs::rename(&prev_rrbak, &rrbak);
                }
                return Err(e).context("promote updated snapshot.rrbak");
            }
            drop(staging_guard.take());
        }
        manifest.encrypted = true;
        manifest.file_count = Some(estats.files);
        manifest.total_bytes = Some(
            fs::metadata(&rrbak)
                .map(|m| m.len())
                .unwrap_or(estats.archive_bytes),
        );
        if let Err(e) = save_manifest(backup_dir, &manifest) {
            if had_prev {
                let _ = fs::rename(&prev_rrbak, &rrbak);
            }
            return Err(e);
        }
        if had_prev {
            let _ = fs::remove_file(&prev_rrbak);
        }
        on_log(&fmt_log_encrypted_files(
            lang,
            estats.files,
            &format_bytes(estats.raw_bytes),
            &format_bytes(estats.archive_bytes),
        ));
    } else {
        let (sz_all, cnt_all) = dir_size_and_count(backup_dir);
        manifest.total_bytes = Some(sz_all);
        manifest.file_count = Some(cnt_all);
        save_manifest(backup_dir, &manifest)?;
        if remove_rrbak_after_plain_save && rrbak.exists() {
            let _ = fs::remove_file(&rrbak);
            let (sz_clean, cnt_clean) = dir_size_and_count(backup_dir);
            manifest.total_bytes = Some(sz_clean);
            manifest.file_count = Some(cnt_clean);
            save_manifest(backup_dir, &manifest)?;
        }
    }

    marker.commit();
    let sz = manifest.total_bytes.unwrap_or_else(|| dir_size(backup_dir));
    let mut msg = fmt_backup_finished_msg(
        lang,
        &backup_dir.display().to_string(),
        &format_bytes(sz),
        opts.password.is_some(),
    );
    if warn_or_err_items > 0 {
        msg.push_str(&format!(
            "\n\nWarnings/Errors: {warn_or_err_items} item(s). See Activity Log for details."
        ));
    }
    Ok((msg, sz))
}

pub fn spawn_backup_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    created_iso: String,
    selection: BackupSelection,
    mut opts: BackupOptions,
) {
    thread::spawn(move || {
        let lang = opts.lang;
        let post = || post_worker_wakeup(hwnd_raw);
        let res = run_backup_sync(
            &backup_dir,
            &created_iso,
            selection,
            &opts,
            |step, total, status| {
                let _ = tx.send(WorkerEvent::Progress(step, total, status.to_string()));
                post();
            },
            |line| {
                let _ = tx.send(WorkerEvent::Log(line.to_string()));
                post();
            },
        );
        match res {
            Ok((msg, sz)) => {
                let outcome = if msg.contains("\n\nWarnings/Errors:") {
                    WorkerOutcome::Warning
                } else {
                    WorkerOutcome::Success
                };
                let _ = tx.send(WorkerEvent::Log(fmt_log_backup_complete(
                    lang,
                    &format_bytes(sz),
                )));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: true,
                    outcome,
                    title: tr(lang, K::TitleBackupComplete).into(),
                    message: msg,
                });
            }
            Err(_) if opts.cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                let _ = tx.send(WorkerEvent::Log(format!(
                    "[WARN] {}",
                    tr(lang, K::TitleCancelled)
                )));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: true,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleCancelled).into(),
                    message: tr(lang, K::MsgOperationCancelled).into(),
                });
            }
            Err(e) => {
                let err_str = format!("{:#}", e);
                let _ = tx.send(WorkerEvent::Log(fmt_log_backup_failed(lang, &err_str)));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: true,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleBackupFailed).into(),
                    message: fmt_msg_backup_failed(lang, &err_str),
                });
            }
        }
        post();
        if let Some(ref mut pw) = opts.password {
            zeroize_string(pw);
        }
    });
}

pub fn spawn_restore_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    old_username: String,
    entries: Vec<ManifestEntry>,
    mut opts: RestoreOptions,
) {
    let total = entries.len();
    thread::spawn(move || {
        let lang = opts.lang;
        let post = || post_worker_wakeup(hwnd_raw);
        let builtins = build_builtin_items();
        let mut pw_opt = opts.password.take();
        let _backup_lock = match BackupLockGuard::acquire_if_exists(&backup_dir) {
            Ok(guard) => guard,
            Err(e) => {
                if let Some(ref mut pw) = pw_opt {
                    zeroize_string(pw);
                }
                let err_str = format!("{e:#}");
                let _ = tx.send(WorkerEvent::Log(format!("[ERR] {err_str}")));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleSnapOpFailed).into(),
                    message: err_str,
                });
                post();
                return;
            }
        };
        let selected_subdirs: Vec<String> = entries
            .iter()
            .filter_map(|e| validate_manifest_subdir(&e.subdir).ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        let cancel = opts.cancel.clone();

        let _temp_guard: Option<TempDirGuard>;
        let source_root = if backup_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
            let rrbak_path = backup_dir.join(ENCRYPTED_ARCHIVE_FILE);
            let rrbak_size = fs::metadata(&rrbak_path).map(|m| m.len()).unwrap_or(0);
            let required_tmp = required_restore_temp_bytes(rrbak_size);
            if !opts.allow_low_temp_space {
                if let Some(free_tmp) = disk_free_bytes(&env::temp_dir()) {
                    if rrbak_size > 0 && free_tmp < required_tmp {
                        if let Some(ref mut pw) = pw_opt {
                            zeroize_string(pw);
                        }
                        let _ = tx.send(WorkerEvent::Log(format!(
                            "[ERR] {}",
                            tr(lang, K::MsgTempLowSpace)
                        )));
                        let _ = tx.send(WorkerEvent::Finished {
                            was_backup: false,
                            outcome: WorkerOutcome::Error,
                            title: tr(lang, K::TitleLowDiskSpace).into(),
                            message: tr(lang, K::MsgTempLowSpace).into(),
                        });
                        post();
                        return;
                    }
                }
            }
            let Some(mut pw) = pw_opt.take() else {
                let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogPwMissing).into()));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleRestoreCancelled).into(),
                    message: tr(lang, K::MsgPwRequiredDecrypt).into(),
                });
                post();
                return;
            };
            let _ = tx.send(WorkerEvent::Progress(
                0,
                total.max(1),
                tr(lang, K::ProgDecrypting).into(),
            ));
            let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogDecrypting).into()));
            post();

            let temp_dir = unique_temp_path("rust_restore_dec");
            _temp_guard = Some(TempDirGuard(temp_dir.clone()));
            let dec_res = decrypt_snapshot_archive_filtered(
                &rrbak_path,
                &temp_dir,
                &pw,
                Some(&selected_subdirs),
                cancel.as_ref(),
                |done, tot| {
                    if tot > 0 {
                        let step = ((done as u128 * total.max(1) as u128) / tot as u128) as usize;
                        let _ = tx.send(WorkerEvent::Progress(
                            step.min(total.max(1)),
                            total.max(1),
                            format!("{} ({})", tr(lang, K::ProgDecrypting), format_bytes(done)),
                        ));
                        post();
                    }
                },
            );
            zeroize_string(&mut pw);
            match dec_res {
                Ok(st) => {
                    let _ = tx.send(WorkerEvent::Log(fmt_log_decrypted_files(
                        lang,
                        st.files,
                        &format_bytes(st.raw_bytes),
                    )));
                    post();
                    temp_dir
                }
                Err(_) if cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                    let _ = tx.send(WorkerEvent::Finished {
                        was_backup: false,
                        outcome: WorkerOutcome::Cancelled,
                        title: tr(lang, K::TitleCancelled).into(),
                        message: tr(lang, K::MsgOperationCancelled).into(),
                    });
                    post();
                    return;
                }
                Err(e) => {
                    let err_str = format!("{:#}", e);
                    let _ = tx.send(WorkerEvent::Log(fmt_log_decrypt_failed(lang, &err_str)));
                    let _ = tx.send(WorkerEvent::Finished {
                        was_backup: false,
                        outcome: WorkerOutcome::Error,
                        title: tr(lang, K::TitleDecryptionFailed).into(),
                        message: fmt_msg_decrypt_failed(lang, &err_str),
                    });
                    post();
                    return;
                }
            }
        } else {
            if let Some(ref mut pw) = pw_opt {
                zeroize_string(pw);
            }
            _temp_guard = None;
            backup_dir
        };

        let mut was_cancelled = false;
        let mut warn_or_err_items = 0usize;
        for (idx, entry) in entries.into_iter().enumerate() {
            if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                was_cancelled = true;
                break;
            }
            let step = idx + 1;
            let _ = tx.send(WorkerEvent::Progress(
                step,
                total,
                fmt_prog_applying(lang, &entry.display),
            ));
            post();

            let Ok(safe_subdir) = validate_manifest_subdir(&entry.subdir) else {
                let _ = tx.send(WorkerEvent::Log(format!(
                    "[ERR] {}: invalid manifest subdir ({})",
                    entry.display, entry.subdir
                )));
                post();
                continue;
            };
            let src = source_root.join(&safe_subdir);
            let mut log_fn = |msg: &str| {
                let _ = tx.send(WorkerEvent::Log(msg.to_string()));
                post();
            };
            let sub = opts.item_subkeys.get(&entry.id);

            let outcome = match entry.kind {
                EntryKind::BuiltIn => {
                    if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                        execute_restore_with_ctx(
                            def,
                            &src,
                            &opts.selected_packages,
                            sub,
                            lang,
                            cancel.as_ref(),
                            &mut log_fn,
                        )
                    } else {
                        ItemOutcome::err(tr(lang, K::OutUnexpectedBuiltin))
                    }
                }
                EntryKind::AppDataRoaming | EntryKind::AppDataLocal | EntryKind::CustomPath => {
                    execute_dynamic_restore_with_ctx(
                        &entry,
                        &src,
                        &old_username,
                        sub,
                        lang,
                        cancel.as_ref(),
                    )
                }
            };

            if matches!(
                outcome.status,
                OutcomeStatus::Warning | OutcomeStatus::Error
            ) {
                warn_or_err_items += 1;
            }
            let _ = tx.send(WorkerEvent::Log(format!(
                "[{}] {}: {}",
                status_tag(&outcome.status),
                entry.display,
                outcome.message
            )));
            post();
            if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                was_cancelled = true;
                break;
            }
        }

        if was_cancelled {
            let _ = tx.send(WorkerEvent::Log(format!(
                "[WARN] {}",
                tr(lang, K::TitleCancelled)
            )));
            let _ = tx.send(WorkerEvent::Finished {
                was_backup: false,
                outcome: WorkerOutcome::Cancelled,
                title: tr(lang, K::TitleCancelled).into(),
                message: tr(lang, K::MsgOperationCancelled).into(),
            });
        } else {
            let outcome = if warn_or_err_items > 0 {
                WorkerOutcome::Warning
            } else {
                WorkerOutcome::Success
            };
            let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogRestoreFinished).into()));
            let mut done_msg = tr(lang, K::MsgRestoreComplete).to_string();
            if warn_or_err_items > 0 {
                done_msg.push_str(&format!("\n\nWarnings/Errors: {warn_or_err_items} item(s). See Activity Log for details."));
            }
            let _ = tx.send(WorkerEvent::Finished {
                was_backup: false,
                outcome,
                title: tr(lang, K::TitleRestoreComplete).into(),
                message: done_msg,
            });
        }
        post();
    });
}

/// Encrypt or decrypt an existing snapshot directory in the background.
pub fn spawn_snapshot_crypto_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    snapshot_dir: PathBuf,
    mut password: String,
    encrypt: bool,
    lang: Lang,
    cancel: Option<CancelToken>,
) {
    thread::spawn(move || {
        let post = || post_worker_wakeup(hwnd_raw);
        let _ = tx.send(WorkerEvent::Progress(
            0,
            1,
            fmt_snap_crypto_progress(lang, encrypt),
        ));
        let _ = tx.send(WorkerEvent::Log(fmt_snap_crypto_log(
            lang,
            encrypt,
            &snapshot_dir.display().to_string(),
        )));
        post();

        let res: Result<String> = (|| {
            let _lock = BackupLockGuard::acquire_if_exists(&snapshot_dir)?;
            let mpath = snapshot_dir.join(MANIFEST_FILE);
            let content = read_text_no_bom(&mpath)?;
            let mut manifest: Manifest = serde_json::from_str(&content)?;
            if encrypt {
                if snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
                    bail!("{}", tr(lang, K::ErrSnapAlreadyEncrypted));
                }
                let st = encrypt_snapshot_dir_with_progress(
                    &snapshot_dir,
                    &password,
                    PBKDF2_ITERATIONS,
                    cancel.as_ref(),
                    |_, _| {},
                )?;
                manifest.schema_version = 2;
                manifest.encrypted = true;
                manifest.file_count = Some(st.files);
                manifest.total_bytes = Some(
                    fs::metadata(snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE))
                        .map(|m| m.len())
                        .unwrap_or(st.archive_bytes),
                );
                save_manifest(&snapshot_dir, &manifest)?;
                Ok(fmt_snap_encrypted_msg(
                    lang,
                    st.files,
                    &format_bytes(st.raw_bytes),
                    &format_bytes(st.archive_bytes),
                ))
            } else {
                let rrbak = snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE);
                if !rrbak.is_file() {
                    bail!("{}", tr(lang, K::ErrSnapNoArchive));
                }
                let st_dir = snapshot_dir.join(".unlock_staging");
                let _ = fs::remove_dir_all(&st_dir);
                fs::create_dir_all(&st_dir)?;
                let _st_guard = TempDirGuard(st_dir.clone());
                let st = decrypt_snapshot_archive_filtered(
                    &rrbak,
                    &st_dir,
                    &password,
                    None,
                    cancel.as_ref(),
                    |_, _| {},
                )?;
                // All chunks verified & extracted cleanly; promote entries into snapshot_dir.
                for ent in fs::read_dir(&st_dir)? {
                    let ent = ent?;
                    let dst = snapshot_dir.join(ent.file_name());
                    if dst.exists() {
                        if dst.is_dir() {
                            fs::remove_dir_all(&dst)?;
                        } else {
                            fs::remove_file(&dst)?;
                        }
                    }
                    fs::rename(ent.path(), &dst).with_context(|| {
                        format!("Failed to promote unlocked entry {}", dst.display())
                    })?;
                }
                drop(_st_guard);
                fs::remove_file(&rrbak).map_err(|e| {
                    anyhow::anyhow!(
                        "Decrypted snapshot files, but failed to remove {}: {e}",
                        rrbak.display()
                    )
                })?;
                let (sz_all, cnt_all) = dir_size_and_count(&snapshot_dir);
                manifest.encrypted = false;
                manifest.total_bytes = Some(sz_all);
                manifest.file_count = Some(cnt_all.max(st.files));
                save_manifest(&snapshot_dir, &manifest)?;
                Ok(fmt_snap_unlocked_msg(
                    lang,
                    st.files,
                    &format_bytes(st.raw_bytes),
                ))
            }
        })();
        zeroize_string(&mut password);

        match res {
            Ok(msg) => {
                let _ = tx.send(WorkerEvent::Progress(1, 1, tr(lang, K::ProgDone).into()));
                let _ = tx.send(WorkerEvent::Log(format!("[OK] {msg}")));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Success,
                    title: if encrypt {
                        tr(lang, K::TitleSnapEncrypted).into()
                    } else {
                        tr(lang, K::TitleSnapUnlocked).into()
                    },
                    message: msg,
                });
            }
            Err(_) if cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                let _ = tx.send(WorkerEvent::Log(format!(
                    "[WARN] {}",
                    tr(lang, K::TitleCancelled)
                )));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleCancelled).into(),
                    message: tr(lang, K::MsgOperationCancelled).into(),
                });
            }
            Err(e) => {
                let _ = tx.send(WorkerEvent::Log(format!("[ERR] {:#}", e)));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleSnapOpFailed).into(),
                    message: format!("{:#}", e),
                });
            }
        }
        post();
    });
}

/// Detect running processes whose data may conflict with selected restore targets (in <1ms).
pub fn running_restore_processes(entries: &[ManifestEntry]) -> Vec<String> {
    let mut watch = Vec::new();
    for entry in entries {
        let exe = match entry.id.as_str() {
            "chrome" => Some("chrome.exe"),
            "edge" => Some("msedge.exe"),
            "brave" => Some("brave.exe"),
            "coccoc" => Some("browser.exe"),
            "firefox" => Some("firefox.exe"),
            "opera" => Some("opera.exe"),
            "vivaldi" => Some("vivaldi.exe"),
            "zen" => Some("zen.exe"),
            "steam" => Some("steam.exe"),
            "vscode" => Some("Code.exe"),
            "cursor" => Some("Cursor.exe"),
            _ => None,
        };
        if let Some(e) = exe {
            if !watch.contains(&e) {
                watch.push(e);
            }
        }
    }
    find_running_processes(&watch)
}

pub fn spawn_backup_scan_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>, lang: Lang) {
    thread::spawn(move || {
        let probed = probe_all_lang(build_builtin_items(), lang);
        let expandable = probed.iter().map(has_expandable_subitems).collect();
        let _ = tx.send(WorkerEvent::BackupScanReady { probed, expandable });
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_snapshots_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>, root: PathBuf) {
    thread::spawn(move || {
        let snaps = discover_snapshots(&root);
        let free_bytes = disk_free_bytes(&root);
        let _ = tx.send(WorkerEvent::SnapshotsReady {
            root,
            snaps,
            free_bytes,
        });
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_appdata_scan_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    open_picker: bool,
    cancel: Option<CancelToken>,
) {
    thread::spawn(move || {
        let choices = scan_appdata_choices_cancellable(cancel.as_ref());
        let _ = tx.send(WorkerEvent::AppDataReady {
            choices,
            open_picker,
        });
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_schedule_status_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>, lang: Lang) {
    thread::spawn(move || {
        let status = query_scheduled_task_status_lang(lang);
        let _ = tx.send(WorkerEvent::ScheduleStatusReady(status));
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_schedule_save_worker(
    hwnd_raw: isize,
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
        let _ = tx.send(WorkerEvent::ScheduleSaveFinished(res));
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_schedule_disable_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>) {
    thread::spawn(move || {
        let res = crate::schedule::unregister_scheduled_task().map_err(|e| format!("{e:#}"));
        let _ = tx.send(WorkerEvent::ScheduleDisableFinished(res));
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_delete_snapshot_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    dir: PathBuf,
    lang: Lang,
) {
    thread::spawn(move || {
        let res = (|| {
            let _lock = BackupLockGuard::acquire_if_exists(&dir)?;
            crate::discovery::delete_snapshot_dir_lang(&dir, lang)?;
            Ok::<PathBuf, anyhow::Error>(dir)
        })()
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send(WorkerEvent::SnapshotDeleteFinished(res));
        post_worker_wakeup(hwnd_raw);
    });
}

pub fn spawn_tools_status_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>) {
    thread::spawn(move || {
        let (wg, sc, ch) = (has_winget(), has_scoop(), has_choco());
        let _ = tx.send(WorkerEvent::ToolsStatusReady(wg, sc, ch));
        post_worker_wakeup(hwnd_raw);
    });
}

fn probe_builtin_item(item: &BackupItem, probe_cap: usize, exclude_dest: &Path) -> (usize, u64) {
    let mut item_files = 0usize;
    let mut item_bytes = 0u64;
    let excl = if matches!(
        item.strategy,
        ItemStrategy::FolderPairs {
            exclude_caches: true,
            ..
        } | ItemStrategy::ChromiumBrowser { .. }
            | ItemStrategy::GeckoBrowser { .. }
            | ItemStrategy::SteamConfig
            | ItemStrategy::CodeEditor { .. }
    ) {
        CACHE_DIR_EXCLUDES
    } else {
        &[]
    };
    match &item.strategy {
        ItemStrategy::FolderPairs { pairs, .. } => {
            for (_, p) in pairs {
                if p.exists() {
                    let excl_root = self_exclude_for_source(p, exclude_dest);
                    let pr = probe_path_excluding_root(p, excl, probe_cap, excl_root);
                    item_files += pr.files;
                    item_bytes += pr.bytes;
                }
            }
        }
        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            if user_data_dir.exists() {
                let excl_root = self_exclude_for_source(user_data_dir, exclude_dest);
                let pr = probe_path_excluding_root(user_data_dir, excl, probe_cap, excl_root);
                item_files += pr.files;
                item_bytes += pr.bytes;
            }
        }
        ItemStrategy::GeckoBrowser { root_dir, .. } => {
            if root_dir.exists() {
                let excl_root = self_exclude_for_source(root_dir, exclude_dest);
                let pr = probe_path_excluding_root(root_dir, excl, probe_cap, excl_root);
                item_files += pr.files;
                item_bytes += pr.bytes;
            }
        }
        ItemStrategy::SteamConfig => {
            if let Some(p) = find_steam_dir() {
                for sub in ["config", "userdata"] {
                    let sd = p.join(sub);
                    if sd.exists() {
                        let excl_root = self_exclude_for_source(&sd, exclude_dest);
                        let pr = probe_path_excluding_root(&sd, excl, probe_cap, excl_root);
                        item_files += pr.files;
                        item_bytes += pr.bytes;
                    }
                }
            }
        }
        ItemStrategy::CodeEditor { user_dir, .. } => {
            for sub in ["settings.json", "keybindings.json", "snippets", "profiles"] {
                let sp = user_dir.join(sub);
                if sp.exists() {
                    let excl_root = self_exclude_for_source(&sp, exclude_dest);
                    let pr = probe_path_excluding_root(&sp, &[], probe_cap, excl_root);
                    item_files += pr.files;
                    item_bytes += pr.bytes;
                }
            }
        }
        ItemStrategy::UserFonts => {
            let p = appdata_local()
                .join("Microsoft")
                .join("Windows")
                .join("Fonts");
            if p.exists() {
                let excl_root = self_exclude_for_source(&p, exclude_dest);
                let pr = probe_path_excluding_root(&p, excl, probe_cap, excl_root);
                item_files += pr.files;
                item_bytes += pr.bytes;
            }
        }
        ItemStrategy::HostsFile => {
            let p = hosts_file_path();
            if let Ok(m) = fs::metadata(&p) {
                item_files += 1;
                item_bytes += m.len();
            }
        }
        _ => {
            item_files += 1;
        }
    }
    (item_files, item_bytes)
}

fn estimate_selection_bytes(
    builtin: &[BackupItem],
    appdata: &[AppDataChoice],
    custom: &[CustomChoice],
    exclude_dest: &Path,
    cancel: Option<&CancelToken>,
) -> u64 {
    const EST_PROBE_CAP: usize = 5_000;
    let mut total = 0u64;
    for item in builtin {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            break;
        }
        let (_, b) = probe_builtin_item(item, EST_PROBE_CAP, exclude_dest);
        total = total.saturating_add(b);
    }
    for ap in appdata {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            break;
        }
        if ap.bytes > 0 {
            total = total.saturating_add(ap.bytes);
        } else {
            let base = if ap.scope_roaming {
                appdata_roaming()
            } else {
                appdata_local()
            };
            let src = base.join(&ap.folder);
            let excl_root = self_exclude_for_source(&src, exclude_dest);
            let pr = probe_path_excluding_root(&src, CACHE_DIR_EXCLUDES, EST_PROBE_CAP, excl_root);
            total = total.saturating_add(pr.bytes);
        }
    }
    for cu in custom {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            break;
        }
        if cu.bytes > 0 {
            total = total.saturating_add(cu.bytes);
        } else {
            let excl_root = self_exclude_for_source(&cu.path, exclude_dest);
            let pr = probe_path_excluding_root(&cu.path, &[], EST_PROBE_CAP, excl_root);
            total = total.saturating_add(pr.bytes);
        }
    }
    total
}

/// Non-mutating backup size/file estimate and drive-space report for Dry Run / Preview.
pub fn estimate_backup_dry_run(
    dest_dir: &Path,
    mode_desc: &str,
    selection: &BackupSelection,
    opts: &BackupOptions,
) -> Result<String> {
    let lang = opts.lang;
    let total_sel = selection.builtin.len() + selection.appdata.len() + selection.custom.len();
    let mut est_files = 0usize;
    let mut est_bytes = 0u64;
    let mut breakdown = Vec::new();
    const PROBE_CAP: usize = 25_000;

    let mut warnings = Vec::new();
    check_self_backup_guard(
        dest_dir,
        &selection.builtin,
        &selection.appdata,
        &selection.custom,
        |w| warnings.push(w.to_string()),
    )?;

    for item in &selection.builtin {
        if opts.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            bail!("{}", tr(lang, K::MsgOperationCancelled));
        }
        let (item_files, item_bytes) = probe_builtin_item(item, PROBE_CAP, dest_dir);
        est_files += item_files;
        est_bytes += item_bytes;
        let name = builtin_item_texts(lang, &item.id)
            .map_or_else(|| item.display.clone(), |t| t.short_name.to_string());
        breakdown.push(format!(
            "  • {name:<34} {:>7} files   {:>10}",
            item_files,
            format_bytes(item_bytes)
        ));
    }

    for ap in &selection.appdata {
        if opts.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            bail!("{}", tr(lang, K::MsgOperationCancelled));
        }
        let base = if ap.scope_roaming {
            appdata_roaming()
        } else {
            appdata_local()
        };
        let p = base.join(&ap.folder);
        let excl_root = self_exclude_for_source(&p, dest_dir);
        let pr = probe_path_excluding_root(&p, CACHE_DIR_EXCLUDES, PROBE_CAP, excl_root);
        est_files += pr.files;
        est_bytes += pr.bytes;
        breakdown.push(format!(
            "  • AppData\\{:<26} {:>7} files   {:>10}",
            ap.folder,
            pr.files,
            format_bytes(pr.bytes)
        ));
    }

    for cu in &selection.custom {
        if opts.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            bail!("{}", tr(lang, K::MsgOperationCancelled));
        }
        let excl_root = self_exclude_for_source(&cu.path, dest_dir);
        let pr = probe_path_excluding_root(&cu.path, &[], PROBE_CAP, excl_root);
        est_files += pr.files;
        est_bytes += pr.bytes;
        breakdown.push(format!(
            "  • {:<34} {:>7} files   {:>10}",
            cu.path.display(),
            pr.files,
            format_bytes(pr.bytes)
        ));
    }
    if !warnings.is_empty() {
        breakdown.push(String::new());
        breakdown.extend(warnings);
    }

    let free_str = disk_free_bytes(dest_dir)
        .map(format_bytes)
        .unwrap_or_else(|| "?".into());
    let summary = fmt_dry_run_report(
        lang,
        &dest_dir.display().to_string(),
        mode_desc,
        total_sel,
        est_files,
        &format_bytes(est_bytes),
        &free_str,
    );
    Ok(format!(
        "{summary}\r\n\r\nBreakdown:\r\n{}",
        breakdown.join("\r\n")
    ))
}

/// Verify snapshot integrity (GCM auth tags for encrypted archives; completeness & subdirs for plaintext snapshots).
pub fn verify_snapshot_dir(
    snap_dir: &Path,
    snap_name: &str,
    password: Option<&str>,
    encrypted: bool,
    lang: Lang,
    cancel: Option<&CancelToken>,
    mut on_prog: impl FnMut(u64, u64),
) -> Result<String> {
    if snap_dir.join(".backup_in_progress").exists() {
        bail!("Snapshot has .backup_in_progress marker (incomplete transaction)");
    }
    if encrypted {
        let pw = password
            .filter(|s| !s.is_empty())
            .context("Password required to verify encrypted snapshot")?;
        let stats = verify_snapshot_archive(
            &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
            pw,
            cancel,
            &mut on_prog,
        )?;
        return Ok(fmt_verify_snap_ok(
            lang,
            snap_name,
            stats.files,
            &format_bytes(stats.raw_bytes),
        ));
    }

    let raw_manifest = read_text_no_bom(&snap_dir.join(MANIFEST_FILE))
        .context("Missing or unreadable backup_manifest.json")?;
    let manifest: Manifest =
        serde_json::from_str(&raw_manifest).context("Invalid JSON in backup_manifest.json")?;
    for entry in &manifest.items {
        let rel = validate_manifest_subdir(&entry.subdir)?;
        if !entry.subdir.is_empty() && !snap_dir.join(&rel).exists() {
            bail!(
                "Snapshot is missing payload directory '{}' for entry '{}'",
                entry.subdir,
                entry.display
            );
        }
    }
    let (bytes, files) = dir_size_and_count(snap_dir);
    Ok(fmt_verify_snap_ok(
        lang,
        snap_name,
        files,
        &format_bytes(bytes),
    ))
}

pub fn spawn_dry_run_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    dest_dir: PathBuf,
    mode_desc: String,
    selection: BackupSelection,
    opts: BackupOptions,
) {
    thread::spawn(move || {
        let res = estimate_backup_dry_run(&dest_dir, &mode_desc, &selection, &opts)
            .map_err(|e| format!("{:#}", e));
        let _ = tx.send(WorkerEvent::DryRunReady(res));
        post_worker_wakeup(hwnd_raw);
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

pub fn spawn_verify_snapshot_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    mut req: VerifySnapshotRequest,
) {
    thread::spawn(move || {
        let post = || post_worker_wakeup(hwnd_raw);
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
                    let _ = tx.send(WorkerEvent::Progress(
                        scaled,
                        1000,
                        format!(
                            "{} ({} / {})",
                            tr(lang, K::BtnVerifySnap),
                            format_bytes(done),
                            format_bytes(total)
                        ),
                    ));
                    post();
                }
            },
        )
        .map_err(|e| format!("{:#}", e));
        if let Some(ref mut pw) = req.password {
            zeroize_string(pw);
        }
        let _ = tx.send(WorkerEvent::VerifyReady(res));
        post();
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::decrypt_snapshot_archive;
    use crate::targets::ItemStrategy;
    use crate::theme::CellTone;

    fn sample_manifest_entry(id: &str, restorable: bool, needs_admin: bool) -> ManifestEntry {
        ManifestEntry {
            id: id.into(),
            display: format!("Cat | {}", id),
            category: "Cat".into(),
            subdir: id.into(),
            restorable,
            restore_note: "copy back".into(),
            kind: EntryKind::BuiltIn,
            target_name: None,
            original_path: None,
            needs_admin,
        }
    }

    #[test]
    fn safe_file_stem_replaces_all_windows_reserved_chars() {
        assert_eq!(
            safe_file_stem(r#"a\b/c:d*e?f"g<h>i|j.txt"#),
            "a_b_c_d_e_f_g_h_i_j.txt"
        );
        assert_eq!(safe_file_stem("normal-file_1.txt"), "normal-file_1.txt");
        assert_eq!(safe_file_stem("trailing... "), "trailing");
        assert_eq!(safe_file_stem("CON.txt"), "item");
    }

    #[test]
    fn status_tag_maps_all_outcome_variants() {
        assert_eq!(status_tag(&OutcomeStatus::Ok), "OK");
        assert_eq!(status_tag(&OutcomeStatus::Skipped), "SKIP");
        assert_eq!(status_tag(&OutcomeStatus::Warning), "WARN");
        assert_eq!(status_tag(&OutcomeStatus::Error), "ERR");
    }

    #[test]
    fn stats_to_outcome_handles_empty_clean_and_errors() {
        let skipped = stats_to_outcome("copied", CopyStats::default());
        assert!(matches!(skipped.status, OutcomeStatus::Skipped));

        let ok = stats_to_outcome(
            "copied",
            CopyStats {
                files: 3,
                bytes: 2048,
                ..Default::default()
            },
        );
        assert!(matches!(ok.status, OutcomeStatus::Ok));
        assert_eq!(ok.message, "copied (3 files, 2 KB)");

        let inc_ok = stats_to_outcome(
            "copied",
            CopyStats {
                unchanged: 4,
                ..Default::default()
            },
        );
        assert!(matches!(inc_ok.status, OutcomeStatus::Ok));
        assert_eq!(inc_ok.message, "copied (0 files, 0 B; 4 unchanged)");

        let warn = stats_to_outcome(
            "restored",
            CopyStats {
                files: 1,
                bytes: 512,
                errors: vec!["access denied".into(), "locked".into()],
                ..Default::default()
            },
        );
        assert!(matches!(warn.status, OutcomeStatus::Warning));
        assert_eq!(
            warn.message,
            "restored (1 file, 512 B) [2 errors, e.g. access denied]"
        );

        let warn_zero_files = stats_to_outcome(
            "copied",
            CopyStats {
                errors: vec!["not found".into()],
                ..Default::default()
            },
        );
        assert!(matches!(warn_zero_files.status, OutcomeStatus::Warning));
    }

    #[test]
    fn appdata_choice_label_formats_scope_and_folder() {
        let roaming = AppDataChoice {
            scope_roaming: true,
            folder: "Code".into(),
            badge: "1 files, 10 B".into(),
            checked: false,
            bytes: 10,
        };
        let local = AppDataChoice {
            scope_roaming: false,
            folder: "UniGetUI".into(),
            badge: "2 files, 20 B".into(),
            checked: true,
            bytes: 20,
        };
        assert_eq!(roaming.label(), r"Roaming\Code");
        assert_eq!(local.label(), r"Local\UniGetUI");
    }

    #[test]
    fn collect_backup_selection_filters_checked_items() {
        let mk_probed = |id: &str| ProbedItem {
            item: BackupItem {
                id: id.into(),
                display: id.into(),
                category: "Cat".into(),
                subdir: id.into(),
                default_on: true,
                restorable: true,
                restore_note: "copy".into(),
                needs_admin_restore: false,
                strategy: ItemStrategy::EnvVars,
            },
            status_badge: "ready".into(),
            suggested_on: true,
            found: true,
            badge_tone: CellTone::Green,
            est_bytes: 0,
        };

        let probed = vec![mk_probed("one"), mk_probed("two")];
        let appdata = vec![
            AppDataChoice {
                scope_roaming: true,
                folder: "Keep".into(),
                badge: "1 files, 1 B".into(),
                checked: true,
                bytes: 1,
            },
            AppDataChoice {
                scope_roaming: false,
                folder: "Skip".into(),
                badge: "1 files, 1 B".into(),
                checked: false,
                bytes: 1,
            },
        ];
        let custom = vec![
            CustomChoice {
                path: PathBuf::from(r"D:\Skip"),
                badge: "1 files, 1 B".into(),
                checked: false,
                bytes: 1,
            },
            CustomChoice {
                path: PathBuf::from(r"D:\Keep"),
                badge: "1 files, 1 B".into(),
                checked: true,
                bytes: 1,
            },
        ];

        let sel = collect_backup_selection(&probed, &[true], &appdata, &custom);
        assert_eq!(sel.builtin.len(), 1);
        assert_eq!(sel.builtin[0].id, "one");
        assert_eq!(sel.appdata.len(), 1);
        assert_eq!(sel.appdata[0].folder, "Keep");
        assert_eq!(sel.custom.len(), 1);
        assert_eq!(sel.custom[0].path, PathBuf::from(r"D:\Keep"));
        assert_eq!(sel.total(), 3);
    }

    #[test]
    fn normalize_backup_target_root_steps_up_when_manifest_exists() {
        let base = std::env::temp_dir().join(format!("runner_norm_root_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let snap = base.join("Backup_2026-11-26");
        let plain = base.join("PlainRoot");
        fs::create_dir_all(&snap).unwrap();
        fs::create_dir_all(&plain).unwrap();
        fs::write(snap.join(MANIFEST_FILE), "{}").unwrap();

        assert_eq!(normalize_backup_target_root(snap), base);
        assert_eq!(normalize_backup_target_root(plain.clone()), plain);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn collect_restore_entries_and_build_restore_warning_work_accurately() {
        let items = vec![
            sample_manifest_entry("hosts", true, true),
            sample_manifest_entry("scheduled_tasks", false, true),
            sample_manifest_entry("desktop", true, false),
        ];

        let selected = collect_restore_entries(&items, &[true, true]);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].id, "hosts");
        assert_eq!(selected[1].id, "scheduled_tasks");

        let non_admin_warn = build_restore_warning("Snap1", &selected, false);
        assert!(non_admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
        assert!(non_admin_warn.contains("NOTE: Not running as Administrator"));
        assert!(non_admin_warn.contains("Cat | hosts"));
        assert!(!non_admin_warn.contains("scheduled_tasks"));

        let admin_warn = build_restore_warning("Snap1", &selected, true);
        assert!(admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
        assert!(!admin_warn.contains("Not running as Administrator"));
    }

    #[test]
    fn e2e_encrypted_backup_discovery_decryption_and_selective_restore() {
        let base = std::env::temp_dir().join(format!("runner_e2e_enc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src_dir = base.join("src_tools");
        let root_dir = base.join("backup_root");
        let snap_dir = root_dir.join("Backup_2026-11-27_100000");
        fs::create_dir_all(src_dir.join("keep_sub")).unwrap();
        fs::write(src_dir.join("keep_sub").join("k.txt"), b"keep_val").unwrap();
        fs::write(src_dir.join("drop.txt"), b"drop_val").unwrap();

        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src_dir.clone(),
                badge: "2 files".into(),
                checked: true,
                bytes: 0,
            }],
        };
        let opts = BackupOptions {
            incremental: false,
            password: Some("Pass#1234".into()),
            ..Default::default()
        };
        run_backup_sync(
            &snap_dir,
            "2026-11-27T10:00:00",
            sel,
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();

        let snaps = crate::discovery::discover_snapshots(&root_dir);
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].encrypted);
        assert!(snaps[0].combo_label().starts_with("[LOCKED] "));
        assert!(!snap_dir.join("Custom").exists());
        assert!(snap_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file());

        // Decrypt and selectively restore only keep_sub into a fresh target
        let dec_dir = base.join("dec");
        decrypt_snapshot_archive(
            &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
            &dec_dir,
            "Pass#1234",
        )
        .unwrap();

        let mut entry = snaps[0].manifest.items[0].clone();
        let restored_target = base.join("restored_tools");
        entry.original_path = Some(restored_target.to_string_lossy().to_string());
        let subkeys = HashSet::from(["entry::keep_sub".to_string()]);
        let out = execute_dynamic_restore_with_ctx(
            &entry,
            &dec_dir.join(&entry.subdir),
            "",
            Some(&subkeys),
            Lang::En,
            None,
        );
        assert!(matches!(out.status, OutcomeStatus::Ok));
        assert_eq!(
            fs::read_to_string(restored_target.join("keep_sub").join("k.txt")).unwrap(),
            "keep_val"
        );
        assert!(!restored_target.join("drop.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn encrypted_backup_records_v2_stats_and_selective_decrypt_extracts_only_target() {
        let base = std::env::temp_dir().join(format!("runner_v2_sel_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src_a = base.join("Alpha");
        let src_b = base.join("Beta");
        fs::create_dir_all(&src_a).unwrap();
        fs::create_dir_all(&src_b).unwrap();
        fs::write(src_a.join("a.txt"), b"alpha_payload").unwrap();
        fs::write(src_b.join("b.txt"), b"beta_payload").unwrap();

        let snap_dir = base.join("Backup_2026-12-02_120000");
        let selection = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![
                CustomChoice {
                    path: src_a.clone(),
                    badge: String::new(),
                    checked: true,
                    bytes: 0,
                },
                CustomChoice {
                    path: src_b.clone(),
                    badge: String::new(),
                    checked: true,
                    bytes: 0,
                },
            ],
        };
        let opts = BackupOptions {
            incremental: false,
            password: Some("StrongPass!99".into()),
            ..Default::default()
        };
        run_backup_sync(
            &snap_dir,
            "2026-12-02T12:00:00",
            selection,
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();

        let snap = crate::discovery::discover_snapshots(&base)
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(snap.manifest.schema_version, 2);
        assert!(snap.manifest.encrypted);
        assert_eq!(snap.manifest.file_count, Some(2));
        assert!(snap.manifest.total_bytes.is_some());
        assert_eq!(snap.manifest.items.len(), 2);

        let dec_dir = base.join("dec_partial");
        let filter = vec![snap.manifest.items[0].subdir.clone()];
        let st = decrypt_snapshot_archive_filtered(
            &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
            &dec_dir,
            "StrongPass!99",
            Some(&filter),
            None,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(st.files, 1);
        assert!(dec_dir
            .join(&snap.manifest.items[0].subdir)
            .join("a.txt")
            .is_file());
        assert!(!dec_dir.join(&snap.manifest.items[1].subdir).exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn incremental_encrypted_backup_reuses_unchanged_and_updates_when_modified() {
        let base = std::env::temp_dir().join(format!("runner_inc_enc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("Docs");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"v1").unwrap();

        let snap_dir = base.join("Backup_Latest");
        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            }],
        };
        let opts = BackupOptions {
            incremental: true,
            mirror: true,
            password: Some("EncPass!42".into()),
            ..Default::default()
        };

        // Run 1: full initial encrypted archive
        run_backup_sync(
            &snap_dir,
            "2026-12-02T12:00:00",
            sel.clone(),
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();
        let m1 = read_text_no_bom(&snap_dir.join(MANIFEST_FILE)).unwrap();
        let parsed1: Manifest = serde_json::from_str(&m1).unwrap();
        let fp1 = parsed1.fingerprint.clone().expect("fingerprint saved");

        // Run 2: unchanged -> fast-path skips re-encryption and retains same created_at
        let mut logs2 = Vec::new();
        run_backup_sync(
            &snap_dir,
            "2026-12-02T12:01:00",
            sel.clone(),
            &opts,
            |_, _, _| {},
            |l| logs2.push(l.to_string()),
        )
        .unwrap();
        assert!(logs2.iter().any(|l| l.contains("fingerprint unchanged")));

        // Run 3: modify file -> staging incremental decrypt + re-encrypt succeeds cleanly
        fs::write(src.join("a.txt"), b"v2_modified_content").unwrap();
        run_backup_sync(
            &snap_dir,
            "2026-12-02T12:02:00",
            sel,
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();
        let m3 = read_text_no_bom(&snap_dir.join(MANIFEST_FILE)).unwrap();
        let parsed3: Manifest = serde_json::from_str(&m3).unwrap();
        assert_ne!(parsed3.fingerprint.as_deref(), Some(fp1.as_str()));

        let dec = base.join("dec_out");
        decrypt_snapshot_archive(&snap_dir.join(ENCRYPTED_ARCHIVE_FILE), &dec, "EncPass!42")
            .unwrap();
        let restored_file = dec.join(&parsed3.items[0].subdir).join("a.txt");
        assert_eq!(
            fs::read_to_string(restored_file).unwrap(),
            "v2_modified_content"
        );

        // Cancel test leaves .backup_in_progress marker
        let cancel_tok = CancelToken::new();
        cancel_tok.cancel();
        let c_dir = base.join("Backup_Cancelled");
        let sel2 = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src,
                badge: String::new(),
                checked: true,
                bytes: 0,
            }],
        };
        let opts_c = BackupOptions {
            cancel: Some(cancel_tok),
            ..Default::default()
        };
        let _ = fs::create_dir_all(&c_dir);
        let err = run_backup_sync(
            &c_dir,
            "2026-12-02T12:03:00",
            sel2,
            &opts_c,
            |_, _, _| {},
            |_| {},
        );
        assert!(err.is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn collect_backup_selection_and_restore_warning_cover_options() {
        let items = crate::targets::probe_all(build_builtin_items());
        let mut checked = vec![false; items.len()];
        checked[0] = true;
        let appdata = vec![
            AppDataChoice {
                scope_roaming: true,
                folder: "Alpha".into(),
                badge: "1 KB".into(),
                checked: true,
                bytes: 1024,
            },
            AppDataChoice {
                scope_roaming: false,
                folder: "Beta".into(),
                badge: "2 KB".into(),
                checked: false,
                bytes: 2048,
            },
        ];
        let custom = vec![CustomChoice {
            path: PathBuf::from(r"C:\MyDocs"),
            badge: "3 KB".into(),
            checked: true,
            bytes: 3072,
        }];
        let sel = collect_backup_selection(&items, &checked, &appdata, &custom);
        assert_eq!(sel.builtin.len(), 1);
        assert_eq!(sel.appdata.len(), 1);
        assert_eq!(sel.custom.len(), 1);
        assert_eq!(sel.total(), 3);

        let warn_enc = build_restore_warning_lang("SnapEnc", &[], true, Lang::En);
        assert!(warn_enc.contains("SnapEnc"));
        let warn_plain = build_restore_warning_lang("SnapPlain", &[], false, Lang::Ja);
        assert!(warn_plain.contains("SnapPlain"));
    }

    #[test]
    fn verify_snapshot_dir_checks_incomplete_missing_and_corrupt_manifests() {
        let base = std::env::temp_dir().join(format!("rr_run_ver_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap = base.join("Snap1");
        fs::create_dir_all(&snap).unwrap();

        assert!(
            verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err()
        );

        fs::write(snap.join(MANIFEST_FILE), b"{invalid json").unwrap();
        assert!(
            verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err()
        );

        let m = Manifest {
            created_at: "2026-12-03T10:00:00".into(),
            ..Default::default()
        };
        save_manifest(&snap, &m).unwrap();
        let ok =
            verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).unwrap();
        assert!(ok.contains("Snap1"));

        fs::write(snap.join(".backup_in_progress"), b"pid=1").unwrap();
        assert!(
            verify_snapshot_dir(&snap, "Snap1", None, false, Lang::En, None, |_, _| {}).is_err()
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn stats_to_outcome_lang_handles_cancelled_and_localized_modes() {
        let cancelled = stats_to_outcome_lang(
            "copied",
            CopyStats {
                cancelled: true,
                ..Default::default()
            },
            Lang::Vi,
        );
        assert!(matches!(cancelled.status, OutcomeStatus::Warning));
    }

    #[test]
    fn custom_subkeys_filter_nested_files_during_run_backup_sync() {
        let base = std::env::temp_dir().join(format!("rr_run_subk_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("my_custom");
        fs::create_dir_all(src.join("keep_dir")).unwrap();
        fs::create_dir_all(src.join("skip_dir")).unwrap();
        fs::write(src.join("keep_dir").join("ok.txt"), b"keep-me").unwrap();
        fs::write(src.join("skip_dir").join("no.txt"), b"skip-me").unwrap();

        let snap = base.join("SnapSub");
        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            }],
        };
        let mut custom_subkeys = HashMap::new();
        custom_subkeys.insert(src, HashSet::from(["entry::keep_dir".to_string()]));
        let opts = BackupOptions {
            custom_subkeys,
            ..Default::default()
        };
        run_backup_sync(
            &snap,
            "2026-12-03T10:30:00",
            sel,
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();

        let snaps = crate::discovery::discover_snapshots(&snap);
        let sub = snap.join(&snaps[0].manifest.items[0].subdir);
        assert!(sub.join("keep_dir").join("ok.txt").is_file());
        assert!(!sub.join("skip_dir").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn normalize_backup_root_preserves_regular_dir_and_collect_restore_filters() {
        let base = std::env::temp_dir().join(format!("rr_run_norm_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let normal = base.join("Backups");
        fs::create_dir_all(&normal).unwrap();
        assert_eq!(normalize_backup_target_root(normal.clone()), normal);

        let e1 = ManifestEntry {
            id: "a".into(),
            display: "A".into(),
            category: "Dev".into(),
            subdir: "Dev\\A".into(),
            restorable: true,
            restore_note: "copy".into(),
            kind: EntryKind::BuiltIn,
            target_name: None,
            original_path: None,
            needs_admin: false,
        };
        let mut e2 = e1.clone();
        e2.id = "b".into();
        let picked = collect_restore_entries(&[e1, e2], &[false, true]);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, "b");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn fingerprint_disabled_for_builtin_selections() {
        let builtins = build_builtin_items();
        let fp = compute_selection_fingerprint(&builtins[..1], &[], &[], &BackupOptions::default());
        assert!(fp.is_none());
    }

    #[test]
    fn refuses_silent_downgrade_of_encrypted_snapshot_unless_allowed() {
        let base = std::env::temp_dir().join(format!("rr_run_downgrade_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), b"secret").unwrap();
        let snap = base.join("Backup_Latest");
        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            }],
        };

        let enc_opts = BackupOptions {
            incremental: true,
            password: Some("StrongPass!1".into()),
            ..Default::default()
        };
        run_backup_sync(
            &snap,
            "2026-12-25T09:00:00",
            sel.clone(),
            &enc_opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();
        assert!(snap.join(ENCRYPTED_ARCHIVE_FILE).is_file());

        let plain_opts = BackupOptions {
            incremental: true,
            password: None,
            allow_downgrade_encrypted: false,
            ..Default::default()
        };
        assert!(run_backup_sync(
            &snap,
            "2026-12-25T09:01:00",
            sel.clone(),
            &plain_opts,
            |_, _, _| {},
            |_| {}
        )
        .is_err());
        assert!(snap.join(ENCRYPTED_ARCHIVE_FILE).is_file());

        let allow_opts = BackupOptions {
            incremental: true,
            password: None,
            allow_downgrade_encrypted: true,
            ..Default::default()
        };
        run_backup_sync(
            &snap,
            "2026-12-25T09:02:00",
            sel,
            &allow_opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();
        assert!(!snap.join(ENCRYPTED_ARCHIVE_FILE).exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dry_run_custom_path_matches_actual_backup_cache_inclusion() {
        let base = std::env::temp_dir().join(format!("rr_run_dry_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        fs::create_dir_all(src.join("Cache")).unwrap();
        fs::write(src.join("data.txt"), b"hello").unwrap();
        fs::write(src.join("Cache").join("junk.bin"), vec![1u8; 32]).unwrap();
        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src,
                badge: String::new(),
                checked: true,
                bytes: 0,
            }],
        };
        let report = estimate_backup_dry_run(
            &base.join("Never"),
            "Incremental",
            &sel,
            &BackupOptions::default(),
        )
        .unwrap();
        assert!(
            report.contains("2 files") || report.contains("Est. Files:    2"),
            "{report}"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn required_restore_temp_bytes_matches_shared_margin() {
        assert_eq!(
            required_restore_temp_bytes(500),
            500 + ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES
        );
    }

    #[test]
    fn required_backup_free_bytes_applies_floor_and_mode_margins() {
        assert_eq!(required_backup_free_bytes(0, false), MIN_BACKUP_FREE_BYTES);
        assert_eq!(required_backup_free_bytes(0, true), MIN_BACKUP_FREE_BYTES);
        assert_eq!(
            required_backup_free_bytes(1024, false),
            MIN_BACKUP_FREE_BYTES
        );
        assert_eq!(
            required_backup_free_bytes(1024, true),
            MIN_BACKUP_FREE_BYTES
        );

        let one_gib = 1024 * 1024 * 1024u64;
        assert_eq!(
            required_backup_free_bytes(one_gib, false),
            one_gib + one_gib / 20
        );
        assert_eq!(required_backup_free_bytes(one_gib, true), one_gib * 2);
        assert_eq!(required_backup_free_bytes(u64::MAX, false), u64::MAX);
        assert_eq!(required_backup_free_bytes(u64::MAX, true), u64::MAX);
    }

    #[test]
    fn backup_lock_guard_blocks_concurrent_and_cleans_up_on_drop() {
        let base = std::env::temp_dir().join(format!("rr_lock_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lock_file = base.join(BACKUP_LOCK_FILE);

        assert!(BackupLockGuard::acquire_if_exists(&base).unwrap().is_none());
        assert!(!base.exists());

        {
            let _guard = BackupLockGuard::acquire(&base).unwrap();
            assert!(lock_file.is_file());
            let content = fs::read_to_string(&lock_file).unwrap();
            assert!(content.contains(&format!("pid={}", std::process::id())));
            assert!(content.contains("ts="));

            let err = BackupLockGuard::acquire(&base)
                .err()
                .expect("second lock must fail");
            assert!(err.to_string().contains("locked"), "{err}");
        }

        assert!(!lock_file.exists());
        let _guard2 = BackupLockGuard::acquire(&base).unwrap();
        drop(_guard2);
        assert!(!lock_file.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn backup_lock_guard_reclaims_stale_lock_file() {
        let base = std::env::temp_dir().join(format!("rr_lock_stale_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let lock_file = base.join(BACKUP_LOCK_FILE);

        let old_ts = current_epoch_secs().saturating_sub(STALE_LOCK_AGE_SECS + 60);
        fs::write(&lock_file, format!("pid=999999\nts={old_ts}\n")).unwrap();

        {
            let _guard = BackupLockGuard::acquire(&base).unwrap();
            let content = fs::read_to_string(&lock_file).unwrap();
            assert!(content.contains(&format!("pid={}", std::process::id())));
        }

        assert!(!lock_file.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn self_backup_guard_rejects_overlap_and_excludes_nested_backup_root() {
        let base = std::env::temp_dir().join(format!("rr_self_guard_{}", std::process::id()));
        let docs = base.join("Documents");
        let backup_root = docs.join("RustRestore Backups");
        let nested_snap = backup_root.join("Backup_Latest");
        let unrelated = base.join("ExternalBackups").join("Backup_Latest");
        let mk_custom = |p: &Path| {
            vec![CustomChoice {
                path: p.to_path_buf(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            }]
        };

        // Identical source and backup dir must fail fast.
        assert!(check_self_backup_guard(&docs, &[], &[], &mk_custom(&docs), |_| {}).is_err());

        // Source inside backup dir must fail fast.
        assert!(
            check_self_backup_guard(&docs, &[], &[], &mk_custom(&nested_snap), |_| {}).is_err()
        );

        // Nested backup dir inside source warns and excludes the backup container root.
        let mut logs = Vec::new();
        check_self_backup_guard(&nested_snap, &[], &[], &mk_custom(&docs), |l| {
            logs.push(l.to_string());
        })
        .unwrap();
        assert!(logs.iter().any(|l| l.contains("[WARN]")), "{logs:?}");
        assert_eq!(
            self_exclude_for_source(&docs, &nested_snap),
            Some(backup_root.as_path())
        );
        assert_eq!(
            relative_exclude_key(&docs, &backup_root),
            Some("rustrestore backups".to_string())
        );

        // Unrelated backup dir passes with no warnings.
        let mut clean_logs = Vec::new();
        check_self_backup_guard(&unrelated, &[], &[], &mk_custom(&docs), |l| {
            clean_logs.push(l.to_string());
        })
        .unwrap();
        assert!(clean_logs.is_empty(), "{clean_logs:?}");
        assert_eq!(self_exclude_for_source(&docs, &unrelated), None);
    }

    #[test]
    fn builtin_subkeys_with_self_excludes_preserves_multi_pair_keys() {
        let base = std::env::temp_dir().join(format!("rr_builtin_excl_{}", std::process::id()));
        let docs = base.join("Documents");
        let other = base.join("Pictures");
        let backup_root = docs.join("RustRestore Backups");
        let snap = backup_root.join("Backup_2026-12-28");
        let mk_item = |pairs: Vec<(String, PathBuf)>| BackupItem {
            id: "docs".into(),
            display: "Documents".into(),
            category: "User".into(),
            subdir: "UserFolders\\Documents".into(),
            default_on: true,
            restorable: true,
            restore_note: String::new(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs,
                exclude_caches: false,
            },
        };

        let single = mk_item(vec![(String::new(), docs.clone())]);
        let single_out = builtin_subkeys_with_self_excludes(&single, None, &snap).unwrap();
        assert!(single_out.contains("exclude::rustrestore backups"));
        assert!(!single_out.iter().any(|k| k.starts_with("pair::")));

        let multi = mk_item(vec![("Docs".into(), docs), ("Pics".into(), other)]);
        let multi_out = builtin_subkeys_with_self_excludes(&multi, None, &snap).unwrap();
        assert!(multi_out.contains("exclude::Docs/rustrestore backups"));
        assert!(multi_out.contains("pair::Docs"));
        assert!(multi_out.contains("pair::Pics"));

        let external = base.join("External").join("Backup_Latest");
        assert!(builtin_subkeys_with_self_excludes(&single, None, &external).is_none());
    }
}
