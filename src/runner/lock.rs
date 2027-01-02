use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

pub const BACKUP_LOCK_FILE: &str = ".rr.lock";
pub(super) const STALE_LOCK_AGE_SECS: u64 = 24 * 60 * 60;

/// RAII lockfile guard (`.rr.lock`) preventing concurrent backup, restore, crypto, or delete
/// operations on the same snapshot directory across GUI and `--auto-backup` instances.
pub struct BackupLockGuard {
    path: PathBuf,
}

pub(super) fn current_epoch_secs() -> u64 {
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

pub(super) fn is_lock_stale(lock_path: &Path, now_secs: u64) -> bool {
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

pub(super) fn try_create_lock_file(lock_path: &Path, now_secs: u64) -> std::io::Result<()> {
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

pub(super) struct InProgressMarker(PathBuf);
impl InProgressMarker {
    pub(super) fn arm(dir: &Path) -> Self {
        let p = dir.join(".backup_in_progress");
        let _ = fs::write(&p, format!("pid={}\r\n", std::process::id()));
        Self(p)
    }

    pub(super) fn commit(self) {
        let _ = fs::remove_file(&self.0);
    }
}
