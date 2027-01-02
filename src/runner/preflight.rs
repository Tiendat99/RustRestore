use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::{AppDataChoice, BackupOptions, CustomChoice};
use crate::fs_ops::{is_reparse_point, is_same_or_inside, probe_path, CACHE_DIR_EXCLUDES};
use crate::i18n::{tr, Lang, K};
use crate::targets::{find_steam_dir, BackupItem, ItemStrategy, ManifestEntry};
use crate::win::{appdata_local, appdata_roaming, find_running_processes, CancelToken};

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

pub const ENCRYPTED_RESTORE_TEMP_MARGIN_BYTES: u64 = 128 * 1024 * 1024;
pub const MIN_BACKUP_FREE_BYTES: u64 = 64 * 1024 * 1024;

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

pub(super) fn stable_path_hash(path: &Path) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let norm = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    fnv1a_step(&mut h, norm.as_bytes());
    h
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

pub(super) fn sub_entry_names(set: &HashSet<String>) -> HashSet<String> {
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

pub(super) fn compute_selection_fingerprint(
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

pub(super) fn check_cancelled(cancel: Option<&CancelToken>, lang: Lang) -> Result<()> {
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

pub(super) fn relative_exclude_key(src: &Path, target: &Path) -> Option<String> {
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

pub(super) fn self_exclude_for_source<'a>(src: &Path, backup_dir: &'a Path) -> Option<&'a Path> {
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

pub(super) fn check_self_backup_guard(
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

pub(super) fn builtin_subkeys_with_self_excludes(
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

/// Detect running processes whose data may conflict with selected restore targets (in <1ms).
pub fn running_restore_processes(entries: &[ManifestEntry]) -> Vec<String> {
    let mut watch = Vec::new();
    let mut check_coccoc = false;
    for entry in entries {
        if entry.id == "coccoc" {
            check_coccoc = true;
            continue;
        }
        let exe = match entry.id.as_str() {
            "chrome" => Some("chrome.exe"),
            "edge" => Some("msedge.exe"),
            "brave" => Some("brave.exe"),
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
    let mut found = find_running_processes(&watch);
    if check_coccoc
        && crate::win::is_process_running_matching("browser.exe", Some("coccoc"))
        && !found.iter().any(|p| p.eq_ignore_ascii_case("browser.exe"))
    {
        found.push("browser.exe".to_string());
    }
    found
}
