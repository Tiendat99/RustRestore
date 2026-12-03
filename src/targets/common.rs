use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fs_ops::{
    copy_path_with_mode, copy_path_with_options, copy_selected_entries_with_options, format_bytes,
    normalize_rel_key, probe_path, CopyMode, CopyOptions, CopyStats, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{fmt_copy_rw_summary, tr, Lang, K};
use crate::win::{appdata_local, atomic_write, local_timestamps, CancelToken};

use super::tree::{entry_name_set, exclude_rel_set, subkey_allowed};
use super::{BackupExecCtx, ItemOutcome};

pub(super) fn summarize_copy_stats_lang(prefix: &str, stats: CopyStats, lang: Lang) -> ItemOutcome {
    if stats.cancelled {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }
    if stats.files == 0 && stats.unchanged == 0 && stats.errors.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNothingToCopy));
    }
    let (clean, msg) = fmt_copy_rw_summary(
        lang,
        prefix,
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

pub(super) fn backup_folder_pairs_ctx(
    pairs: &[(String, PathBuf)],
    dest: &Path,
    exclude_caches: bool,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let excl = if exclude_caches {
        CACHE_DIR_EXCLUDES
    } else {
        &[]
    };
    let exts = if exclude_caches {
        &["log", "tmp"][..]
    } else {
        &[]
    };
    let excl_rels = exclude_rel_set(ctx.subkeys);

    if pairs.len() == 1 && pairs[0].0.is_empty() {
        let src = &pairs[0].1;
        if !src.exists() {
            return ItemOutcome::skipped(tr(ctx.lang, K::OutSrcPathNotFound));
        }
        let copy_opts = CopyOptions {
            exclude_dirs: excl,
            exclude_exts: exts,
            exclude_rel_paths: &excl_rels,
            rel_prefix: "",
            mode: ctx.mode,
            mirror: ctx.mirror,
            cancel: ctx.cancel,
        };
        let stats = match entry_name_set(ctx.subkeys) {
            Some(names) if src.is_dir() => {
                copy_selected_entries_with_options(src, dest, &names, &copy_opts, on_bytes)
            }
            _ => copy_path_with_options(src, dest, &copy_opts, on_bytes),
        };
        return summarize_copy_stats_lang(tr(ctx.lang, K::VerbCopied), stats, ctx.lang);
    }

    let mut total = CopyStats::default();
    let mut found_any = false;
    for (sub, src) in pairs {
        if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if !src.exists() || !subkey_allowed(ctx.subkeys, &format!("pair::{sub}")) {
            continue;
        }
        found_any = true;
        let dst = if sub.is_empty() {
            dest.to_path_buf()
        } else {
            dest.join(sub)
        };
        let copy_opts = CopyOptions {
            exclude_dirs: excl,
            exclude_exts: exts,
            exclude_rel_paths: &excl_rels,
            rel_prefix: sub,
            mode: ctx.mode,
            mirror: ctx.mirror,
            cancel: ctx.cancel,
        };
        total.merge(copy_path_with_options(src, &dst, &copy_opts, on_bytes));
    }

    if !found_any && !total.cancelled {
        return ItemOutcome::skipped(tr(ctx.lang, K::OutSrcPathNotFound));
    }
    summarize_copy_stats_lang(tr(ctx.lang, K::VerbCopied), total, ctx.lang)
}

pub(super) fn restore_folder_pairs_opts(
    pairs: &[(String, PathBuf)],
    src_root: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let excl_rels = exclude_rel_set(subkeys);
    if pairs.len() == 1 && pairs[0].0.is_empty() {
        if !src_root.exists() {
            return ItemOutcome::skipped(tr(lang, K::OutNothingInBackup));
        }
        let dst = &pairs[0].1;
        let copy_opts = CopyOptions {
            exclude_dirs: &[],
            exclude_exts: &[],
            exclude_rel_paths: &excl_rels,
            rel_prefix: "",
            mode: CopyMode::Full,
            mirror: false,
            cancel,
        };
        let stats = match entry_name_set(subkeys) {
            Some(names) if src_root.is_dir() => {
                copy_selected_entries_with_options(src_root, dst, &names, &copy_opts, &mut |_| {})
            }
            _ => copy_path_with_options(src_root, dst, &copy_opts, &mut |_| {}),
        };
        return summarize_copy_stats_lang(tr(lang, K::VerbRestored), stats, lang);
    }

    let mut total = CopyStats::default();
    let mut found_any = false;
    let selected_names = entry_name_set(subkeys);
    for (sub, dst) in pairs {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if let Some(names) = &selected_names {
            if !names.contains(sub) {
                continue;
            }
        }
        if excl_rels.contains(&normalize_rel_key(sub)) {
            continue;
        }
        let src = if sub.is_empty() {
            src_root.to_path_buf()
        } else {
            src_root.join(sub)
        };
        if !src.exists() {
            continue;
        }
        found_any = true;
        let copy_opts = CopyOptions {
            exclude_dirs: &[],
            exclude_exts: &[],
            exclude_rel_paths: &excl_rels,
            rel_prefix: sub,
            mode: CopyMode::Full,
            mirror: false,
            cancel,
        };
        total.merge(copy_path_with_options(&src, dst, &copy_opts, &mut |_| {}));
    }

    if !found_any && !total.cancelled {
        return ItemOutcome::skipped(tr(lang, K::OutNothingInBackup));
    }
    summarize_copy_stats_lang(tr(lang, K::VerbRestored), total, lang)
}

pub(super) fn safe_file_stem(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = clean.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        "item".into()
    } else {
        trimmed.into()
    }
}

pub(super) fn pre_restore_root() -> PathBuf {
    appdata_local().join("RustRestore").join("PreRestoreBackup")
}

pub(super) fn create_pre_restore_dir_in(base: &Path, label: &str) -> Option<PathBuf> {
    let (ts, _) = local_timestamps();
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_millis())
        .unwrap_or(0);
    let dir = base.join(format!("{}_{}_{:03}", ts, safe_file_stem(label), ms));
    fs::create_dir_all(&dir).ok()?;
    prune_pre_restore_dirs(base, 15);
    Some(dir)
}

pub(super) fn prune_pre_restore_dirs(base: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(base) else {
        return;
    };
    let mut dirs: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_dir() {
                Some((e.file_name().to_string_lossy().to_string(), p))
            } else {
                None
            }
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in dirs.into_iter().skip(keep) {
        let _ = fs::remove_dir_all(old);
    }
}

pub(super) fn pre_backup_file_if_exists(label: &str, src: &Path) {
    if !src.is_file() {
        return;
    }
    let Some(dir) = create_pre_restore_dir_in(&pre_restore_root(), label) else {
        return;
    };
    if let Some(fname) = src.file_name() {
        let _ = fs::copy(src, dir.join(fname));
    }
}

pub(super) fn pre_backup_bytes(label: &str, filename: &str, data: &[u8]) {
    let Some(dir) = create_pre_restore_dir_in(&pre_restore_root(), label) else {
        return;
    };
    let _ = atomic_write(&dir.join(filename), data);
}

pub(super) fn pre_backup_dir_if_small(label: &str, src: &Path, max_bytes: u64) {
    if !src.is_dir() {
        return;
    }
    let probe = probe_path(src, CACHE_DIR_EXCLUDES, 2_000);
    if probe.files == 0 || probe.bytes > max_bytes || probe.truncated {
        return;
    }
    let Some(dir) = create_pre_restore_dir_in(&pre_restore_root(), label) else {
        return;
    };
    let _ = copy_path_with_mode(src, &dir, CACHE_DIR_EXCLUDES, &[], CopyMode::Full);
}
