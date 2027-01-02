use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fs_ops::{
    copy_path_with_mode, copy_path_with_options, copy_selected_entries_with_options, format_bytes,
    is_reparse_point, normalize_rel_key, probe_path, CopyMode, CopyOptions, CopyStats,
    CACHE_DIR_EXCLUDES,
};
use crate::i18n::{fmt_copy_rw_summary, tr, Lang, K};
use crate::win::{appdata_local, atomic_write, local_timestamps, safe_file_stem, CancelToken};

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

/// OS-bound DPAPI credential databases (and SQLite rollback journals) excluded from
/// browser backups so snapshots never carry non-portable logins or cookies.
pub(super) const DPAPI_BROWSER_CRED_FILES: &[&str] = &[
    "login data",
    "login data-journal",
    "login data for account",
    "login data for account-journal",
    "cookies",
    "cookies-journal",
];

fn is_opera_pair_name(sub: &str) -> bool {
    sub.eq_ignore_ascii_case("OperaStable") || sub.eq_ignore_ascii_case("OperaGX")
}

fn is_opera_backup_dest(dest: &Path) -> bool {
    dest.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Opera"))
        && dest
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("Browsers"))
}

fn is_chromium_profile_dir_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("default")
        || name
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("profile "))
}

fn join_rel(prefix: &str, name: &str) -> String {
    let norm_name = normalize_rel_key(name);
    if prefix.is_empty() {
        norm_name
    } else {
        format!("{prefix}/{norm_name}")
    }
}

fn insert_dpapi_cred_keys(out: &mut HashSet<String>, dir_rel: &str) {
    for cred in DPAPI_BROWSER_CRED_FILES {
        let key = if dir_rel.is_empty() {
            (*cred).to_string()
        } else {
            format!("{dir_rel}/{cred}")
        };
        out.insert(key);
    }
}

/// Collect normalized relative exclude keys for OS-bound DPAPI browser credential files
/// (`Login Data`, `Cookies`, and their journals) under Opera profile roots up to depth 2
/// (`<root>`, `Network`, `Default`, `Default/Network`, `Profile *`, `Profile */Network`).
pub(super) fn collect_dpapi_exclude_rels(pairs: &[(String, PathBuf)]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (sub, src) in pairs {
        if !src.is_dir() {
            continue;
        }
        let base = normalize_rel_key(sub);
        // Proactively exclude standard Chromium/Opera locations to avoid TOCTOU races for journals.
        insert_dpapi_cred_keys(&mut out, &base);
        insert_dpapi_cred_keys(&mut out, &join_rel(&base, "network"));
        insert_dpapi_cred_keys(&mut out, &join_rel(&base, "default"));
        insert_dpapi_cred_keys(&mut out, &join_rel(&base, "default/network"));

        // Scan depth 1 for `Default`, `Profile *`, or `Network` subdirectories (covering depth <= 2).
        let Ok(entries) = fs::read_dir(src) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() || is_reparse_point(&meta) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("network") {
                insert_dpapi_cred_keys(&mut out, &join_rel(&base, &name));
            } else if is_chromium_profile_dir_name(&name) {
                let prof_rel = join_rel(&base, &name);
                insert_dpapi_cred_keys(&mut out, &prof_rel);
                insert_dpapi_cred_keys(&mut out, &join_rel(&prof_rel, "network"));
            }
        }
    }
    out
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
    let mut excl_rels = exclude_rel_set(ctx.subkeys);
    if is_opera_backup_dest(dest) || pairs.iter().any(|(sub, _)| is_opera_pair_name(sub)) {
        excl_rels.extend(collect_dpapi_exclude_rels(pairs));
    }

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

pub(super) fn pre_restore_root() -> PathBuf {
    appdata_local().join("RustRestore").join("PreRestoreBackup")
}

pub(crate) fn create_pre_restore_dir_in(base: &Path, label: &str) -> Option<PathBuf> {
    static PRE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let (ts, _) = local_timestamps();
    let seq = PRE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_millis())
        .unwrap_or(0);
    let dir = base.join(format!(
        "{}_{}_{:03}_{seq:04}",
        ts,
        safe_file_stem(label),
        ms
    ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::OutcomeStatus;

    #[test]
    fn collect_dpapi_exclude_rels_skips_logins_and_cookies() {
        let base = std::env::temp_dir().join(format!("items_opera_dpapi_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let stable = base.join("Opera Stable");
        let gx = base.join("Opera GX Stable");
        let missing = base.join("Opera Missing");
        let backup = base.join("Browsers").join("Opera");

        // Create Opera Stable layout covering root, Network, Default, Default/Network, Profile 1, Profile 1/Network.
        for dir in [
            stable.clone(),
            stable.join("Network"),
            stable.join("Default"),
            stable.join("Default").join("Network"),
            stable.join("Profile 1"),
            stable.join("Profile 1").join("Network"),
            gx.clone(),
        ] {
            fs::create_dir_all(&dir).unwrap();
        }

        // Write non-credential files that MUST be preserved.
        fs::write(stable.join("Bookmarks"), b"bm").unwrap();
        fs::write(stable.join("Preferences"), b"pref").unwrap();
        fs::write(stable.join("Default").join("Bookmarks"), b"def-bm").unwrap();
        fs::write(stable.join("Profile 1").join("Preferences"), b"p1-pref").unwrap();
        fs::write(gx.join("Bookmarks"), b"gx-bm").unwrap();

        // Write DPAPI-bound credential files and journals that MUST be excluded.
        let cred_paths = [
            stable.join("Login Data"),
            stable.join("Login Data-journal"),
            stable.join("Login Data For Account"),
            stable.join("Login Data For Account-journal"),
            stable.join("Cookies"),
            stable.join("Cookies-journal"),
            stable.join("Network").join("Cookies"),
            stable.join("Network").join("Cookies-journal"),
            stable.join("Default").join("Login Data"),
            stable.join("Default").join("Network").join("Cookies"),
            stable.join("Profile 1").join("Login Data"),
            stable.join("Profile 1").join("Network").join("Cookies"),
            gx.join("Login Data"),
        ];
        for p in &cred_paths {
            fs::write(p, b"secret-dpapi").unwrap();
        }

        let pairs = vec![
            ("OperaStable".to_string(), stable.clone()),
            ("OperaGX".to_string(), gx.clone()),
            ("OperaMissing".to_string(), missing),
        ];
        let excl = collect_dpapi_exclude_rels(&pairs);

        for expected in [
            "operastable/login data",
            "operastable/login data-journal",
            "operastable/login data for account",
            "operastable/login data for account-journal",
            "operastable/cookies",
            "operastable/cookies-journal",
            "operastable/network/cookies",
            "operastable/network/cookies-journal",
            "operastable/default/login data",
            "operastable/default/network/cookies",
            "operastable/profile 1/login data",
            "operastable/profile 1/network/cookies",
            "operagx/login data",
            "operagx/default/network/cookies",
        ] {
            assert!(excl.contains(expected), "missing exclude key: {expected}");
        }
        assert!(!excl.contains("operastable/bookmarks"));
        assert!(!excl.contains("operastable/default/bookmarks"));
        assert!(!excl.contains("operagx/bookmarks"));
        assert!(!excl.contains("operamissing/login data"));

        // Verify empty pair prefix produces root-relative keys with no leading slash.
        let single_excl = collect_dpapi_exclude_rels(&[("".to_string(), stable.clone())]);
        assert!(single_excl.contains("login data"));
        assert!(single_excl.contains("default/network/cookies"));
        assert!(single_excl.contains("profile 1/network/cookies"));

        // Verify backup_folder_pairs_ctx excludes all DPAPI credentials while keeping bookmarks/prefs.
        let ctx = BackupExecCtx {
            mode: CopyMode::Full,
            mirror: false,
            subkeys: None,
            lang: Lang::En,
            cancel: None,
        };
        let out = backup_folder_pairs_ctx(&pairs[..2], &backup, true, &ctx, &mut |_| {});
        assert!(matches!(out.status, OutcomeStatus::Ok), "{}", out.message);

        assert!(backup.join("OperaStable").join("Bookmarks").is_file());
        assert!(backup.join("OperaStable").join("Preferences").is_file());
        assert!(backup
            .join("OperaStable")
            .join("Default")
            .join("Bookmarks")
            .is_file());
        assert!(backup
            .join("OperaStable")
            .join("Profile 1")
            .join("Preferences")
            .is_file());
        assert!(backup.join("OperaGX").join("Bookmarks").is_file());

        for rel in [
            "OperaStable/Login Data",
            "OperaStable/Login Data-journal",
            "OperaStable/Login Data For Account",
            "OperaStable/Login Data For Account-journal",
            "OperaStable/Cookies",
            "OperaStable/Cookies-journal",
            "OperaStable/Network/Cookies",
            "OperaStable/Network/Cookies-journal",
            "OperaStable/Default/Login Data",
            "OperaStable/Default/Network/Cookies",
            "OperaStable/Profile 1/Login Data",
            "OperaStable/Profile 1/Network/Cookies",
            "OperaGX/Login Data",
        ] {
            assert!(
                !backup.join(rel).exists(),
                "DPAPI credential file should have been excluded: {rel}"
            );
        }

        let _ = fs::remove_dir_all(&base);
    }
}
