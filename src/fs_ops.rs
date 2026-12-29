use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::i18n::{fmt_badge_files, fmt_trace_ext_one_type, tr, Lang, K};
use crate::theme::CellTone;
use crate::win::{to_long_path, CancelToken};

pub const CACHE_DIR_EXCLUDES: &[&str] = &[
    "cache",
    "code cache",
    "gpucache",
    "dawncache",
    "dawngraphitecache",
    "dawnwebgpucache",
    "grshadercache",
    "shadercache",
    "crashpad",
    "cacheddata",
    "cachedextensions",
    "cachedextensionvsixs",
    "cachestorage",
    "blob_storage",
    "service worker",
    "temp",
    "tmp",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    #[default]
    Full,
    Incremental,
}

#[derive(Clone)]
pub struct CopyOptions<'a> {
    pub exclude_dirs: &'a [&'a str],
    pub exclude_exts: &'a [&'a str],
    pub exclude_rel_paths: &'a HashSet<String>,
    pub rel_prefix: &'a str,
    pub mode: CopyMode,
    pub mirror: bool,
    pub cancel: Option<&'a CancelToken>,
}

impl Default for CopyOptions<'_> {
    fn default() -> Self {
        static EMPTY_SET: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        Self {
            exclude_dirs: &[],
            exclude_exts: &[],
            exclude_rel_paths: EMPTY_SET.get_or_init(HashSet::new),
            rel_prefix: "",
            mode: CopyMode::Full,
            mirror: false,
            cancel: None,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct CopyStats {
    pub files: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub unchanged: usize,
    pub pruned: usize,
    pub cancelled: bool,
    pub errors: Vec<String>,
}

impl CopyStats {
    pub fn merge(&mut self, other: CopyStats) {
        self.files += other.files;
        self.bytes += other.bytes;
        self.skipped += other.skipped;
        self.unchanged += other.unchanged;
        self.pruned += other.pruned;
        self.cancelled |= other.cancelled;
        self.errors.extend(other.errors);
    }
}

#[derive(Debug, Default, Clone)]
pub struct QuickProbe {
    pub exists: bool,
    pub files: usize,
    pub bytes: u64,
    pub truncated: bool,
}

impl QuickProbe {
    pub fn format_badge(&self) -> String {
        self.format_badge_lang(Lang::En)
    }

    pub fn format_badge_lang(&self, lang: Lang) -> String {
        if !self.exists {
            return tr(lang, K::BadgeNotFound).to_string();
        }
        if self.files == 0 && !self.truncated {
            return tr(lang, K::BadgeEmpty).to_string();
        }
        fmt_badge_files(lang, self.files, self.truncated, &format_bytes(self.bytes))
    }

    pub fn badge_tone(&self) -> CellTone {
        if !self.exists || (self.files == 0 && !self.truncated) {
            CellTone::Muted
        } else if self.files > 0 || self.truncated {
            CellTone::Green
        } else {
            CellTone::Text
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
pub const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
pub const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
/// Base tag for Cloud Files filter placeholders (`0x9000_001A`..=`0x9000_F01A`).
pub const IO_REPARSE_TAG_CLOUD_BASE: u32 = 0x9000_001A;
/// Mask stripping the 4-bit version nibble of `IO_REPARSE_TAG_CLOUD*` tags.
pub const IO_REPARSE_TAG_CLOUD_MASK: u32 = 0xFFFF_0FFF;

/// Classification of a filesystem entry's reparse-point / cloud-placeholder status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReparseKind {
    None,
    CloudPlaceholder { dehydrated: bool },
    SymlinkOrJunction,
}

pub fn is_cloud_reparse_tag(tag: u32) -> bool {
    (tag & IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD_BASE
}

pub fn is_dehydrated_attrs(file_attributes: u32) -> bool {
    (file_attributes & (FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)) != 0
}

/// Pure classifier mapping Win32 file attributes + `WIN32_FIND_DATAW.dwReserved0` tag to [`ReparseKind`].
pub fn classify_reparse_tag(file_attributes: u32, reparse_tag: u32) -> ReparseKind {
    if is_dehydrated_attrs(file_attributes) {
        if (file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0
            || is_cloud_reparse_tag(reparse_tag)
        {
            return ReparseKind::CloudPlaceholder { dehydrated: true };
        }
        return ReparseKind::SymlinkOrJunction;
    }
    if (file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
        return ReparseKind::None;
    }
    if is_cloud_reparse_tag(reparse_tag) {
        ReparseKind::CloudPlaceholder { dehydrated: false }
    } else {
        ReparseKind::SymlinkOrJunction
    }
}

#[cfg(windows)]
fn read_reparse_tag_win(path: &Path) -> Option<u32> {
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};

    struct FindHandleGuard(HANDLE);
    impl Drop for FindHandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is a valid search handle returned by `FindFirstFileW`
                // and is closed exactly once when the guard drops.
                unsafe {
                    FindClose(self.0);
                }
            }
        }
    }

    let long = to_long_path(path);
    let s = long.to_string_lossy();
    // `FindFirstFileW` rejects trailing separators on non-root paths.
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return None;
    }
    let wide = crate::win::to_wide(trimmed);
    // SAFETY: `WIN32_FIND_DATAW` is a plain-old-data Win32 struct valid when zero-initialized.
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    // SAFETY: `wide` is NUL-terminated and `data` is a valid writable `WIN32_FIND_DATAW`.
    let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut data) };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return None;
    }
    let _guard = FindHandleGuard(handle);
    Some(data.dwReserved0)
}

/// Inspect whether `path` is a normal entry, a cloud placeholder (hydrated vs dehydrated),
/// or a symlink/junction/unknown reparse point.
pub fn inspect_reparse_point(path: &Path, meta: &fs::Metadata) -> ReparseKind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let attrs = meta.file_attributes();
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0 && !is_dehydrated_attrs(attrs) {
            return ReparseKind::None;
        }
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
            return classify_reparse_tag(attrs, 0);
        }
        let Some(tag) = read_reparse_tag_win(path) else {
            // Fail closed when the tag cannot be queried unless recall flags already
            // identify a dehydrated cloud placeholder.
            return if is_dehydrated_attrs(attrs) {
                ReparseKind::CloudPlaceholder { dehydrated: true }
            } else {
                ReparseKind::SymlinkOrJunction
            };
        };
        classify_reparse_tag(attrs, tag)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        if meta.file_type().is_symlink() {
            ReparseKind::SymlinkOrJunction
        } else {
            ReparseKind::None
        }
    }
}

fn is_recall_on_open(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (meta.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_OPEN) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceSkipReason {
    SymlinkOrJunction,
    DehydratedCloud,
}

fn should_skip_reparse_source(path: &Path, meta: &fs::Metadata) -> Option<SourceSkipReason> {
    match inspect_reparse_point(path, meta) {
        ReparseKind::None => None,
        ReparseKind::SymlinkOrJunction => Some(SourceSkipReason::SymlinkOrJunction),
        ReparseKind::CloudPlaceholder { dehydrated: false } => None,
        ReparseKind::CloudPlaceholder { dehydrated: true } => {
            // Cloud Files sets RECALL_ON_DATA_ACCESS on directories that merely contain
            // one or more cloud-only children; descend so hydrated siblings are still backed up
            // while individual dehydrated files (and RECALL_ON_OPEN dirs) are skipped cleanly.
            if meta.is_dir() && !is_recall_on_open(meta) {
                None
            } else {
                Some(SourceSkipReason::DehydratedCloud)
            }
        }
    }
}

pub fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn looks_like_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    s.contains('\\') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

fn normalized_components(path: &Path, case_insensitive: bool) -> Vec<String> {
    let raw = path.to_string_lossy();
    let stripped = if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
    {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        rest.to_string()
    } else {
        raw.to_string()
    };
    let is_unc = stripped.starts_with(r"\\") || stripped.starts_with("//");
    let norm = stripped.replace('\\', "/");
    let mut parts: Vec<String> = Vec::new();
    if is_unc {
        parts.push("//".to_string());
    } else if norm.starts_with('/') {
        parts.push("/".to_string());
    }
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = parts.last() {
                let is_root_anchor = last == "//"
                    || last == "/"
                    || (parts.len() == 1
                        && last.len() == 2
                        && last.as_bytes()[0].is_ascii_alphabetic()
                        && last.as_bytes()[1] == b':');
                if !is_root_anchor {
                    parts.pop();
                }
            }
            continue;
        }
        let item = if case_insensitive {
            seg.to_ascii_lowercase()
        } else {
            seg.to_string()
        };
        parts.push(item);
    }
    parts
}

/// Returns `true` if `candidate` is the same path as `root` or strictly nested inside `root`.
///
/// Compares normalized path components (handling `\\?\` prefixes, slash differences, `.`/`..`,
/// and case-insensitivity on Windows paths) so `C:\Backup2` never false-matches `C:\Backup`.
pub fn is_same_or_inside(candidate: &Path, root: &Path) -> bool {
    if candidate.as_os_str().is_empty() || root.as_os_str().is_empty() {
        return false;
    }
    let cand_s = candidate.to_string_lossy();
    let root_s = root.to_string_lossy();
    let case_insensitive =
        cfg!(windows) || looks_like_windows_path(&cand_s) || looks_like_windows_path(&root_s);
    let cand_parts = normalized_components(candidate, case_insensitive);
    let root_parts = normalized_components(root, case_insensitive);
    if root_parts.is_empty() || cand_parts.len() < root_parts.len() {
        return false;
    }
    cand_parts[..root_parts.len()] == root_parts[..]
}

fn matches_ignore(name: &str, ignores: &[&str]) -> bool {
    ignores.iter().any(|ex| name.eq_ignore_ascii_case(ex))
}

/// Fast bounded probe for UI display so large folders don't block startup.
pub fn probe_path(path: &Path, exclude_dirs: &[&str], max_entries: usize) -> QuickProbe {
    probe_path_excluding_root(path, exclude_dirs, max_entries, None)
}

/// Fast bounded probe that also skips any subtree contained in `exclude_root`.
pub fn probe_path_excluding_root(
    path: &Path,
    exclude_dirs: &[&str],
    max_entries: usize,
    exclude_root: Option<&Path>,
) -> QuickProbe {
    if exclude_root.is_some_and(|er| is_same_or_inside(path, er)) {
        return QuickProbe::default();
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return QuickProbe::default();
    };
    if should_skip_reparse_source(path, &meta).is_some() {
        return QuickProbe::default();
    }
    if meta.is_file() {
        return QuickProbe {
            exists: true,
            files: 1,
            bytes: meta.len(),
            truncated: false,
        };
    }
    let mut probe = QuickProbe {
        exists: true,
        ..Default::default()
    };
    let mut seen = 0usize;
    probe_dir_inner(
        path,
        exclude_dirs,
        max_entries,
        exclude_root,
        &mut seen,
        &mut probe,
    );
    probe
}

fn probe_dir_inner(
    dir: &Path,
    exclude_dirs: &[&str],
    max_entries: usize,
    exclude_root: Option<&Path>,
    seen: &mut usize,
    probe: &mut QuickProbe,
) {
    let entries = match fs::read_dir(to_long_path(dir)) {
        Ok(e) => e,
        Err(_) => {
            probe.truncated = true;
            return;
        }
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if exclude_root.is_some_and(|er| is_same_or_inside(&p, er)) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(to_long_path(&p)) else {
            probe.truncated = true;
            continue;
        };
        if should_skip_reparse_source(&p, &meta).is_some() {
            continue;
        }
        if meta.is_dir() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if matches_ignore(name, exclude_dirs) {
                    continue;
                }
            }
            if *seen >= max_entries {
                probe.truncated = true;
                return;
            }
            *seen += 1;
            probe_dir_inner(&p, exclude_dirs, max_entries, exclude_root, seen, probe);
            if probe.truncated {
                return;
            }
        } else if meta.is_file() {
            if *seen >= max_entries {
                probe.truncated = true;
                return;
            }
            *seen += 1;
            probe.files += 1;
            probe.bytes += meta.len();
        }
    }
}

fn is_coarse_mtime_fs(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
        let abs = path.to_path_buf();
        let Some(root) = abs.components().next().map(|c| {
            let mut s = c.as_os_str().to_string_lossy().to_string();
            if !s.ends_with('\\') {
                s.push('\\');
            }
            s
        }) else {
            return false;
        };
        if root.starts_with('\\') && !root.starts_with(r"\\?\") {
            return false;
        }
        let root_w = crate::win::to_wide(&root);
        let mut fs_name = [0u16; 32];
        // SAFETY: `root_w` is NUL-terminated; `fs_name` receives the filesystem name.
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };
        if ok != 0 {
            let name = crate::win::from_wide_buf(&fs_name).to_ascii_uppercase();
            return name.starts_with("FAT") || name == "EXFAT";
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    false
}

/// Check whether `dst` already matches `src` by size and modified timestamp.
/// Uses exact timestamps on NTFS/ReFS (preventing silent skips of same-second,
/// same-size edits) and a 2s tolerance on FAT/exFAT volumes.
fn is_file_unchanged(src_meta: &fs::Metadata, dst: &Path) -> bool {
    let long_dst = to_long_path(dst);
    let Ok(dst_meta) = fs::symlink_metadata(&long_dst) else {
        return false;
    };
    if is_reparse_point(&dst_meta) || !dst_meta.is_file() || src_meta.len() != dst_meta.len() {
        return false;
    }
    let (Ok(sm), Ok(dm)) = (src_meta.modified(), dst_meta.modified()) else {
        return false;
    };
    let diff = sm
        .duration_since(dm)
        .or_else(|_| dm.duration_since(sm))
        .unwrap_or(Duration::MAX);
    let tol = if is_coarse_mtime_fs(dst) {
        Duration::from_secs(2)
    } else {
        Duration::ZERO
    };
    diff <= tol
}

fn copy_single_file(
    src: &Path,
    dst: &Path,
    src_meta: &fs::Metadata,
    opts: &CopyOptions<'_>,
    stats: &mut CopyStats,
    on_progress: &mut dyn FnMut(&CopyStats),
) {
    if opts.cancel.is_some_and(CancelToken::is_cancelled) {
        stats.cancelled = true;
        return;
    }
    if opts.mode == CopyMode::Incremental && is_file_unchanged(src_meta, dst) {
        stats.unchanged += 1;
        return;
    }
    let long_src = to_long_path(src);
    let long_dst = to_long_path(dst);
    if let Ok(dst_meta) = fs::symlink_metadata(&long_dst) {
        if is_reparse_point(&dst_meta) {
            stats.errors.push(format!(
                "{}: refusing to overwrite symlink/junction destination",
                dst.display()
            ));
            return;
        }
        if dst_meta.is_dir() {
            if let Err(e) = fs::remove_dir_all(&long_dst) {
                stats.errors.push(format!("{}: {}", dst.display(), e));
                return;
            }
        }
    }
    if let Some(parent) = long_dst.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            stats.errors.push(format!("{}: {}", parent.display(), e));
            return;
        }
    }
    let mut res = fs::copy(&long_src, &long_dst);
    if let Err(ref e) = res {
        if e.kind() == std::io::ErrorKind::PermissionDenied && long_dst.exists() {
            if let Ok(m) = fs::metadata(&long_dst) {
                let mut perms = m.permissions();
                if perms.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    if fs::set_permissions(&long_dst, perms).is_ok() {
                        res = fs::copy(&long_src, &long_dst);
                    }
                }
            }
        }
    }
    match res {
        Ok(bytes) => {
            if let Ok(mtime) = src_meta.modified() {
                if let Ok(f) = fs::File::options().write(true).open(&long_dst) {
                    let _ = f.set_modified(mtime);
                } else if let Ok(m) = fs::metadata(&long_dst) {
                    if m.permissions().readonly() {
                        let mut writable = m.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        writable.set_readonly(false);
                        if fs::set_permissions(&long_dst, writable).is_ok() {
                            if let Ok(f) = fs::File::options().write(true).open(&long_dst) {
                                let _ = f.set_modified(mtime);
                            }
                            let _ = fs::set_permissions(&long_dst, m.permissions());
                        }
                    }
                }
            }
            stats.files += 1;
            stats.bytes += bytes;
            on_progress(stats);
        }
        Err(e) => stats
            .errors
            .push(format!("{} -> {}: {}", src.display(), dst.display(), e)),
    }
}

/// Copy a file or directory tree safely, skipping junctions/symlinks and optional excluded subdirs/extensions.
#[cfg(test)]
pub fn copy_path(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
) -> CopyStats {
    copy_path_with_mode(src, dst, exclude_dirs, exclude_exts, CopyMode::Full)
}

pub const MAX_SUBTREE_DEPTH: u8 = 4; // depth 0 = root item -> depths 1..=4 = 5 levels max

/// Decision whether a directory at `current_depth` should allow further inline tree expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceDecision {
    Expandable,
    StopLeaf(Option<String>),
}

pub fn normalize_rel_key(rel: &str) -> String {
    rel.trim_matches(['/', '\\'])
        .replace('\\', "/")
        .to_ascii_lowercase()
}

fn is_version_dirname(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
        && bytes.iter().any(|b| b.is_ascii_digit())
}

fn is_chrome_ext_id(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

fn is_steam_id_dir(name: &str) -> bool {
    name.len() >= 15 && name.starts_with("7656119") && name.bytes().all(|b| b.is_ascii_digit())
}

fn is_homogeneous_app_blob_dir(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    matches!(
        low.as_str(),
        ".git"
            | "objects"
            | "node_modules"
            | "__pycache__"
            | "target"
            | "site-packages"
            | "savegames"
            | "saves"
            | "screenshots"
            | "indexeddb"
            | "local storage"
            | "session storage"
            | "local extension settings"
            | "sync extension settings"
            | "databases"
            | "leveldb"
            | "blob_storage"
            | "shadercache"
            | "crashdumps"
            | "logs"
            | "webstorage"
    ) || is_chrome_ext_id(&low)
        || is_steam_id_dir(&low)
}

fn scan_dir_homogeneity(
    dir: &Path,
    exclude_dirs: &[&str],
    limit: usize,
) -> (
    usize,
    usize,
    Vec<std::path::PathBuf>,
    HashMap<String, usize>,
) {
    let mut subdirs = 0usize;
    let mut files = 0usize;
    let mut sub_paths = Vec::new();
    let mut ext_counts: HashMap<String, usize> = HashMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0, sub_paths, ext_counts);
    };
    for (idx, entry) in entries.flatten().enumerate() {
        if idx >= limit {
            break;
        }
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if should_skip_reparse_source(&p, &meta).is_some() {
            continue;
        }
        if meta.is_dir() {
            if let Some(n) = entry.file_name().to_str() {
                if matches_ignore(n, exclude_dirs) {
                    continue;
                }
            }
            subdirs += 1;
            sub_paths.push(p);
        } else if meta.is_file() {
            files += 1;
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            *ext_counts.entry(ext).or_insert(0) += 1;
        }
    }
    (subdirs, files, sub_paths, ext_counts)
}

/// Smart trace classifier: enforces max 5 tree levels and skips tracing deeper into homogeneous 1-app data blobs.
#[cfg(test)]
pub fn inspect_dir_trace(dir: &Path, exclude_dirs: &[&str], current_depth: u8) -> TraceDecision {
    inspect_dir_trace_lang(dir, exclude_dirs, current_depth, Lang::En)
}

/// Localized smart trace classifier: enforces max 5 tree levels and skips tracing deeper into homogeneous 1-app data blobs.
pub fn inspect_dir_trace_lang(
    dir: &Path,
    exclude_dirs: &[&str],
    current_depth: u8,
    lang: Lang,
) -> TraceDecision {
    if current_depth >= MAX_SUBTREE_DEPTH {
        return TraceDecision::StopLeaf(None);
    }
    if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
        if is_homogeneous_app_blob_dir(name) {
            return TraceDecision::StopLeaf(Some(tr(lang, K::TraceAppDataSkip).to_string()));
        }
    }

    let (subdirs, files, sub_paths, ext_counts) = scan_dir_homogeneity(dir, exclude_dirs, 120);
    if subdirs == 0 && files == 0 {
        return TraceDecision::StopLeaf(None);
    }

    if subdirs == 0 {
        if files <= 1 {
            return TraceDecision::StopLeaf(None);
        }
        if let Some((dom_ext, &dom_count)) = ext_counts.iter().max_by_key(|(_, &c)| c) {
            let pct = dom_count * 100 / files;
            if (files >= 4 && pct >= 85) || (files > 20 && pct >= 70) {
                let lbl = if dom_ext.is_empty() {
                    tr(lang, K::TraceOneDataType).to_string()
                } else {
                    fmt_trace_ext_one_type(lang, dom_ext)
                };
                return TraceDecision::StopLeaf(Some(lbl));
            }
        }
        return TraceDecision::Expandable;
    }

    // Subdirs exist: if sampled subdirs are purely version/single-type shards of one app, skip tracing deeper.
    if files == 0 && subdirs <= 8 && !sub_paths.is_empty() {
        let all_homogeneous = sub_paths.iter().all(|sp| {
            let ver = sp
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_version_dirname);
            if ver {
                return true;
            }
            let (c_sub, c_files, _, c_exts) = scan_dir_homogeneity(sp, exclude_dirs, 24);
            c_sub == 0
                && c_files >= 3
                && c_exts
                    .values()
                    .max()
                    .is_some_and(|&m| m * 100 / c_files >= 90)
        });
        if all_homogeneous {
            return TraceDecision::StopLeaf(Some(tr(lang, K::TraceOneDataTypeSkip).to_string()));
        }
    }

    TraceDecision::Expandable
}

/// Copy a file or directory tree using Full or Incremental (delta) copy mode.
pub fn copy_path_with_mode(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    mode: CopyMode,
) -> CopyStats {
    let empty = HashSet::new();
    let opts = CopyOptions {
        exclude_dirs,
        exclude_exts,
        exclude_rel_paths: &empty,
        rel_prefix: "",
        mode,
        mirror: false,
        cancel: None,
    };
    copy_path_with_options(src, dst, &opts, &mut |_| {})
}

/// Copy a file or directory tree, skipping any normalized relative path in `exclude_rel_paths`.
#[cfg(test)]
pub fn copy_path_with_exclusions(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    exclude_rel_paths: &HashSet<String>,
    rel_prefix: &str,
    mode: CopyMode,
) -> CopyStats {
    let opts = CopyOptions {
        exclude_dirs,
        exclude_exts,
        exclude_rel_paths,
        rel_prefix,
        mode,
        mirror: false,
        cancel: None,
    };
    copy_path_with_options(src, dst, &opts, &mut |_| {})
}

/// Full-featured copy supporting cancellation, live progress callbacks, long paths, mtime preservation, and mirror pruning.
pub fn copy_path_with_options(
    src: &Path,
    dst: &Path,
    opts: &CopyOptions<'_>,
    on_progress: &mut dyn FnMut(&CopyStats),
) -> CopyStats {
    copy_path_with_options_excluding_root(src, dst, None, opts, on_progress)
}

/// Like [`copy_path_with_options`], but also skips any source path equal to or nested inside
/// `exclude_root` (preventing recursive self-backup when the backup folder lives under a source).
pub fn copy_path_with_options_excluding_root(
    src: &Path,
    dst: &Path,
    exclude_root: Option<&Path>,
    opts: &CopyOptions<'_>,
    on_progress: &mut dyn FnMut(&CopyStats),
) -> CopyStats {
    let mut stats = CopyStats::default();
    if opts.cancel.is_some_and(CancelToken::is_cancelled) {
        stats.cancelled = true;
        return stats;
    }
    let norm_prefix = normalize_rel_key(opts.rel_prefix);
    if !norm_prefix.is_empty() && opts.exclude_rel_paths.contains(&norm_prefix) {
        stats.skipped += 1;
        return stats;
    }
    if exclude_root.is_some_and(|er| is_same_or_inside(src, er)) {
        stats.skipped += 1;
        stats.errors.push(format!(
            "{}: skipped to prevent recursive self-backup",
            src.display()
        ));
        return stats;
    }

    let long_src = to_long_path(src);
    let meta = match fs::symlink_metadata(&long_src) {
        Ok(m) => m,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src.display(), e));
            return stats;
        }
    };

    if let Some(reason) = should_skip_reparse_source(src, &meta) {
        stats.skipped += 1;
        if reason == SourceSkipReason::DehydratedCloud {
            stats.errors.push(format!(
                "{}: skipped dehydrated cloud placeholder (download locally first)",
                src.display()
            ));
        }
        return stats;
    }

    if meta.is_file() {
        if let Some(ext) = src.extension().and_then(|e| e.to_str()) {
            if matches_ignore(ext, opts.exclude_exts) {
                stats.skipped += 1;
                return stats;
            }
        }
        copy_single_file(src, dst, &meta, opts, &mut stats, on_progress);
        return stats;
    }

    // Even when callers don't pass `exclude_root`, guard against copying a directory into itself.
    let effective_exclude = exclude_root.or_else(|| is_same_or_inside(dst, src).then_some(dst));
    copy_dir_inner(
        src,
        dst,
        effective_exclude,
        opts,
        &norm_prefix,
        &mut stats,
        on_progress,
    );
    stats
}

pub fn copy_selected_entries_with_options(
    src_dir: &Path,
    dst_dir: &Path,
    selected_names: &HashSet<String>,
    opts: &CopyOptions<'_>,
    on_progress: &mut dyn FnMut(&CopyStats),
) -> CopyStats {
    let mut stats = CopyStats::default();
    if opts.cancel.is_some_and(CancelToken::is_cancelled) {
        stats.cancelled = true;
        return stats;
    }
    let long_src = to_long_path(src_dir);
    let entries = match fs::read_dir(&long_src) {
        Ok(e) => e,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src_dir.display(), e));
            return stats;
        }
    };
    let norm_prefix = normalize_rel_key(opts.rel_prefix);
    let track_mirror = opts.mirror && opts.mode == CopyMode::Incremental;
    let mut kept_lower = HashSet::new();
    let self_exclude = is_same_or_inside(dst_dir, src_dir).then_some(dst_dir);

    for entry in entries.flatten() {
        if opts.cancel.is_some_and(CancelToken::is_cancelled) {
            stats.cancelled = true;
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !selected_names.contains(&name) {
            continue;
        }
        if track_mirror {
            kept_lower.insert(name.to_ascii_lowercase());
        }
        let sp = entry.path();
        let dp = dst_dir.join(&name);
        let child_rel = if norm_prefix.is_empty() {
            name.to_ascii_lowercase()
        } else {
            format!("{norm_prefix}/{}", name.to_ascii_lowercase())
        };
        let sub_opts = CopyOptions {
            rel_prefix: &child_rel,
            ..*opts
        };
        stats.merge(copy_path_with_options_excluding_root(
            &sp,
            &dp,
            self_exclude,
            &sub_opts,
            on_progress,
        ));
    }

    if track_mirror && !stats.cancelled && dst_dir.is_dir() {
        prune_unmatched_entries(&to_long_path(dst_dir), &kept_lower, opts.cancel, &mut stats);
    }
    stats
}

fn copy_dir_inner(
    src: &Path,
    dst: &Path,
    exclude_root: Option<&Path>,
    opts: &CopyOptions<'_>,
    cur_rel: &str,
    stats: &mut CopyStats,
    on_progress: &mut dyn FnMut(&CopyStats),
) {
    if opts.cancel.is_some_and(CancelToken::is_cancelled) {
        stats.cancelled = true;
        return;
    }
    if exclude_root.is_some_and(|er| is_same_or_inside(src, er)) {
        stats.skipped += 1;
        stats.errors.push(format!(
            "{}: skipped to prevent recursive self-backup",
            src.display()
        ));
        return;
    }
    let long_src = to_long_path(src);
    let long_dst = to_long_path(dst);
    if let Ok(dst_meta) = fs::symlink_metadata(&long_dst) {
        if is_reparse_point(&dst_meta) {
            stats.errors.push(format!(
                "{}: refusing to descend into symlink/junction destination",
                dst.display()
            ));
            return;
        }
        if dst_meta.is_file() {
            if let Err(e) = fs::remove_file(&long_dst) {
                stats.errors.push(format!("{}: {}", dst.display(), e));
                return;
            }
        }
    }
    if let Err(e) = fs::create_dir_all(&long_dst) {
        stats.errors.push(format!("{}: {}", dst.display(), e));
        return;
    }

    let entries = match fs::read_dir(&long_src) {
        Ok(e) => e,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src.display(), e));
            return;
        }
    };

    let track_mirror = opts.mirror && opts.mode == CopyMode::Incremental;
    let mut expected_lower = if track_mirror {
        Some(HashSet::<String>::new())
    } else {
        None
    };

    for entry in entries {
        if opts.cancel.is_some_and(CancelToken::is_cancelled) {
            stats.cancelled = true;
            return;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                stats.errors.push(format!("{}: {}", src.display(), e));
                // Disable pruning for this directory if source enumeration is incomplete.
                expected_lower = None;
                continue;
            }
        };

        let sp = entry.path();
        if exclude_root.is_some_and(|er| is_same_or_inside(&sp, er)) {
            stats.skipped += 1;
            stats.errors.push(format!(
                "{}: skipped to prevent recursive self-backup",
                sp.display()
            ));
            continue;
        }
        let dp = dst.join(entry.file_name());
        let name = entry.file_name().to_string_lossy().to_string();
        let lower_name = name.to_ascii_lowercase();
        let child_rel = if cur_rel.is_empty() {
            lower_name.clone()
        } else {
            format!("{cur_rel}/{lower_name}")
        };
        if opts.exclude_rel_paths.contains(&child_rel) {
            stats.skipped += 1;
            continue;
        }

        let meta = match fs::symlink_metadata(to_long_path(&sp)) {
            Ok(m) => m,
            Err(e) => {
                stats.errors.push(format!("{}: {}", sp.display(), e));
                expected_lower = None;
                continue;
            }
        };

        if let Some(reason) = should_skip_reparse_source(&sp, &meta) {
            stats.skipped += 1;
            if reason == SourceSkipReason::DehydratedCloud {
                // Keep any previously backed-up local copy during mirror sync.
                if let Some(ref mut exp) = expected_lower {
                    exp.insert(lower_name);
                }
                stats.errors.push(format!(
                    "{}: skipped dehydrated cloud placeholder (download locally first)",
                    sp.display()
                ));
            }
            continue;
        }

        if meta.is_dir() {
            if matches_ignore(&name, opts.exclude_dirs) {
                stats.skipped += 1;
                continue;
            }
            if let Some(ref mut exp) = expected_lower {
                exp.insert(lower_name);
            }
            copy_dir_inner(&sp, &dp, exclude_root, opts, &child_rel, stats, on_progress);
        } else if meta.is_file() {
            if let Some(ext) = sp.extension().and_then(|e| e.to_str()) {
                if matches_ignore(ext, opts.exclude_exts) {
                    stats.skipped += 1;
                    continue;
                }
            }
            if let Some(ref mut exp) = expected_lower {
                exp.insert(lower_name);
            }
            copy_single_file(&sp, &dp, &meta, opts, stats, on_progress);
        }
    }

    if let (Some(exp), false) = (expected_lower, stats.cancelled) {
        prune_unmatched_entries(&long_dst, &exp, opts.cancel, stats);
    }
}

fn prune_unmatched_entries(
    long_dst: &Path,
    expected_lower: &HashSet<String>,
    cancel: Option<&CancelToken>,
    stats: &mut CopyStats,
) {
    let Ok(dst_entries) = fs::read_dir(long_dst) else {
        return;
    };
    for ent in dst_entries.flatten() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            stats.cancelled = true;
            break;
        }
        let dname = ent.file_name().to_string_lossy().to_ascii_lowercase();
        if expected_lower.contains(&dname) {
            continue;
        }
        let dp = ent.path();
        let long_dp = to_long_path(&dp);
        let Ok(meta) = fs::symlink_metadata(&long_dp) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        let res = if meta.is_dir() {
            fs::remove_dir_all(&long_dp)
        } else {
            fs::remove_file(&long_dp)
        };
        if let Err(e) = res {
            if e.kind() == std::io::ErrorKind::PermissionDenied
                && !meta.is_dir()
                && meta.permissions().readonly()
            {
                let mut perms = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                if fs::set_permissions(&long_dp, perms).is_ok() && fs::remove_file(&long_dp).is_ok()
                {
                    stats.pruned += 1;
                    continue;
                }
            }
            stats.errors.push(format!("prune {}: {}", dp.display(), e));
        } else {
            stats.pruned += 1;
        }
    }
}

/// Full recursive directory byte size (skipping reparse points).
pub fn dir_size(path: &Path) -> u64 {
    dir_size_and_count(path).0
}

/// Recursive directory size and file count (skipping reparse points).
pub fn dir_size_and_count(path: &Path) -> (u64, usize) {
    let long = to_long_path(path);
    let Ok(meta) = fs::symlink_metadata(&long) else {
        return (0, 0);
    };
    if should_skip_reparse_source(path, &meta).is_some() {
        return (0, 0);
    }
    if meta.is_file() {
        return (meta.len(), 1);
    }
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    if let Ok(entries) = fs::read_dir(&long) {
        for entry in entries.flatten() {
            let (b, f) = dir_size_and_count(&entry.path());
            total_bytes += b;
            total_files += f;
        }
    }
    (total_bytes, total_files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_scales() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn copy_path_skips_excluded_dirs_and_exts() {
        let base = std::env::temp_dir().join(format!("backup_tool_test_{}", std::process::id()));
        let src = base.join("src");
        let dst = base.join("dst");
        let _ = fs::remove_dir_all(&base);

        fs::create_dir_all(src.join("Cache")).unwrap();
        fs::create_dir_all(src.join("keep")).unwrap();
        fs::write(src.join("Cache").join("junk.bin"), b"12345").unwrap();
        fs::write(src.join("keep").join("good.txt"), b"hello").unwrap();
        fs::write(src.join("keep").join("debug.log"), b"ignored").unwrap();

        let stats = copy_path(&src, &dst, CACHE_DIR_EXCLUDES, &["log"]);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.bytes, 5);
        assert!(!dst.join("Cache").exists());
        assert!(!dst.join("keep").join("debug.log").exists());
        assert!(dst.join("keep").join("good.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn format_bytes_covers_all_unit_thresholds() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(1024 * 1024 - 1), "1024 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(format_bytes(1_610_612_736), "1.50 GB");
    }

    #[test]
    fn probe_path_handles_missing_file_excluded_caches_and_truncation() {
        let base = std::env::temp_dir().join(format!("fs_ops_probe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let missing = probe_path(&base.join("does_not_exist"), CACHE_DIR_EXCLUDES, 100);
        assert!(!missing.exists);
        assert_eq!(missing.files, 0);
        assert!(!missing.truncated);
        assert_eq!(missing.format_badge(), "not found");

        let empty_dir = base.join("empty");
        fs::create_dir_all(&empty_dir).unwrap();
        let empty = probe_path(&empty_dir, CACHE_DIR_EXCLUDES, 100);
        assert!(empty.exists);
        assert_eq!(empty.files, 0);
        assert!(!empty.truncated);
        assert_eq!(empty.format_badge(), "empty");

        let single_file = base.join("single.bin");
        fs::write(&single_file, b"1234567").unwrap();
        let single = probe_path(&single_file, CACHE_DIR_EXCLUDES, 100);
        assert!(single.exists);
        assert_eq!(single.files, 1);
        assert_eq!(single.bytes, 7);
        assert!(!single.truncated);
        assert_eq!(single.format_badge(), "1 file, 7 B");

        let cached = base.join("with_caches");
        fs::create_dir_all(cached.join("Cache")).unwrap();
        fs::create_dir_all(cached.join("GPUCache")).unwrap();
        fs::create_dir_all(cached.join("keep")).unwrap();
        fs::write(cached.join("Cache").join("junk.dat"), b"1234567890").unwrap();
        fs::write(cached.join("GPUCache").join("shader.bin"), b"12345").unwrap();
        fs::write(cached.join("keep").join("a.txt"), b"abcd").unwrap();
        fs::write(cached.join("keep").join("b.txt"), b"efghij").unwrap();

        let probed_clean = probe_path(&cached, CACHE_DIR_EXCLUDES, 100);
        assert!(probed_clean.exists);
        assert_eq!(probed_clean.files, 2);
        assert_eq!(probed_clean.bytes, 10);
        assert!(!probed_clean.truncated);
        assert_eq!(probed_clean.format_badge(), "2 files, 10 B");

        let many = base.join("many");
        fs::create_dir_all(&many).unwrap();
        for i in 0..4 {
            fs::write(many.join(format!("f{}.txt", i)), b"12345").unwrap();
        }
        let truncated = probe_path(&many, &[], 2);
        assert!(truncated.exists);
        assert_eq!(truncated.files, 2);
        assert_eq!(truncated.bytes, 10);
        assert!(truncated.truncated);
        assert_eq!(truncated.format_badge(), "2+ files, +10 B");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_path_single_file_nested_dir_and_dir_size() {
        let base = std::env::temp_dir().join(format!("fs_ops_copy_size_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        assert_eq!(dir_size(&base.join("missing")), 0);

        let src_file = base.join("source.txt");
        let dst_file = base.join("nested_dst").join("copied.txt");
        fs::write(&src_file, b"hello1234").unwrap();
        assert_eq!(dir_size(&src_file), 9);

        let file_stats = copy_path(&src_file, &dst_file, &[], &[]);
        assert_eq!(file_stats.files, 1);
        assert_eq!(file_stats.bytes, 9);
        assert!(file_stats.errors.is_empty());
        assert_eq!(fs::read(&dst_file).unwrap(), b"hello1234");

        let src_tree = base.join("tree_src");
        let dst_tree = base.join("tree_dst");
        fs::create_dir_all(src_tree.join("sub").join("deep")).unwrap();
        fs::write(src_tree.join("root.txt"), b"abcdef").unwrap();
        fs::write(src_tree.join("sub").join("deep").join("leaf.bin"), b"1234").unwrap();

        let tree_stats = copy_path(&src_tree, &dst_tree, &[], &[]);
        assert_eq!(tree_stats.files, 2);
        assert_eq!(tree_stats.bytes, 10);
        assert!(tree_stats.errors.is_empty());
        assert_eq!(dir_size(&dst_tree), 10);

        let err_stats = copy_path(&base.join("no_such_src"), &base.join("err_dst"), &[], &[]);
        assert_eq!(err_stats.files, 0);
        assert_eq!(err_stats.errors.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn incremental_copy_skips_unchanged_and_copies_modified_and_selected() {
        let base = std::env::temp_dir().join(format!("fs_ops_inc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"alpha").unwrap();
        fs::write(src.join("sub").join("b.txt"), b"beta").unwrap();

        let first = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
        assert_eq!(first.files, 2);
        assert_eq!(first.unchanged, 0);

        let second = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
        assert_eq!(second.files, 0);
        assert_eq!(second.unchanged, 2);

        fs::write(src.join("a.txt"), b"alpha_changed").unwrap();
        fs::write(src.join("c.txt"), b"gamma").unwrap();
        let third = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
        assert_eq!(third.files, 2);
        assert_eq!(third.unchanged, 1);
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"alpha_changed");
        assert_eq!(fs::read(dst.join("c.txt")).unwrap(), b"gamma");

        let sel_dst = base.join("sel_dst");
        let picked = HashSet::from(["sub".to_string(), "c.txt".to_string()]);
        let empty = HashSet::new();
        let sel_opts = CopyOptions {
            exclude_dirs: &[],
            exclude_exts: &[],
            exclude_rel_paths: &empty,
            rel_prefix: "",
            mode: CopyMode::Full,
            mirror: false,
            cancel: None,
        };
        let sel =
            copy_selected_entries_with_options(&src, &sel_dst, &picked, &sel_opts, &mut |_| {});
        assert_eq!(sel.files, 2);
        assert!(!sel_dst.join("a.txt").exists());
        assert!(sel_dst.join("sub").join("b.txt").is_file());
        assert!(sel_dst.join("c.txt").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn nested_exclusions_and_smart_trace_decisions_work() {
        let base = std::env::temp_dir().join(format!("fs_ops_trace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1. Homogeneous blob directory (1 type .jpg photos) -> stops trace
        let photos = base.join("Photos");
        fs::create_dir_all(&photos).unwrap();
        for i in 0..8 {
            fs::write(photos.join(format!("img_{i}.jpg")), b"jpg").unwrap();
        }
        assert!(matches!(
            inspect_dir_trace(&photos, &[], 1),
            TraceDecision::StopLeaf(Some(_))
        ));

        // 2. App savegame dir by name -> stops trace
        let sg = base.join("Game").join("SaveGames");
        fs::create_dir_all(sg.join("Slot1")).unwrap();
        assert!(matches!(
            inspect_dir_trace(&sg, &[], 2),
            TraceDecision::StopLeaf(Some(_))
        ));

        // 3. Mixed directory at depth < 4 -> expandable; depth == 4 -> capped
        let proj = base.join("Projects");
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(proj.join("README.md"), b"doc").unwrap();
        assert_eq!(inspect_dir_trace(&proj, &[], 1), TraceDecision::Expandable);
        assert_eq!(
            inspect_dir_trace(&proj, &[], MAX_SUBTREE_DEPTH),
            TraceDecision::StopLeaf(None)
        );

        // 4. Relative nested exclusion skips only unchecked deep subtree
        fs::create_dir_all(proj.join("old").join("junk")).unwrap();
        fs::write(proj.join("src").join("main.rs"), b"fn main(){}").unwrap();
        fs::write(proj.join("old").join("junk").join("skip.bin"), b"0000").unwrap();
        let dst = base.join("out");
        let excl = HashSet::from([normalize_rel_key("old/junk")]);
        let stats = copy_path_with_exclusions(&proj, &dst, &[], &[], &excl, "", CopyMode::Full);
        assert!(dst.join("src").join("main.rs").is_file());
        assert!(dst.join("README.md").is_file());
        assert!(!dst.join("old").join("junk").exists());
        assert_eq!(stats.files, 2);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn mirror_pruning_and_cancel_token_behave_safely() {
        let base = std::env::temp_dir().join(format!("fs_ops_mirror_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("keep")).unwrap();
        fs::write(src.join("keep").join("doc.txt"), b"hello").unwrap();
        fs::write(src.join("gone.txt"), b"remove me later").unwrap();

        let empty = HashSet::new();
        let inc_mirror = CopyOptions {
            exclude_rel_paths: &empty,
            mode: CopyMode::Incremental,
            mirror: true,
            ..Default::default()
        };
        let s1 = copy_path_with_options(&src, &dst, &inc_mirror, &mut |_| {});
        assert_eq!(s1.files, 2);
        assert!(dst.join("gone.txt").is_file());

        fs::remove_file(src.join("gone.txt")).unwrap();
        fs::create_dir_all(dst.join("orphan_dir")).unwrap();
        fs::write(dst.join("orphan_dir").join("old.bin"), b"x").unwrap();

        let s2 = copy_path_with_options(&src, &dst, &inc_mirror, &mut |_| {});
        assert_eq!(s2.unchanged, 1);
        assert_eq!(s2.pruned, 2);
        assert!(!dst.join("gone.txt").exists());
        assert!(!dst.join("orphan_dir").exists());

        // Pre-cancelled token stops before copying and MUST NOT prune dst!
        let tok = CancelToken::new();
        tok.cancel();
        let canc_opts = CopyOptions {
            exclude_rel_paths: &empty,
            mode: CopyMode::Incremental,
            mirror: true,
            cancel: Some(&tok),
            ..Default::default()
        };
        let s3 = copy_path_with_options(&src, &dst, &canc_opts, &mut |_| {});
        assert!(s3.cancelled);
        assert!(dst.join("keep").join("doc.txt").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn windows_ntfs_junction_is_skipped_by_copy_size_and_probe() {
        let base = std::env::temp_dir().join(format!("rr_fs_junc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let secret_target = base.join("outside_target");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&secret_target).unwrap();
        fs::write(src.join("normal.txt"), b"12345").unwrap();
        fs::write(secret_target.join("secret.bin"), vec![0xABu8; 4096]).unwrap();

        let junc = src.join("loop_link");
        let mk = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc.to_string_lossy(),
                &secret_target.to_string_lossy(),
            ])
            .output()
            .expect("spawn mklink");
        if mk.status.success() {
            let stats = copy_path(&src, &dst, &[], &[]);
            assert_eq!(stats.files, 1);
            assert_eq!(stats.bytes, 5);
            assert!(!dst.join("loop_link").exists());

            assert_eq!(dir_size(&src), 5);
            let (tot_bytes, tot_files) = dir_size_and_count(&src);
            assert_eq!((tot_bytes, tot_files), (5, 1));

            let pr = probe_path(&src, &[], 100);
            assert_eq!(pr.files, 1);
            assert_eq!(pr.bytes, 5);

            // Unlink junction first before recursive remove
            let _ = fs::remove_dir(&junc);
        } else {
            // Restricted environments may deny FSCTL_SET_REPARSE_POINT; validate against Windows' built-in NTFS junction
            let os_junc = crate::win::appdata_local().join("Application Data");
            assert!(
                fs::symlink_metadata(&os_junc).is_ok_and(|m| is_reparse_point(&m)),
                "expected built-in Application Data NTFS reparse point when mklink /J is denied"
            );
            assert_eq!(dir_size(&os_junc), 0);
            let pr = probe_path(&os_junc, &[], 100);
            assert!(!pr.exists && pr.files == 0);
            let stats = copy_path(&os_junc, &dst.join("os_junc"), &[], &[]);
            assert_eq!(stats.files, 0);
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn incremental_updates_modified_file_and_skips_unmodified() {
        let base = std::env::temp_dir().join(format!("rr_fs_mod_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).unwrap();
        let f = src.join("data.txt");
        fs::write(&f, b"v1").unwrap();

        let s1 = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
        assert_eq!(s1.files, 1);
        assert_eq!(s1.unchanged, 0);

        // Overwrite with different length so incremental copy detects modification reliably
        fs::write(&f, b"v2-longer-content").unwrap();
        let s2 = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
        assert_eq!(s2.files, 1);
        assert_eq!(
            fs::read(dst.join("data.txt")).unwrap(),
            b"v2-longer-content"
        );

        // Overwrite with identical length and a +250ms mtime delta (within the legacy 2s tolerance)
        let prev_mtime = fs::metadata(&f).unwrap().modified().unwrap();
        fs::write(&f, b"V2-LONGER-CONTENT").unwrap();
        if !is_coarse_mtime_fs(&dst) {
            fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(prev_mtime + Duration::from_millis(250))
                .unwrap();
            let s3 = copy_path_with_mode(&src, &dst, &[], &[], CopyMode::Incremental);
            assert_eq!(s3.files, 1);
            assert_eq!(
                fs::read(dst.join("data.txt")).unwrap(),
                b"V2-LONGER-CONTENT"
            );
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn long_path_round_trip_over_250_chars_succeeds() {
        let base = std::env::temp_dir().join(format!("rr_fs_long_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let deep = base
            .join("segment_0123456789_alpha_beta_gamma_delta")
            .join("segment_0123456789_alpha_beta_gamma_delta")
            .join("segment_0123456789_alpha_beta_gamma_delta")
            .join("segment_0123456789_alpha_beta_gamma_delta")
            .join("segment_0123456789_alpha_beta_gamma_delta")
            .join("segment_0123456789_alpha_beta_gamma_delta");
        let long_deep = to_long_path(&deep);
        fs::create_dir_all(&long_deep).unwrap();
        let src_file = long_deep.join("payload_long_filename_test.txt");
        assert!(src_file.to_string_lossy().len() > 260);
        fs::write(&src_file, b"long-path-bytes").unwrap();

        let dst = base.join("dst");
        let stats = copy_path(
            &base.join("segment_0123456789_alpha_beta_gamma_delta"),
            &dst,
            &[],
            &[],
        );
        assert_eq!(stats.files, 1);
        assert_eq!(stats.bytes, 15);
        assert!(stats.errors.is_empty());

        let _ = fs::remove_dir_all(to_long_path(&base));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dir_size_and_count_empty_and_selected_entries_exclusion() {
        let base = std::env::temp_dir().join(format!("rr_fs_sel_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("Picked").join("skip")).unwrap();
        fs::write(src.join("Picked").join("keep.txt"), b"abc").unwrap();
        fs::write(src.join("Picked").join("skip").join("no.bin"), b"123456").unwrap();
        fs::write(src.join("Unpicked.txt"), b"zzz").unwrap();

        let empty_dir = base.join("empty");
        fs::create_dir_all(&empty_dir).unwrap();
        assert_eq!(dir_size_and_count(&empty_dir), (0, 0));

        let picked = HashSet::from(["Picked".to_string()]);
        let excl = HashSet::from([normalize_rel_key("Picked/skip")]);
        let opts = CopyOptions {
            exclude_rel_paths: &excl,
            ..Default::default()
        };
        let stats = copy_selected_entries_with_options(&src, &dst, &picked, &opts, &mut |_| {});
        assert_eq!(stats.files, 1);
        assert!(dst.join("Picked").join("keep.txt").is_file());
        assert!(!dst.join("Picked").join("skip").exists());
        assert!(!dst.join("Unpicked.txt").exists());

        assert_eq!(normalize_rel_key(r"\A\B/c\"), "a/b/c");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn is_same_or_inside_handles_windows_prefix_case_dots_and_boundaries() {
        assert!(is_same_or_inside(
            Path::new(r"C:\Backup"),
            Path::new(r"C:\Backup")
        ));
        assert!(is_same_or_inside(
            Path::new(r"c:\backup\sub\item.txt"),
            Path::new(r"C:\Backup\")
        ));
        assert!(is_same_or_inside(
            Path::new(r"\\?\C:\BACKUP\Snap"),
            Path::new(r"C:\Backup")
        ));
        assert!(is_same_or_inside(
            Path::new(r"C:/Backup/sub"),
            Path::new(r"C:\Backup")
        ));
        assert!(!is_same_or_inside(
            Path::new(r"C:\Backup2"),
            Path::new(r"C:\Backup")
        ));
        assert!(!is_same_or_inside(
            Path::new(r"C:\Backup\..\Backup2"),
            Path::new(r"C:\Backup")
        ));
        assert!(is_same_or_inside(
            Path::new(r"C:\Backup\sub\..\inner"),
            Path::new(r"C:\Backup")
        ));
        assert!(is_same_or_inside(
            Path::new(r"\\server\share\Backups\Snap"),
            Path::new(r"\\server\share\Backups")
        ));
        assert!(!is_same_or_inside(
            Path::new(r"\\server\share\Backups2"),
            Path::new(r"\\server\share\Backups")
        ));
        assert!(!is_same_or_inside(Path::new(""), Path::new(r"C:\Backup")));
        assert!(!is_same_or_inside(Path::new(r"C:\Backup"), Path::new("")));
        assert!(!is_same_or_inside(
            Path::new(r"D:\Backup"),
            Path::new(r"C:\Backup")
        ));
    }

    #[test]
    fn copy_path_prevents_recursive_self_backup_and_probe_excludes_root() {
        let base = std::env::temp_dir().join(format!("rr_fs_self_guard_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("Documents");
        let backup_root = src.join("RustRestore Backups");
        let dst = backup_root
            .join("Backup_1")
            .join("UserFolders")
            .join("Documents");
        fs::create_dir_all(src.join("notes")).unwrap();
        fs::create_dir_all(&backup_root).unwrap();
        fs::write(src.join("notes").join("keep.txt"), b"hello").unwrap();
        fs::write(backup_root.join("old_backup.bin"), b"should_skip").unwrap();

        let opts = CopyOptions::default();

        // Explicit exclude_root skips the entire backup_root tree.
        let stats = copy_path_with_options_excluding_root(
            &src,
            &dst,
            Some(&backup_root),
            &opts,
            &mut |_| {},
        );
        assert_eq!(stats.files, 1);
        assert_eq!(stats.skipped, 1);
        assert!(dst.join("notes").join("keep.txt").is_file());
        assert!(!dst.join("RustRestore Backups").exists());
        assert!(
            stats
                .errors
                .iter()
                .any(|e| e.contains("recursive self-backup")),
            "expected self-backup warning, got {:?}",
            stats.errors
        );

        // Even without explicit exclude_root, copying into a nested destination stops recursion.
        let dst2 = src.join("NestedDst");
        let stats2 = copy_path_with_options(&src, &dst2, &opts, &mut |_| {});
        assert!(!dst2.join("NestedDst").exists());
        assert!(stats2.skipped >= 1);

        // Copying a directory directly onto itself refuses cleanly.
        let same_stats = copy_path_with_options(&src, &src, &opts, &mut |_| {});
        assert_eq!(same_stats.files, 0);
        assert_eq!(same_stats.skipped, 1);

        // probe_path_excluding_root ignores backup_root contents.
        let pr = probe_path_excluding_root(&src, &[], 100, Some(&backup_root));
        assert!(pr.exists);
        assert_eq!(pr.files, 1);
        assert_eq!(pr.bytes, 5);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_reparse_tag_distinguishes_cloud_hydrated_dehydrated_and_links() {
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x0080;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
        const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x0020;
        const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
        const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
        const IO_REPARSE_TAG_PROJFS: u32 = 0x9000_001C;
        const IO_REPARSE_TAG_CLOUD: u32 = 0x9000_001A;
        const IO_REPARSE_TAG_CLOUD_1: u32 = 0x9000_101A;
        const IO_REPARSE_TAG_CLOUD_F: u32 = 0x9000_F01A;

        // Normal file -> None
        assert_eq!(
            classify_reparse_tag(FILE_ATTRIBUTE_NORMAL, 0),
            ReparseKind::None
        );

        // Symlink / Junction / ProjFS / unknown reparse tag -> SymlinkOrJunction
        for tag in [
            IO_REPARSE_TAG_MOUNT_POINT,
            IO_REPARSE_TAG_SYMLINK,
            IO_REPARSE_TAG_PROJFS,
            0x8000_0099,
        ] {
            assert_eq!(
                classify_reparse_tag(FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY, tag),
                ReparseKind::SymlinkOrJunction
            );
            assert!(!is_cloud_reparse_tag(tag));
        }

        // Hydrated Cloud Files (OneDrive local copy) -> CloudPlaceholder { dehydrated: false }
        for tag in [
            IO_REPARSE_TAG_CLOUD,
            IO_REPARSE_TAG_CLOUD_1,
            IO_REPARSE_TAG_CLOUD_F,
        ] {
            assert!(is_cloud_reparse_tag(tag));
            assert_eq!(
                classify_reparse_tag(FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_ARCHIVE, tag),
                ReparseKind::CloudPlaceholder { dehydrated: false }
            );
        }

        // Dehydrated Cloud Files (RECALL_ON_OPEN or RECALL_ON_DATA_ACCESS)
        assert_eq!(
            classify_reparse_tag(
                FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_RECALL_ON_OPEN,
                IO_REPARSE_TAG_CLOUD
            ),
            ReparseKind::CloudPlaceholder { dehydrated: true }
        );
        assert_eq!(
            classify_reparse_tag(
                FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
                IO_REPARSE_TAG_CLOUD_1
            ),
            ReparseKind::CloudPlaceholder { dehydrated: true }
        );
        assert_eq!(
            classify_reparse_tag(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, 0),
            ReparseKind::CloudPlaceholder { dehydrated: true }
        );

        // Recall attribute combined with a symlink/non-cloud reparse tag still fails closed.
        assert_eq!(
            classify_reparse_tag(
                FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_RECALL_ON_OPEN,
                IO_REPARSE_TAG_SYMLINK
            ),
            ReparseKind::SymlinkOrJunction
        );
        assert!(is_dehydrated_attrs(FILE_ATTRIBUTE_RECALL_ON_OPEN));
        assert!(is_dehydrated_attrs(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS));
        assert!(!is_dehydrated_attrs(FILE_ATTRIBUTE_ARCHIVE));
    }
}
