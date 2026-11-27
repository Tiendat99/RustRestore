use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::i18n::{fmt_badge_files, fmt_trace_ext_one_type, tr, Lang, K};
use crate::theme::CellTone;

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

#[derive(Debug, Default, Clone)]
pub struct CopyStats {
    pub files: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub unchanged: usize,
    pub errors: Vec<String>,
}

impl CopyStats {
    pub fn merge(&mut self, other: CopyStats) {
        self.files += other.files;
        self.bytes += other.bytes;
        self.skipped += other.skipped;
        self.unchanged += other.unchanged;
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

pub fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn matches_ignore(name: &str, ignores: &[&str]) -> bool {
    ignores.iter().any(|ex| name.eq_ignore_ascii_case(ex))
}

/// Fast bounded probe for UI display so large folders don't block startup.
pub fn probe_path(path: &Path, exclude_dirs: &[&str], max_entries: usize) -> QuickProbe {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return QuickProbe::default();
    };
    if is_reparse_point(&meta) {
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
    probe_dir_inner(path, exclude_dirs, max_entries, &mut seen, &mut probe);
    probe
}

fn probe_dir_inner(
    dir: &Path,
    exclude_dirs: &[&str],
    max_entries: usize,
    seen: &mut usize,
    probe: &mut QuickProbe,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *seen >= max_entries {
            probe.truncated = true;
            return;
        }
        *seen += 1;

        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        if meta.is_dir() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if matches_ignore(name, exclude_dirs) {
                    continue;
                }
            }
            probe_dir_inner(&p, exclude_dirs, max_entries, seen, probe);
            if probe.truncated {
                return;
            }
        } else if meta.is_file() {
            probe.files += 1;
            probe.bytes += meta.len();
        }
    }
}

/// Check whether `dst` already matches `src` by size and modified timestamp (2s tolerance).
fn is_file_unchanged(src_meta: &fs::Metadata, dst: &Path) -> bool {
    let Ok(dst_meta) = fs::symlink_metadata(dst) else {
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
    diff <= Duration::from_secs(2)
}

fn copy_single_file(
    src: &Path,
    dst: &Path,
    src_meta: &fs::Metadata,
    mode: CopyMode,
    stats: &mut CopyStats,
) {
    if mode == CopyMode::Incremental && is_file_unchanged(src_meta, dst) {
        stats.unchanged += 1;
        return;
    }
    if let Some(parent) = dst.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            stats.errors.push(format!("{}: {}", parent.display(), e));
            return;
        }
    }
    match fs::copy(src, dst) {
        Ok(bytes) => {
            stats.files += 1;
            stats.bytes += bytes;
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
        if is_reparse_point(&meta) {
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
    copy_path_with_exclusions(src, dst, exclude_dirs, exclude_exts, &empty, "", mode)
}

/// Copy a file or directory tree, skipping any normalized relative path in `exclude_rel_paths`.
pub fn copy_path_with_exclusions(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    exclude_rel_paths: &HashSet<String>,
    rel_prefix: &str,
    mode: CopyMode,
) -> CopyStats {
    let mut stats = CopyStats::default();
    let norm_prefix = normalize_rel_key(rel_prefix);
    if !norm_prefix.is_empty() && exclude_rel_paths.contains(&norm_prefix) {
        stats.skipped += 1;
        return stats;
    }

    let meta = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src.display(), e));
            return stats;
        }
    };

    if is_reparse_point(&meta) {
        stats.skipped += 1;
        return stats;
    }

    if meta.is_file() {
        copy_single_file(src, dst, &meta, mode, &mut stats);
        return stats;
    }

    copy_dir_inner(
        src,
        dst,
        exclude_dirs,
        exclude_exts,
        exclude_rel_paths,
        &norm_prefix,
        mode,
        &mut stats,
    );
    stats
}

/// Copy only selected top-level entries inside `src_dir` into `dst_dir`.
pub fn copy_selected_entries(
    src_dir: &Path,
    dst_dir: &Path,
    selected_names: &HashSet<String>,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    mode: CopyMode,
) -> CopyStats {
    let empty = HashSet::new();
    copy_selected_entries_with_exclusions(
        src_dir,
        dst_dir,
        selected_names,
        exclude_dirs,
        exclude_exts,
        &empty,
        "",
        mode,
    )
}

/// Copy selected top-level entries while also honoring nested relative-path exclusions.
#[allow(clippy::too_many_arguments)]
pub fn copy_selected_entries_with_exclusions(
    src_dir: &Path,
    dst_dir: &Path,
    selected_names: &HashSet<String>,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    exclude_rel_paths: &HashSet<String>,
    rel_prefix: &str,
    mode: CopyMode,
) -> CopyStats {
    let mut stats = CopyStats::default();
    let entries = match fs::read_dir(src_dir) {
        Ok(e) => e,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src_dir.display(), e));
            return stats;
        }
    };
    let norm_prefix = normalize_rel_key(rel_prefix);

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !selected_names.contains(&name) {
            continue;
        }
        let sp = entry.path();
        let dp = dst_dir.join(&name);
        let child_rel = if norm_prefix.is_empty() {
            name.to_ascii_lowercase()
        } else {
            format!("{norm_prefix}/{}", name.to_ascii_lowercase())
        };
        stats.merge(copy_path_with_exclusions(
            &sp,
            &dp,
            exclude_dirs,
            exclude_exts,
            exclude_rel_paths,
            &child_rel,
            mode,
        ));
    }
    stats
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_inner(
    src: &Path,
    dst: &Path,
    exclude_dirs: &[&str],
    exclude_exts: &[&str],
    exclude_rel_paths: &HashSet<String>,
    cur_rel: &str,
    mode: CopyMode,
    stats: &mut CopyStats,
) {
    if let Err(e) = fs::create_dir_all(dst) {
        stats.errors.push(format!("{}: {}", dst.display(), e));
        return;
    }

    let entries = match fs::read_dir(src) {
        Ok(e) => e,
        Err(e) => {
            stats.errors.push(format!("{}: {}", src.display(), e));
            return;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                stats.errors.push(format!("{}: {}", src.display(), e));
                continue;
            }
        };

        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        let name = entry.file_name().to_string_lossy().to_string();
        let child_rel = if cur_rel.is_empty() {
            name.to_ascii_lowercase()
        } else {
            format!("{cur_rel}/{}", name.to_ascii_lowercase())
        };
        if exclude_rel_paths.contains(&child_rel) {
            stats.skipped += 1;
            continue;
        }

        let meta = match fs::symlink_metadata(&sp) {
            Ok(m) => m,
            Err(e) => {
                stats.errors.push(format!("{}: {}", sp.display(), e));
                continue;
            }
        };

        if is_reparse_point(&meta) {
            stats.skipped += 1;
            continue;
        }

        if meta.is_dir() {
            if matches_ignore(&name, exclude_dirs) {
                stats.skipped += 1;
                continue;
            }
            copy_dir_inner(
                &sp,
                &dp,
                exclude_dirs,
                exclude_exts,
                exclude_rel_paths,
                &child_rel,
                mode,
                stats,
            );
        } else if meta.is_file() {
            if let Some(ext) = sp.extension().and_then(|e| e.to_str()) {
                if matches_ignore(ext, exclude_exts) {
                    stats.skipped += 1;
                    continue;
                }
            }
            copy_single_file(&sp, &dp, &meta, mode, stats);
        }
    }
}

/// Full recursive directory byte size (skipping reparse points).
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if is_reparse_point(&meta) {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total += dir_size(&entry.path());
        }
    }
    total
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
        assert_eq!(single.format_badge(), "1 files, 7 B");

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
        let sel = copy_selected_entries(&src, &sel_dst, &picked, &[], &[], CopyMode::Full);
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
}
