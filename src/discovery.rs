use std::collections::VecDeque;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::crypto::ENCRYPTED_ARCHIVE_FILE;
use crate::fs_ops::{dir_size, format_bytes, is_reparse_point, is_same_or_inside};
use crate::i18n::{
    builtin_item_texts, category_label, fmt_cmp_added_hdr, fmt_cmp_removed_hdr, fmt_cmp_snap_line,
    fmt_cmp_summary_line, fmt_combo_snapshot, fmt_encrypted_subdir, fmt_pkg_count_note, tr, Lang,
    K,
};
use crate::targets::{EntryKind, Manifest, ManifestEntry, MANIFEST_FILE};
use crate::theme::CellTone;
use crate::win::{
    atomic_write, parse_choco_packages, parse_scoop_packages, parse_winget_packages,
    read_text_no_bom, remap_user_path, validate_custom_restore_path, validate_manifest_subdir,
    AppPackage, PackageSource, WingetPackage,
};

const MAX_SCAN_DEPTH: usize = 3;
const MAX_SCAN_DIRS: usize = 2000;

#[derive(Clone)]
pub struct SnapshotInfo {
    pub snapshot_dir: PathBuf,
    pub display_name: String,
    pub manifest: Manifest,
    pub size_bytes: u64,
    pub encrypted: bool,
    pub incomplete: bool,
    pub winget_packages: Vec<WingetPackage>,
    pub scoop_packages: Vec<AppPackage>,
    pub choco_packages: Vec<AppPackage>,
}

impl SnapshotInfo {
    #[cfg(test)]
    pub fn combo_label(&self) -> String {
        self.combo_label_lang(Lang::En)
    }

    pub fn combo_label_lang(&self, lang: Lang) -> String {
        let date = self
            .manifest
            .created_at
            .get(..10)
            .unwrap_or(&self.manifest.created_at);
        let mut lbl = fmt_combo_snapshot(
            lang,
            self.encrypted,
            &self.display_name,
            self.manifest.items.len(),
            &format_bytes(self.size_bytes),
            &self.manifest.username,
            &self.manifest.hostname,
            date,
        );
        if self.incomplete {
            lbl = format!("{}{lbl}", tr(lang, K::IncompleteTag));
        }
        lbl
    }

    pub fn all_packages(&self) -> Vec<AppPackage> {
        let mut all: Vec<AppPackage> = self
            .winget_packages
            .iter()
            .map(|p| AppPackage {
                source: PackageSource::Winget,
                id: p.id.clone(),
                version: p.version.clone(),
                extra: None,
            })
            .collect();
        all.extend(self.scoop_packages.iter().cloned());
        all.extend(self.choco_packages.iter().cloned());
        all
    }

    pub fn default_package_keys(&self) -> Vec<String> {
        self.all_packages()
            .into_iter()
            .filter(|p| {
                p.source != PackageSource::Winget
                    || (!p.id.starts_with("Microsoft.VCRedist")
                        && !p.id.starts_with("Microsoft.EdgeWebView2"))
            })
            .map(|p| p.key())
            .collect()
    }

    #[cfg(test)]
    pub fn default_winget_ids(&self) -> Vec<String> {
        self.winget_packages
            .iter()
            .filter(|p| {
                !p.id.starts_with("Microsoft.VCRedist")
                    && !p.id.starts_with("Microsoft.EdgeWebView2")
            })
            .map(|p| p.id.clone())
            .collect()
    }

    #[cfg(test)]
    pub fn format_restore_row<'a>(
        &self,
        entry: &'a ManifestEntry,
    ) -> (&'a str, &'a str, String, String) {
        let short_name = entry
            .display
            .split_once('|')
            .map(|(_, r)| r.trim())
            .unwrap_or(&entry.display);
        let action = if entry.restorable {
            entry.restore_note.clone()
        } else {
            "reference only".to_string()
        };
        let total_pkgs =
            self.winget_packages.len() + self.scoop_packages.len() + self.choco_packages.len();
        let notes = match entry.kind {
            EntryKind::CustomPath => entry
                .original_path
                .as_deref()
                .map(|o| {
                    format!(
                        "-> {}",
                        remap_user_path(Path::new(o), &self.manifest.username).display()
                    )
                })
                .unwrap_or_default(),
            _ if entry.needs_admin => "Needs Administrator".to_string(),
            _ if entry.id == "apps_list" && total_pkgs > 0 => {
                format!(
                    "{} pkg(s) (W:{}, S:{}, C:{})",
                    total_pkgs,
                    self.winget_packages.len(),
                    self.scoop_packages.len(),
                    self.choco_packages.len()
                )
            }
            _ if self.encrypted => format!("{} (encrypted)", entry.subdir),
            _ => entry.subdir.clone(),
        };
        (short_name, &entry.category, action, notes)
    }

    pub fn format_restore_row_lang(
        &self,
        entry: &ManifestEntry,
        lang: Lang,
    ) -> (String, String, String, String, CellTone, CellTone) {
        let fallback_short = entry
            .display
            .split_once('|')
            .map(|(_, r)| r.trim())
            .unwrap_or(&entry.display);

        let (short_name, cat, action) = match entry.kind {
            EntryKind::BuiltIn => {
                if let Some(t) = builtin_item_texts(lang, &entry.id) {
                    let act = if entry.restorable {
                        t.restore_note.to_string()
                    } else {
                        tr(lang, K::RefOnly).to_string()
                    };
                    (t.short_name.to_string(), t.category.to_string(), act)
                } else {
                    let act = if entry.restorable {
                        entry.restore_note.clone()
                    } else {
                        tr(lang, K::RefOnly).to_string()
                    };
                    (
                        fallback_short.to_string(),
                        category_label(lang, &entry.category).to_string(),
                        act,
                    )
                }
            }
            EntryKind::AppDataRoaming | EntryKind::AppDataLocal => {
                let act = if !entry.restorable {
                    tr(lang, K::RefOnly).to_string()
                } else if entry.kind == EntryKind::AppDataRoaming {
                    tr(lang, K::ActionCopyAppDataRoaming).to_string()
                } else {
                    tr(lang, K::ActionCopyAppDataLocal).to_string()
                };
                (
                    fallback_short.to_string(),
                    tr(lang, K::CatAppData).to_string(),
                    act,
                )
            }
            EntryKind::CustomPath => {
                let act = if entry.restorable {
                    tr(lang, K::ActionRestoreOrigPath).to_string()
                } else {
                    tr(lang, K::RefOnly).to_string()
                };
                (
                    fallback_short.to_string(),
                    tr(lang, K::CatCustom).to_string(),
                    act,
                )
            }
        };

        let col2_tone = if !entry.restorable || entry.needs_admin {
            CellTone::Amber
        } else {
            CellTone::Green
        };

        let total_pkgs =
            self.winget_packages.len() + self.scoop_packages.len() + self.choco_packages.len();
        let (notes, col3_tone) = match entry.kind {
            EntryKind::CustomPath => (
                entry
                    .original_path
                    .as_deref()
                    .map(|o| {
                        format!(
                            "-> {}",
                            remap_user_path(Path::new(o), &self.manifest.username).display()
                        )
                    })
                    .unwrap_or_default(),
                CellTone::Muted,
            ),
            _ if entry.needs_admin => (tr(lang, K::NeedsAdmin).to_string(), CellTone::Amber),
            _ if entry.id == "apps_list" && total_pkgs > 0 => (
                fmt_pkg_count_note(
                    lang,
                    total_pkgs,
                    self.winget_packages.len(),
                    self.scoop_packages.len(),
                    self.choco_packages.len(),
                ),
                CellTone::Muted,
            ),
            _ if self.encrypted => (fmt_encrypted_subdir(lang, &entry.subdir), CellTone::Amber),
            _ => (entry.subdir.clone(), CellTone::Muted),
        };
        (short_name, cat, action, notes, col2_tone, col3_tone)
    }
}

/// Normalize user-entered Backup Folder text (strips surrounding quotes from Explorer "Copy as path").
pub fn clean_root_input(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.len() == 2
        && trimmed.as_bytes()[1] == b':'
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
    {
        return PathBuf::from(format!(r"{}\", trimmed));
    }
    PathBuf::from(trimmed)
}

fn windows_drive_letter(path: &Path) -> Option<u8> {
    let s = path.to_string_lossy();
    let trimmed = s
        .strip_prefix(r"\\?\")
        .or_else(|| s.strip_prefix("//?/"))
        .unwrap_or(&s);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(bytes[0].to_ascii_uppercase())
    } else {
        None
    }
}

fn is_unc_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let norm = s.replace('/', "\\");
    norm.starts_with(r"\\?\UNC\") || (norm.starts_with(r"\\") && !norm.starts_with(r"\\?\"))
}

fn os_drive_letter() -> Option<u8> {
    for var in ["SystemDrive", "WINDIR", "SystemRoot"] {
        if let Some(val) = env::var_os(var) {
            if let Some(letter) = windows_drive_letter(Path::new(&val)) {
                return Some(letter);
            }
        }
    }
    #[cfg(windows)]
    {
        Some(b'C')
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn is_same_drive_with_os(path: &Path, os_drive: Option<u8>) -> bool {
    if path.as_os_str().is_empty() || is_unc_path(path) {
        return false;
    }
    if let Some(drive) = windows_drive_letter(path) {
        return os_drive.is_some_and(|os| drive == os);
    }
    #[cfg(windows)]
    {
        if let Ok(cwd) = env::current_dir() {
            if let Some(drive) = windows_drive_letter(&cwd) {
                return os_drive.is_some_and(|os| drive == os);
            }
        }
    }
    false
}

/// Returns `true` when `path` resides on the OS drive (`%SystemDrive%`, typically `C:\`).
pub fn is_same_drive_as_os(path: &Path) -> bool {
    is_same_drive_with_os(path, os_drive_letter())
}

/// Returns `true` when any path segment matches a known cloud-synced folder root
/// (OneDrive, Dropbox, Google Drive / My Drive, iCloud, Mega, Nextcloud, ownCloud, Box Sync).
pub fn is_cloud_synced_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.split(['\\', '/']).any(|seg| {
        let low = seg.trim().to_ascii_lowercase();
        if low.is_empty() {
            return false;
        }
        if low == "onedrive" || low.starts_with("onedrive - ") || low.starts_with("onedrive-") {
            return true;
        }
        if low == "dropbox" || low.starts_with("dropbox (") {
            return true;
        }
        matches!(
            low.as_str(),
            "google drive"
                | "googledrive"
                | "my drive"
                | "icloud"
                | "icloud drive"
                | "mega"
                | "nextcloud"
                | "owncloud"
                | "box sync"
        )
    })
}

/// Pure selector for the default backup fallback folder when the exe directory does not
/// already contain snapshots. Prefers the first non-cloud data drive, then `local_appdata`
/// (if outside `docs_dir` and cloud folders), then `system_drive_root\RustRestore Backups`.
pub fn select_default_backup_fallback_from<I>(
    data_drives: I,
    local_appdata: &Path,
    docs_dir: Option<&Path>,
    system_drive_root: Option<&Path>,
) -> PathBuf
where
    I: IntoIterator<Item = PathBuf>,
{
    for drive in data_drives {
        if !drive.as_os_str().is_empty() && !is_cloud_synced_path(&drive) {
            return drive.join("RustRestore Backups");
        }
    }
    let local_candidate = local_appdata.join("RustRestore Backups");
    let inside_docs = docs_dir.is_some_and(|d| is_same_or_inside(&local_candidate, d));
    if !is_cloud_synced_path(&local_candidate) && !inside_docs {
        return local_candidate;
    }
    if let Some(sys_root) = system_drive_root {
        return sys_root.join("RustRestore Backups");
    }
    local_candidate
}

#[cfg(windows)]
fn list_writable_data_drives() -> Vec<PathBuf> {
    use std::fs::OpenOptions;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_FIXED: u32 = 3;
    let mut out = Vec::new();
    for letter in b'D'..=b'Z' {
        let root_str = format!(r"{}:\", letter as char);
        let root_w = crate::win::to_wide(&root_str);
        // SAFETY: `root_w` is NUL-terminated.
        let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if dtype != DRIVE_FIXED {
            continue;
        }
        let root = PathBuf::from(&root_str);
        if is_same_drive_as_os(&root) || is_cloud_synced_path(&root) {
            continue;
        }
        let existing_sub = root.join("RustRestore Backups");
        let probe_dir = if existing_sub.is_dir() {
            existing_sub
        } else {
            root.clone()
        };
        let probe = probe_dir.join(format!(".rr_drive_probe_{}", std::process::id()));
        let writable = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .is_ok();
        if writable {
            let _ = fs::remove_file(&probe);
            out.push(root);
        }
    }
    out
}

#[cfg(not(windows))]
fn list_writable_data_drives() -> Vec<PathBuf> {
    Vec::new()
}

fn pick_default_backup_fallback() -> PathBuf {
    let data_drives = list_writable_data_drives();
    let local_appdata = crate::win::appdata_local();
    let docs_dir = crate::win::shell_folder("Personal", "Documents");
    let sys_drive = os_drive_letter().map(|d| PathBuf::from(format!(r"{}:\", d as char)));
    select_default_backup_fallback_from(
        data_drives,
        &local_appdata,
        Some(&docs_dir),
        sys_drive.as_deref(),
    )
}

pub fn resolve_default_backup_root() -> PathBuf {
    let exe = env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(Path::parent);
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let fallback = pick_default_backup_fallback();
    resolve_default_backup_root_from(exe_dir, &fallback, &cwd)
}

pub fn resolve_default_backup_root_from(
    exe_dir: Option<&Path>,
    fallback_dir: &Path,
    cwd: &Path,
) -> PathBuf {
    if let Some(dir) = exe_dir {
        if has_direct_snapshots(dir) {
            return dir.to_path_buf();
        }
        if let Some(sub) = find_nested_snapshot_container(dir) {
            return sub;
        }
        if is_named_backup_dir(dir) {
            return dir.to_path_buf();
        }
        // If placed inside "...\Backup\Rust Restore\Rust Restore.exe", check parent & its Backup Data subfolder
        if let Some(parent) = dir.parent() {
            if has_direct_snapshots(parent) {
                return parent.to_path_buf();
            }
            if let Some(sub) = find_nested_snapshot_container(parent) {
                return sub;
            }
            if is_named_backup_dir(parent) {
                return parent.to_path_buf();
            }
        }
    }

    if has_direct_snapshots(fallback_dir) {
        return fallback_dir.to_path_buf();
    }
    if let Some(sub) = find_nested_snapshot_container(fallback_dir) {
        return sub;
    }
    if fallback_dir.is_dir() || fallback_dir.parent().is_some_and(Path::is_dir) {
        return fallback_dir.to_path_buf();
    }
    cwd.join("Backups")
}

fn is_named_backup_dir(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Backup") || n.eq_ignore_ascii_case("Backups"))
}

fn has_direct_snapshots(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            return false;
        };
        !is_reparse_point(&meta) && meta.is_dir() && p.join(MANIFEST_FILE).is_file()
    })
}

fn find_nested_snapshot_container(dir: &Path) -> Option<PathBuf> {
    for preferred in ["Backup Data", "Backups", "Backup"] {
        let cand = dir.join(preferred);
        if cand.is_dir() && has_direct_snapshots(&cand) {
            return Some(cand);
        }
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_point(&meta) || !meta.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if should_skip_scan_dir(&name) {
            continue;
        }
        if has_direct_snapshots(&p) {
            matches.push(p);
            if matches.len() > 1 {
                return None;
            }
        }
    }
    matches.into_iter().next()
}

fn should_skip_scan_dir(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    const SKIP_DIRS: &[&str] = &[
        "$recycle.bin",
        "system volume information",
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "target",
        "node_modules",
        // Snapshot internal folders (skip descending if manifest is absent)
        "appdata",
        "appdata_local",
        "appdata_roaming",
        "apps",
        "browsers",
        "dev",
        "gaming",
        "licenses",
        "network",
        "system",
        "userfolders",
        "custom",
    ];
    SKIP_DIRS.iter().any(|s| name.eq_ignore_ascii_case(s))
}

pub fn discover_snapshots(root: &Path) -> Vec<SnapshotInfo> {
    let mut out = Vec::new();
    if root.as_os_str().is_empty() || !root.is_dir() {
        return out;
    }

    // If user selected a snapshot folder directly, load it right away without descending into it.
    if let Some(snap) = try_load_snapshot(root, root) {
        out.push(snap);
        return out;
    }

    let mut queue = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    let mut visited = 0usize;

    while let Some((dir, depth)) = queue.pop_front() {
        if depth >= MAX_SCAN_DEPTH || visited >= MAX_SCAN_DIRS {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= MAX_SCAN_DIRS {
                break;
            }
            let sub = entry.path();
            let Ok(meta) = fs::symlink_metadata(&sub) else {
                continue;
            };
            if is_reparse_point(&meta) || !meta.is_dir() {
                continue;
            }
            visited += 1;

            if let Some(snap) = try_load_snapshot(&sub, root) {
                out.push(snap);
                continue;
            }

            if depth + 1 < MAX_SCAN_DEPTH {
                let name = entry.file_name().to_string_lossy().to_string();
                if !should_skip_scan_dir(&name) {
                    queue.push_back((sub, depth + 1));
                }
            }
        }
    }

    out.sort_by(|a, b| {
        b.manifest
            .created_at
            .cmp(&a.manifest.created_at)
            .then_with(|| b.display_name.cmp(&a.display_name))
    });
    out
}

fn try_load_snapshot(dir: &Path, root: &Path) -> Option<SnapshotInfo> {
    let mpath = dir.join(MANIFEST_FILE);
    if !mpath.is_file() {
        return None;
    }
    let content = read_text_no_bom(&mpath).ok()?;
    let mut manifest: Manifest = serde_json::from_str(&content).ok()?;
    // Filter out any manifest entries whose subdir attempts path traversal or uses unsafe segments.
    manifest
        .items
        .retain(|e| e.subdir.is_empty() || validate_manifest_subdir(&e.subdir).is_ok());
    let encrypted = manifest.encrypted || dir.join(ENCRYPTED_ARCHIVE_FILE).is_file();
    let incomplete = dir.join(".backup_in_progress").is_file();
    let size_bytes = manifest.total_bytes.unwrap_or_else(|| dir_size(dir));
    let apps_dir = dir.join("Apps");
    let winget_packages = parse_winget_packages(&apps_dir.join("WingetApps.json"));
    let scoop_packages = parse_scoop_packages(&apps_dir.join("ScoopApps.json"));
    let choco_packages = parse_choco_packages(&apps_dir.join("ChocoApps.json"));
    let folder_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| dir.to_string_lossy().to_string());
    let display_name = dir
        .strip_prefix(root)
        .ok()
        .map(|rel| rel.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(folder_name);

    Some(SnapshotInfo {
        snapshot_dir: dir.to_path_buf(),
        display_name,
        manifest,
        size_bytes,
        encrypted,
        incomplete,
        winget_packages,
        scoop_packages,
        choco_packages,
    })
}

pub fn save_manifest(snapshot_dir: &Path, manifest: &Manifest) -> Result<()> {
    let json = serde_json::to_string_pretty(manifest).context("serialize manifest")?;
    atomic_write(&snapshot_dir.join(MANIFEST_FILE), json.as_bytes())
        .context("write backup_manifest.json")
}

/// Remove a single entry from `snapshot` (deleting its plaintext folder if safe) and rewrite manifest.
#[cfg(test)]
pub fn delete_entry_from_snapshot(snap: &mut SnapshotInfo, entry_index: usize) -> Result<()> {
    delete_entry_from_snapshot_lang(snap, entry_index, Lang::En)
}

pub fn delete_entry_from_snapshot_lang(
    snap: &mut SnapshotInfo,
    entry_index: usize,
    lang: Lang,
) -> Result<()> {
    if snap.encrypted {
        bail!("{}", tr(lang, K::ErrSnapEncDelete));
    }
    if entry_index >= snap.manifest.items.len() {
        bail!("{}", tr(lang, K::ErrEntryOutOfRange));
    }
    let mut next_manifest = snap.manifest.clone();
    let removed = next_manifest.items.remove(entry_index);
    let subdir_still_shared = next_manifest
        .items
        .iter()
        .any(|e| e.subdir.eq_ignore_ascii_case(&removed.subdir));
    save_manifest(&snap.snapshot_dir, &next_manifest)?;
    if !subdir_still_shared && !removed.subdir.is_empty() {
        let rel_sub = validate_manifest_subdir(&removed.subdir)
            .with_context(|| format!("Refusing unsafe manifest subdir '{}'", removed.subdir))?;
        let target = snap.snapshot_dir.join(rel_sub);
        if target.exists() {
            if let Ok(meta) = fs::symlink_metadata(&target) {
                if !is_reparse_point(&meta) {
                    if meta.is_dir() {
                        fs::remove_dir_all(&target)
                            .with_context(|| format!("Failed to delete {}", target.display()))?;
                    } else {
                        fs::remove_file(&target)
                            .with_context(|| format!("Failed to delete {}", target.display()))?;
                    }
                }
            }
        }
    }
    snap.manifest = next_manifest;
    snap.size_bytes = dir_size(&snap.snapshot_dir);
    if snap.manifest.schema_version >= 2 {
        snap.manifest.total_bytes = Some(snap.size_bytes);
        save_manifest(&snap.snapshot_dir, &snap.manifest)?;
    }
    Ok(())
}

/// Update `original_path` of a CustomPath entry inside `backup_manifest.json`.
#[cfg(test)]
pub fn update_custom_entry_target(
    snap: &mut SnapshotInfo,
    entry_index: usize,
    new_path: &str,
) -> Result<()> {
    update_custom_entry_target_lang(snap, entry_index, new_path, Lang::En)
}

pub fn update_custom_entry_target_lang(
    snap: &mut SnapshotInfo,
    entry_index: usize,
    new_path: &str,
    lang: Lang,
) -> Result<()> {
    let trimmed = new_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        bail!("{}", tr(lang, K::ErrTargetEmpty));
    }
    if let Err(e) = validate_custom_restore_path(Path::new(trimmed)) {
        bail!("Unsafe target path {trimmed:?}: {e}");
    }
    let mut next_manifest = snap.manifest.clone();
    let entry = next_manifest
        .items
        .get_mut(entry_index)
        .with_context(|| tr(lang, K::ErrEntryOutOfRange).to_string())?;
    if entry.kind != EntryKind::CustomPath {
        bail!("{}", tr(lang, K::ErrOnlyCustomEditable));
    }
    entry.original_path = Some(trimmed.to_string());
    entry.display = format!("Custom | {}", trimmed);
    save_manifest(&snap.snapshot_dir, &next_manifest)?;
    snap.manifest = next_manifest;
    Ok(())
}

/// Delete an entire snapshot directory after confirming it contains `backup_manifest.json`.
pub fn delete_snapshot_dir(snapshot_dir: &Path) -> Result<()> {
    delete_snapshot_dir_lang(snapshot_dir, Lang::En)
}

pub fn delete_snapshot_dir_lang(snapshot_dir: &Path, lang: Lang) -> Result<()> {
    if !snapshot_dir.join(MANIFEST_FILE).is_file() {
        bail!("{}", tr(lang, K::ErrNoManifestDelete));
    }
    if let Ok(meta) = fs::symlink_metadata(snapshot_dir) {
        if is_reparse_point(&meta) {
            bail!("Refusing to delete reparse-point snapshot directory");
        }
    }
    fs::remove_dir_all(snapshot_dir)
        .with_context(|| format!("Failed to delete snapshot {}", snapshot_dir.display()))
}

/// Delete oldest `Backup_YYYY-MM-DD_*` snapshots directly under `root` beyond `keep_last_n`.
pub fn prune_old_snapshots(root: &Path, keep_last_n: usize) -> Vec<PathBuf> {
    if keep_last_n == 0 || !root.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut timestamped: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("Backup_20") && !name.starts_with("Backup_19") {
            continue;
        }
        if let Some(snap) = try_load_snapshot(&p, root) {
            timestamped.push((snap.manifest.created_at, p));
        }
    }
    timestamped.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut deleted = Vec::new();
    for (_, path) in timestamped.into_iter().skip(keep_last_n) {
        if delete_snapshot_dir(&path).is_ok() {
            deleted.push(path);
        }
    }
    deleted
}

/// Produce a human-readable comparison report between two snapshots (`a` baseline vs `b` target).
pub fn compare_snapshots_report(a: &SnapshotInfo, b: &SnapshotInfo, lang: Lang) -> String {
    use std::collections::BTreeMap;

    let label_for = |e: &ManifestEntry| -> String {
        if let Some(txt) = builtin_item_texts(lang, &e.id) {
            txt.short_name.to_string()
        } else if let Some(ref tn) = e.target_name {
            tn.clone()
        } else {
            e.display.clone()
        }
    };

    let entry_key = |e: &ManifestEntry| -> String {
        format!(
            "{:?}::{}::{}::{}",
            e.kind,
            e.id,
            e.subdir,
            e.target_name.as_deref().unwrap_or("")
        )
    };
    let map_a: BTreeMap<String, &ManifestEntry> =
        a.manifest.items.iter().map(|e| (entry_key(e), e)).collect();
    let map_b: BTreeMap<String, &ManifestEntry> =
        b.manifest.items.iter().map(|e| (entry_key(e), e)).collect();

    let mut only_a = Vec::new();
    let mut only_b = Vec::new();
    let mut common = 0usize;
    for (k, ea) in &map_a {
        if map_b.contains_key(k) {
            common += 1;
        } else {
            only_a.push(format!("- {} ({})", label_for(ea), ea.subdir));
        }
    }
    for (k, eb) in &map_b {
        if !map_a.contains_key(k) {
            only_b.push(format!("+ {} ({})", label_for(eb), eb.subdir));
        }
    }

    let sz_a = crate::fs_ops::format_bytes(a.size_bytes);
    let sz_b = crate::fs_ops::format_bytes(b.size_bytes);
    let delta_sign = if b.size_bytes >= a.size_bytes {
        "+"
    } else {
        "-"
    };
    let delta_abs = crate::fs_ops::format_bytes(b.size_bytes.abs_diff(a.size_bytes));
    let pkg_a = a.all_packages().len();
    let pkg_b = b.all_packages().len();

    let mut lines = vec![
        fmt_cmp_snap_line(
            lang,
            'A',
            &a.display_name,
            &a.manifest.created_at,
            &sz_a,
            a.manifest.items.len(),
            pkg_a,
        ),
        fmt_cmp_snap_line(
            lang,
            'B',
            &b.display_name,
            &b.manifest.created_at,
            &sz_b,
            b.manifest.items.len(),
            pkg_b,
        ),
        fmt_cmp_summary_line(lang, common, delta_sign, &delta_abs),
        String::new(),
    ];
    if only_b.is_empty() && only_a.is_empty() {
        lines.push(tr(lang, K::CmpIdentical).to_string());
    } else {
        lines.push(fmt_cmp_added_hdr(lang, only_b.len()));
        if only_b.is_empty() {
            lines.push(tr(lang, K::CmpNone).to_string());
        } else {
            lines.extend(only_b);
        }
        lines.push(String::new());
        lines.push(fmt_cmp_removed_hdr(lang, only_a.len()));
        if only_a.is_empty() {
            lines.push(tr(lang, K::CmpNone).to_string());
        } else {
            lines.extend(only_a);
        }
    }
    lines.join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::EntryKind;

    fn write_test_manifest(snap_dir: &Path, created_at: &str, with_bom: bool) {
        fs::create_dir_all(snap_dir.join("Apps")).unwrap();
        let manifest = Manifest {
            schema_version: 1,
            created_at: created_at.into(),
            hostname: "TESTPC".into(),
            username: "Admin".into(),
            encrypted: false,
            total_bytes: None,
            file_count: None,
            fingerprint: None,
            items: vec![ManifestEntry {
                id: "apps_list".into(),
                display: "Apps | Installed Apps".into(),
                category: "Apps".into(),
                subdir: "Apps".into(),
                restorable: true,
                restore_note: "winget".into(),
                kind: EntryKind::BuiltIn,
                target_name: None,
                original_path: None,
                needs_admin: false,
            }],
        };
        let mut json = serde_json::to_string_pretty(&manifest).unwrap();
        if with_bom {
            json = format!("\u{FEFF}{}", json);
        }
        fs::write(snap_dir.join(MANIFEST_FILE), json).unwrap();
    }

    #[test]
    fn clean_root_input_strips_quotes_and_fixes_drive_only() {
        assert_eq!(
            clean_root_input(r#"  "E:\Backup\Backup Data"  "#),
            PathBuf::from(r"E:\Backup\Backup Data")
        );
        assert_eq!(clean_root_input("E:"), PathBuf::from(r"E:\"));
    }

    #[test]
    fn resolve_default_backup_root_finds_nested_backup_data() {
        let base = std::env::temp_dir().join(format!("gui_root_nested_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let exe_dir = base.join("Backup").join("Rust Restore");
        let snap_dir = base
            .join("Backup")
            .join("Backup Data")
            .join("Backup_2026-11-26_224559");
        fs::create_dir_all(&exe_dir).unwrap();
        write_test_manifest(&snap_dir, "2026-11-26T22:45:59", false);

        let resolved =
            resolve_default_backup_root_from(Some(&exe_dir), &base.join("NonExistent"), &base);
        assert_eq!(resolved, base.join("Backup").join("Backup Data"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_default_backup_root_falls_back_to_parent_backup_when_empty() {
        let base = std::env::temp_dir().join(format!("gui_root_empty_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let exe_dir = base.join("Backup").join("Rust Restore");
        fs::create_dir_all(&exe_dir).unwrap();

        let resolved =
            resolve_default_backup_root_from(Some(&exe_dir), &base.join("NonExistent"), &base);
        assert_eq!(resolved, base.join("Backup"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn discover_snapshots_handles_direct_nested_bom_and_sorting() {
        let base = std::env::temp_dir().join(format!("gui_discover_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let backup_root = base.join("Backup");
        let snap_old = backup_root
            .join("Backup Data")
            .join("Backup_2026-11-25_100000");
        let snap_new = backup_root.join("Backup Data").join("CustomNamedBackup");
        write_test_manifest(&snap_old, "2026-11-25T10:00:00", false);
        write_test_manifest(&snap_new, "2026-11-26T22:45:59", true);
        // Should be skipped during discovery without breaking anything
        fs::create_dir_all(backup_root.join(".agent")).unwrap();
        fs::create_dir_all(backup_root.join("Rust Restore")).unwrap();

        // Depth 2: selecting "Backup" finds snapshots inside "Backup Data"
        let from_parent = discover_snapshots(&backup_root);
        assert_eq!(from_parent.len(), 2);
        assert_eq!(from_parent[0].snapshot_dir, snap_new);
        assert_eq!(
            from_parent[0].display_name,
            r"Backup Data\CustomNamedBackup"
        );
        assert_eq!(from_parent[1].snapshot_dir, snap_old);

        // Depth 3: selecting drive-level root finds snapshots under Backup/Backup Data
        let from_drive = discover_snapshots(&base);
        assert_eq!(from_drive.len(), 2);
        assert_eq!(from_drive[0].snapshot_dir, snap_new);

        // Depth 1: selecting "Backup Data" directly
        let from_data = discover_snapshots(&backup_root.join("Backup Data"));
        assert_eq!(from_data.len(), 2);
        assert_eq!(from_data[0].display_name, "CustomNamedBackup");

        // Depth 0: selecting the snapshot folder itself directly
        let from_direct = discover_snapshots(&snap_new);
        assert_eq!(from_direct.len(), 1);
        assert_eq!(from_direct[0].snapshot_dir, snap_new);
        assert_eq!(from_direct[0].display_name, "CustomNamedBackup");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn discover_snapshots_ignores_corrupted_manifests_without_breaking_siblings() {
        let base =
            std::env::temp_dir().join(format!("discovery_corrupt_manifest_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let valid_snap = base.join("Backup_Valid");
        write_test_manifest(&valid_snap, "2026-11-26T12:00:00", false);

        let corrupt_snap = base.join("Backup_Corrupt");
        fs::create_dir_all(&corrupt_snap).unwrap();
        fs::write(corrupt_snap.join(MANIFEST_FILE), "{not valid json").unwrap();

        let empty_snap = base.join("Backup_EmptyManifest");
        fs::create_dir_all(&empty_snap).unwrap();
        fs::write(empty_snap.join(MANIFEST_FILE), "").unwrap();

        let snaps = discover_snapshots(&base);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].snapshot_dir, valid_snap);
        assert_eq!(snaps[0].display_name, "Backup_Valid");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn discover_snapshots_enforces_max_depth_and_skips_excluded_dirs() {
        let base =
            std::env::temp_dir().join(format!("discovery_depth_and_skip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let depth3_snap = base.join("l1").join("l2").join("depth3_snap");
        write_test_manifest(&depth3_snap, "2026-11-26T12:00:00", false);

        let depth4_snap = base.join("d1").join("d2").join("d3").join("depth4_snap");
        write_test_manifest(&depth4_snap, "2026-11-26T13:00:00", false);

        for skipped in ["AppData_Local", ".git", "target"] {
            let hidden_snap = base.join(skipped).join("ignored_snap");
            write_test_manifest(&hidden_snap, "2026-11-26T14:00:00", false);
        }

        let snaps = discover_snapshots(&base);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].snapshot_dir, depth3_snap);
        assert_eq!(snaps[0].display_name, r"l1\l2\depth3_snap");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn snapshot_info_filters_winget_and_formats_labels_and_rows() {
        let snap = SnapshotInfo {
            snapshot_dir: PathBuf::from(r"E:\Backup\Backup_2026-11-26_224559"),
            display_name: "Backup_2026-11-26_224559".into(),
            manifest: Manifest {
                schema_version: 1,
                created_at: "2026-11-26T22:45:59".into(),
                hostname: "WORKSTATION".into(),
                username: "OldUser_Test_XYZ".into(),
                encrypted: false,
                total_bytes: None,
                file_count: None,
                fingerprint: None,
                items: vec![
                    ManifestEntry {
                        id: "apps_list".into(),
                        display: "Apps   | Installed Apps List".into(),
                        category: "Apps".into(),
                        subdir: "Apps".into(),
                        restorable: true,
                        restore_note: "winget reinstall picker".into(),
                        kind: EntryKind::BuiltIn,
                        target_name: None,
                        original_path: None,
                        needs_admin: false,
                    },
                    ManifestEntry {
                        id: "hosts".into(),
                        display: "Sys    | Hosts File".into(),
                        category: "System".into(),
                        subdir: r"System\Hosts".into(),
                        restorable: true,
                        restore_note: "copy back (needs Admin)".into(),
                        kind: EntryKind::BuiltIn,
                        target_name: None,
                        original_path: None,
                        needs_admin: true,
                    },
                    ManifestEntry {
                        id: "custom::0".into(),
                        display: "Custom | My Desktop".into(),
                        category: "Custom".into(),
                        subdir: r"Custom\0_Desktop".into(),
                        restorable: true,
                        restore_note: "restore to original path".into(),
                        kind: EntryKind::CustomPath,
                        target_name: Some("Desktop".into()),
                        original_path: Some(r"C:\Users\OldUser_Test_XYZ\Desktop".into()),
                        needs_admin: false,
                    },
                    ManifestEntry {
                        id: "store_apps".into(),
                        display: "Apps   | Microsoft Store Apps List".into(),
                        category: "Apps".into(),
                        subdir: "Apps".into(),
                        restorable: false,
                        restore_note: "manual export".into(),
                        kind: EntryKind::BuiltIn,
                        target_name: None,
                        original_path: None,
                        needs_admin: false,
                    },
                ],
            },
            size_bytes: 2048,
            encrypted: false,
            incomplete: false,
            winget_packages: vec![
                WingetPackage {
                    id: "7zip.7zip".into(),
                    version: Some("24.08".into()),
                },
                WingetPackage {
                    id: "Microsoft.VCRedist.2015+.x64".into(),
                    version: None,
                },
                WingetPackage {
                    id: "Microsoft.EdgeWebView2Runtime".into(),
                    version: None,
                },
                WingetPackage {
                    id: "Git.Git".into(),
                    version: Some("2.47".into()),
                },
            ],
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };

        assert_eq!(snap.default_winget_ids(), vec!["7zip.7zip", "Git.Git"]);
        assert_eq!(
            snap.combo_label(),
            "Backup_2026-11-26_224559  —  4 items, 2 KB, OldUser_Test_XYZ@WORKSTATION (2026-11-26)"
        );

        let (name, cat, action, notes) = snap.format_restore_row(&snap.manifest.items[0]);
        assert_eq!(name, "Installed Apps List");
        assert_eq!(cat, "Apps");
        assert_eq!(action, "winget reinstall picker");
        assert_eq!(notes, "4 pkg(s) (W:4, S:0, C:0)");

        let (_, _, _, admin_notes) = snap.format_restore_row(&snap.manifest.items[1]);
        assert_eq!(admin_notes, "Needs Administrator");

        let expected_remap = format!(
            "-> {}",
            crate::win::user_profile().join("Desktop").display()
        );
        let (_, _, _, custom_notes) = snap.format_restore_row(&snap.manifest.items[2]);
        assert_eq!(custom_notes, expected_remap);

        let (ref_name, _, ref_action, ref_notes) = snap.format_restore_row(&snap.manifest.items[3]);
        assert_eq!(ref_name, "Microsoft Store Apps List");
        assert_eq!(ref_action, "reference only");
        assert_eq!(ref_notes, "Apps");

        let mut snap_no_apps = snap;
        snap_no_apps.winget_packages.clear();
        snap_no_apps.manifest.created_at = "short".into();
        let (_, _, _, fallback_notes) =
            snap_no_apps.format_restore_row(&snap_no_apps.manifest.items[0]);
        assert_eq!(fallback_notes, "Apps");
        assert!(snap_no_apps.combo_label().ends_with("(short)"));
    }

    #[test]
    fn snapshot_entry_edit_delete_and_retention_pruning_work_safely() {
        let base = std::env::temp_dir().join(format!("snap_edit_prune_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();

        let s1 = root.join("Backup_2026-01-01_100000");
        let s2 = root.join("Backup_2026-01-02_100000");
        let s3 = root.join("Backup_2026-01-03_100000");
        let latest = root.join("Backup_Latest");
        let unrelated = root.join("KeepMe");
        write_test_manifest(&s1, "2026-01-01T10:00:00", false);
        write_test_manifest(&s2, "2026-01-02T10:00:00", false);
        write_test_manifest(&s3, "2026-01-03T10:00:00", false);
        write_test_manifest(&latest, "2026-01-04T10:00:00", false);
        fs::create_dir_all(&unrelated).unwrap();

        let mut snap3 = try_load_snapshot(&s3, &root).unwrap();
        fs::create_dir_all(s3.join("Custom").join("0_Tools")).unwrap();
        fs::write(s3.join("Custom").join("0_Tools").join("x.txt"), b"hi").unwrap();
        snap3.manifest.items.push(ManifestEntry {
            id: "custom::0".into(),
            display: "Custom | C:\\OldTools".into(),
            category: "Custom".into(),
            subdir: r"Custom\0_Tools".into(),
            restorable: true,
            restore_note: "restore".into(),
            kind: EntryKind::CustomPath,
            target_name: Some("Tools".into()),
            original_path: Some(r"C:\OldTools".into()),
            needs_admin: false,
        });
        save_manifest(&s3, &snap3.manifest).unwrap();

        update_custom_entry_target(&mut snap3, 1, r"D:\NewTools").unwrap();
        assert_eq!(
            snap3.manifest.items[1].original_path.as_deref(),
            Some(r"D:\NewTools")
        );

        delete_entry_from_snapshot(&mut snap3, 1).unwrap();
        assert_eq!(snap3.manifest.items.len(), 1);
        assert!(!s3.join("Custom").join("0_Tools").exists());

        let pruned = prune_old_snapshots(&root, 2);
        assert_eq!(pruned, vec![s1.clone()]);
        assert!(!s1.exists());
        assert!(s2.exists());
        assert!(s3.exists());
        assert!(latest.exists());
        assert!(unrelated.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn discovery_rejects_traversal_subdirs_and_uses_v2_size() {
        let base = std::env::temp_dir().join(format!("disc_sec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let victim = root.join("victim");
        let snap = root.join("Backup_Sec");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("important.txt"), b"keep").unwrap();
        fs::create_dir_all(&snap).unwrap();

        let manifest = Manifest {
            schema_version: 2,
            created_at: "2026-12-01T10:00:00".into(),
            hostname: "PC".into(),
            username: "U".into(),
            encrypted: false,
            total_bytes: Some(123_456),
            file_count: Some(9),
            fingerprint: None,
            items: vec![
                ManifestEntry {
                    id: "evil".into(),
                    display: "Evil".into(),
                    category: "Custom".into(),
                    subdir: r"..\victim".into(),
                    restorable: true,
                    restore_note: "x".into(),
                    kind: EntryKind::BuiltIn,
                    target_name: None,
                    original_path: None,
                    needs_admin: false,
                },
                ManifestEntry {
                    id: "good".into(),
                    display: "Good".into(),
                    category: "Apps".into(),
                    subdir: "Apps".into(),
                    restorable: true,
                    restore_note: "x".into(),
                    kind: EntryKind::BuiltIn,
                    target_name: None,
                    original_path: None,
                    needs_admin: false,
                },
            ],
        };
        save_manifest(&snap, &manifest).unwrap();

        let snaps = discover_snapshots(&root);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].size_bytes, 123_456);
        assert_eq!(snaps[0].manifest.items.len(), 1);
        assert_eq!(snaps[0].manifest.items[0].id, "good");

        // Direct delete_entry_from_snapshot on an injected unsafe subdir must refuse & preserve victim
        let mut fake = SnapshotInfo {
            snapshot_dir: snap.clone(),
            display_name: "Backup_Sec".into(),
            manifest,
            size_bytes: 0,
            encrypted: false,
            incomplete: false,
            winget_packages: vec![],
            scoop_packages: vec![],
            choco_packages: vec![],
        };
        assert!(delete_entry_from_snapshot(&mut fake, 0).is_err());
        assert!(victim.join("important.txt").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn incomplete_marker_sets_flag_and_combo_label_across_languages() {
        let base = std::env::temp_dir().join(format!("disc_inc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let snap = root.join("Backup_2026-12-03_090000");
        fs::create_dir_all(&snap).unwrap();
        fs::write(snap.join(".backup_in_progress"), b"pid=1").unwrap();
        save_manifest(
            &snap,
            &Manifest {
                schema_version: 2,
                created_at: "2026-12-03T09:00:00".into(),
                hostname: "PC".into(),
                username: "User".into(),
                encrypted: false,
                total_bytes: Some(512),
                file_count: Some(1),
                fingerprint: None,
                items: Vec::new(),
            },
        )
        .unwrap();

        let snaps = discover_snapshots(&root);
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].incomplete);
        for lang in Lang::ALL {
            let lbl = snaps[0].combo_label_lang(lang);
            assert!(lbl.starts_with(tr(lang, K::IncompleteTag)));
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn compare_snapshots_report_tracks_added_removed_encryption_and_identical() {
        let entry = |id: &str, name: &str| ManifestEntry {
            id: id.into(),
            display: name.into(),
            category: "Dev".into(),
            subdir: format!("Dev\\{id}"),
            restorable: true,
            restore_note: "copy".into(),
            kind: EntryKind::BuiltIn,
            target_name: None,
            original_path: None,
            needs_admin: false,
        };
        let a = SnapshotInfo {
            snapshot_dir: PathBuf::from(r"D:\Bk\SnapA"),
            display_name: "SnapA".into(),
            manifest: Manifest {
                schema_version: 2,
                created_at: "2026-12-01T10:00:00".into(),
                hostname: "HOST".into(),
                username: "Alice".into(),
                encrypted: false,
                total_bytes: Some(4096),
                file_count: Some(2),
                fingerprint: None,
                items: vec![entry("ssh", "SSH Keys"), entry("git", "Git Config")],
            },
            size_bytes: 4096,
            encrypted: false,
            incomplete: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };
        let b = SnapshotInfo {
            snapshot_dir: PathBuf::from(r"D:\Bk\SnapB"),
            display_name: "SnapB".into(),
            manifest: Manifest {
                schema_version: 2,
                created_at: "2026-12-02T10:00:00".into(),
                hostname: "HOST".into(),
                username: "Alice".into(),
                encrypted: true,
                total_bytes: Some(8192),
                file_count: Some(2),
                fingerprint: None,
                items: vec![entry("ssh", "SSH Keys"), entry("vscode", "VS Code")],
            },
            size_bytes: 8192,
            encrypted: true,
            incomplete: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };
        let rep = compare_snapshots_report(&a, &b, Lang::En);
        assert!(rep.contains("SnapA") && rep.contains("SnapB"));
        assert!(rep.contains("vscode"));
        assert!(rep.contains("git"));

        let same = compare_snapshots_report(&a, &a, Lang::Vi);
        assert!(same.contains("SnapA"));
    }

    #[test]
    fn clean_root_input_and_prune_zero_keep_and_ntfs_junction_skip() {
        assert_eq!(clean_root_input(r#" "D:" "#), PathBuf::from(r"D:\"));
        assert_eq!(clean_root_input(""), PathBuf::new());
        assert_eq!(
            clean_root_input(r"  E:\Backups\Work  "),
            PathBuf::from(r"E:\Backups\Work")
        );

        let base = std::env::temp_dir().join(format!("disc_junc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let target_snap = base.join("outside_snap");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&target_snap).unwrap();
        save_manifest(
            &target_snap,
            &Manifest {
                created_at: "2026-12-03T10:00:00".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let real_snap = root.join("Backup_2026-12-03_100000");
        fs::create_dir_all(real_snap.join("Dev")).unwrap();
        fs::write(real_snap.join("Dev").join("a.bin"), b"1234567").unwrap();
        // v1 manifest without total_bytes falls back to dir_size
        save_manifest(
            &real_snap,
            &Manifest {
                schema_version: 1,
                created_at: "2026-12-03T10:00:00".into(),
                items: vec![ManifestEntry {
                    id: "dev".into(),
                    display: "Dev".into(),
                    category: "Dev".into(),
                    subdir: "Dev".into(),
                    restorable: true,
                    restore_note: "copy".into(),
                    kind: EntryKind::BuiltIn,
                    target_name: None,
                    original_path: None,
                    needs_admin: false,
                }],
                ..Default::default()
            },
        )
        .unwrap();

        let junc = root.join("LinkedSnap");
        let mk = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc.to_string_lossy(),
                &target_snap.to_string_lossy(),
            ])
            .output()
            .expect("mklink");
        let made_junc = mk.status.success();

        let snaps = discover_snapshots(&root);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].display_name, "Backup_2026-12-03_100000");
        assert!(snaps[0].size_bytes >= 7);

        // Also ensure scanning %LOCALAPPDATA% skips the built-in "Application Data" junction cleanly
        let _ = discover_snapshots(&crate::win::appdata_local());

        // keep_last_n == 0 keeps everything
        assert!(prune_old_snapshots(&root, 0).is_empty());
        assert!(real_snap.exists());

        if made_junc {
            let _ = fs::remove_dir(&junc);
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn update_custom_entry_target_lang_validates_and_saves() {
        let base = std::env::temp_dir().join(format!("disc_upd_tgt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let snap_dir = base.join("Snap1");
        fs::create_dir_all(&snap_dir).unwrap();
        let entry = ManifestEntry {
            id: "custom::0".into(),
            display: "Custom".into(),
            category: "Custom".into(),
            subdir: "Custom\\0".into(),
            restorable: true,
            restore_note: "restore".into(),
            kind: EntryKind::CustomPath,
            target_name: Some("Tools".into()),
            original_path: Some(r"C:\OldTools".into()),
            needs_admin: false,
        };
        let manifest = Manifest {
            schema_version: 2,
            created_at: "2026-12-03T10:00:00".into(),
            items: vec![entry],
            ..Default::default()
        };
        save_manifest(&snap_dir, &manifest).unwrap();
        let mut snap = SnapshotInfo {
            snapshot_dir: snap_dir.clone(),
            display_name: "Snap1".into(),
            manifest,
            size_bytes: 0,
            encrypted: false,
            incomplete: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };
        assert!(update_custom_entry_target_lang(&mut snap, 0, "   ", Lang::En).is_err());
        update_custom_entry_target_lang(&mut snap, 0, r" D:\NewTools ", Lang::En).unwrap();
        assert_eq!(
            snap.manifest.items[0].original_path.as_deref(),
            Some(r"D:\NewTools")
        );
        let reloaded = discover_snapshots(&base);
        assert_eq!(
            reloaded[0].manifest.items[0].original_path.as_deref(),
            Some(r"D:\NewTools")
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn is_same_drive_with_os_handles_drives_long_prefix_and_unc() {
        assert!(is_same_drive_with_os(
            Path::new(r"C:\Users\Admin\Documents"),
            Some(b'C')
        ));
        assert!(is_same_drive_with_os(
            Path::new(r"c:/Backups/Snap"),
            Some(b'C')
        ));
        assert!(is_same_drive_with_os(
            Path::new(r"\\?\C:\RustRestore Backups"),
            Some(b'C')
        ));
        assert!(!is_same_drive_with_os(
            Path::new(r"D:\RustRestore Backups"),
            Some(b'C')
        ));
        assert!(is_same_drive_with_os(Path::new(r"D:\Backups"), Some(b'D')));
        assert!(!is_same_drive_with_os(
            Path::new(r"\\server\share\Backups"),
            Some(b'C')
        ));
        assert!(!is_same_drive_with_os(
            Path::new(r"\\?\UNC\server\share\Backups"),
            Some(b'C')
        ));
        assert!(!is_same_drive_with_os(Path::new(""), Some(b'C')));
        assert!(!is_same_drive_with_os(Path::new(r"C:\Backups"), None));
    }

    #[test]
    fn is_cloud_synced_path_detects_common_providers_without_false_positives() {
        for p in [
            r"C:\Users\Admin\OneDrive\Documents",
            r"C:\Users\Admin\OneDrive - Contoso\Backups",
            r"C:\Users\Admin\OneDrive-Work\Backups",
            r"D:\Dropbox\RustRestore Backups",
            r"C:\Users\Alice\Dropbox (Personal)\Backups",
            r"G:\My Drive\Backups",
            r"C:\Users\Bob\Google Drive\Backups",
            r"C:\Users\Bob\GoogleDrive\Backups",
            r"C:\Users\Bob\iCloudDrive\iCloud\Backups",
            r"C:\Users\Bob\iCloud Drive\Backups",
            r"D:\MEGA\Backups",
            r"D:\Nextcloud\Backups",
            r"D:\ownCloud\Backups",
            r"C:\Users\Bob\Box Sync\Backups",
        ] {
            assert!(is_cloud_synced_path(Path::new(p)), "expected cloud: {p}");
        }
        for p in [
            r"D:\RustRestore Backups",
            r"C:\Users\Admin\AppData\Local\RustRestore Backups",
            r"C:\Users\Admin\Documents\Backups",
            r"D:\OneDriveTemp\Backups",
            r"D:\MyMegaProject\Backups",
        ] {
            assert!(!is_cloud_synced_path(Path::new(p)), "unexpected cloud: {p}");
        }
    }

    #[test]
    fn select_default_backup_fallback_avoids_documents_and_cloud() {
        // Prefers first non-cloud secondary drive.
        let picked = select_default_backup_fallback_from(
            [
                PathBuf::from(r"D:\OneDrive"),
                PathBuf::from(r"E:\"),
                PathBuf::from(r"F:\"),
            ],
            Path::new(r"C:\Users\Admin\AppData\Local"),
            Some(Path::new(r"C:\Users\Admin\Documents")),
            Some(Path::new(r"C:\")),
        );
        assert_eq!(picked, PathBuf::from(r"E:\RustRestore Backups"));

        // Falls back to LOCALAPPDATA (outside Documents) when no secondary drive exists.
        let local_pick = select_default_backup_fallback_from(
            std::iter::empty(),
            Path::new(r"C:\Users\Admin\AppData\Local"),
            Some(Path::new(r"C:\Users\Admin\Documents")),
            Some(Path::new(r"C:\")),
        );
        assert_eq!(
            local_pick,
            PathBuf::from(r"C:\Users\Admin\AppData\Local\RustRestore Backups")
        );

        // Falls back to system drive root if LOCALAPPDATA itself is redirected into Documents or OneDrive.
        let docs_redirect = select_default_backup_fallback_from(
            std::iter::empty(),
            Path::new(r"C:\Users\Admin\Documents\RedirectedLocal"),
            Some(Path::new(r"C:\Users\Admin\Documents")),
            Some(Path::new(r"C:\")),
        );
        assert_eq!(docs_redirect, PathBuf::from(r"C:\RustRestore Backups"));

        let cloud_redirect = select_default_backup_fallback_from(
            std::iter::empty(),
            Path::new(r"C:\Users\Admin\OneDrive - Contoso\Local"),
            Some(Path::new(r"C:\Users\Admin\Documents")),
            Some(Path::new(r"C:\")),
        );
        assert_eq!(cloud_redirect, PathBuf::from(r"C:\RustRestore Backups"));
    }
}
