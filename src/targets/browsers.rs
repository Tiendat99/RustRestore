use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::fs_ops::{
    copy_path_with_options, copy_selected_entries_with_options, CopyMode, CopyOptions, CopyStats,
    CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    fmt_backed_up_profiles, fmt_cannot_create_dir, fmt_process_running, fmt_profile_label, tr,
    Lang, K,
};
use crate::win::{is_process_running_matching, read_text_no_bom, CancelToken};

use super::common::{
    create_pre_restore_dir_in, pre_backup_file_if_exists, pre_restore_root,
    summarize_copy_stats_lang,
};
use super::tree::{entry_name_set, exclude_rel_set, subkey_allowed};
use super::{BackupExecCtx, ItemOutcome};

/// Profile entries copied for Chromium-based browsers.
/// OS-bound DPAPI credential databases (`Login Data`, `Login Data For Account`,
/// `Cookies`, and their `-journal` files) are intentionally excluded so snapshots
/// never carry non-portable credentials (see `SECURITY.md` and `DPAPI_BROWSER_CRED_FILES`
/// for Opera in `common.rs`).
pub(super) const CHROMIUM_FILES: &[&str] = &[
    "Bookmarks",
    "Bookmarks.bak",
    "Preferences",
    "Secure Preferences",
    "Extensions",
    "Local Extension Settings",
    "Sync Extension Settings",
    "Shortcuts",
    "Favicons",
    "Web Data",
];

pub(super) fn detect_chromium_profiles(user_data_dir: &Path) -> Vec<String> {
    let mut profiles: Vec<String> = Vec::new();
    if user_data_dir.join("Default").is_dir() {
        profiles.push("Default".into());
    }
    let mut numbered: Vec<(u32, String)> = Vec::new();
    if let Ok(entries) = fs::read_dir(user_data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(rest) = name.strip_prefix("Profile ") {
                if entry.path().is_dir() {
                    let num = rest.trim().parse::<u32>().unwrap_or(u32::MAX);
                    numbered.push((num, name));
                }
            }
        }
    }
    numbered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    profiles.extend(numbered.into_iter().map(|(_, n)| n));
    profiles
}

pub(super) fn chromium_profile_display_label(
    user_data_dir: &Path,
    prof: &str,
    lang: Lang,
) -> String {
    if let Ok(raw) = read_text_no_bom(&user_data_dir.join("Local State")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(friendly) = v
                .get("profile")
                .and_then(|p| p.get("info_cache"))
                .and_then(|c| c.get(prof))
                .and_then(|entry| entry.get("name"))
                .and_then(|n| n.as_str())
            {
                let trimmed = friendly.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(prof) {
                    return format!("{} ({trimmed})", fmt_profile_label(lang, prof));
                }
            }
        }
    }
    fmt_profile_label(lang, prof)
}

fn chromium_item_allowed(subkeys: Option<&HashSet<String>>, item: &str) -> bool {
    let Some(set) = subkeys else {
        return true;
    };
    let parts_active =
        set.contains("__chromium_parts_active") || set.iter().any(|k| k.starts_with("part::"));
    if !parts_active {
        return true;
    }
    let part = match item {
        "Bookmarks" | "Bookmarks.bak" => "part::bookmarks",
        "Preferences" | "Secure Preferences" => "part::prefs",
        "Extensions" | "Local Extension Settings" | "Sync Extension Settings" => "part::exts",
        _ => "part::misc",
    };
    set.contains(part)
}

pub(super) fn backup_chromium_ctx(
    user_data_dir: &Path,
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let lang = ctx.lang;
    if !user_data_dir.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBrowserDataNotFound));
    }
    let all_profiles = detect_chromium_profiles(user_data_dir);
    let has_prof_filter = ctx
        .subkeys
        .is_some_and(|s| s.iter().any(|k| k.starts_with("profile::")));
    let profiles: Vec<String> = all_profiles
        .into_iter()
        .filter(|p| !has_prof_filter || subkey_allowed(ctx.subkeys, &format!("profile::{p}")))
        .collect();
    if profiles.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNoBrowserProfiles));
    }

    let excl_rels = exclude_rel_set(ctx.subkeys);
    let mut total = CopyStats::default();
    let local_state_src = user_data_dir.join("Local State");
    if local_state_src.is_file() && chromium_item_allowed(ctx.subkeys, "Local State") {
        let copy_opts = CopyOptions {
            exclude_dirs: &[],
            exclude_exts: &[],
            exclude_rel_paths: &excl_rels,
            rel_prefix: "Local State",
            mode: ctx.mode,
            mirror: ctx.mirror,
            cancel: ctx.cancel,
        };
        total.merge(copy_path_with_options(
            &local_state_src,
            &dest.join("Local State"),
            &copy_opts,
            on_bytes,
        ));
    }
    for prof in &profiles {
        if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        let p_src = user_data_dir.join(prof);
        let p_dst = dest.join(prof);
        for item in CHROMIUM_FILES {
            if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
                total.cancelled = true;
                break;
            }
            if !chromium_item_allowed(ctx.subkeys, item) {
                continue;
            }
            let sp = p_src.join(item);
            if sp.exists() {
                let rel = format!("{prof}/{item}");
                let copy_opts = CopyOptions {
                    exclude_dirs: CACHE_DIR_EXCLUDES,
                    exclude_exts: &[],
                    exclude_rel_paths: &excl_rels,
                    rel_prefix: &rel,
                    mode: ctx.mode,
                    mirror: ctx.mirror,
                    cancel: ctx.cancel,
                };
                total.merge(copy_path_with_options(
                    &sp,
                    &p_dst.join(item),
                    &copy_opts,
                    on_bytes,
                ));
            }
        }
    }
    summarize_copy_stats_lang(&fmt_backed_up_profiles(lang, profiles.len()), total, lang)
}

pub(super) fn restore_chromium_opts(
    user_data_dir: &Path,
    process_exe: &str,
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let path_filter = if process_exe.eq_ignore_ascii_case("browser.exe") {
        Some("coccoc")
    } else {
        None
    };
    if is_process_running_matching(process_exe, path_filter) {
        return ItemOutcome::warn(fmt_process_running(lang, process_exe));
    }
    if !user_data_dir.exists() {
        if let Err(e) = fs::create_dir_all(user_data_dir) {
            return ItemOutcome::err(fmt_cannot_create_dir(lang, &e.to_string()));
        }
    }
    let excl_rels = exclude_rel_set(subkeys);
    const PRE_BACKUP_PROFILE_FILES: &[&str] = &[
        "Bookmarks",
        "Bookmarks.bak",
        "Preferences",
        "Secure Preferences",
        "Web Data",
        "Favicons",
    ];
    let local_state_dst = user_data_dir.join("Local State");
    if src.join("Local State").is_file() && local_state_dst.is_file() {
        pre_backup_file_if_exists("browser_local_state", &local_state_dst);
    }
    if let Ok(rd) = fs::read_dir(src) {
        for ent in rd.flatten() {
            let prof_name = ent.file_name().to_string_lossy().to_string();
            if ent.path().is_dir() && user_data_dir.join(&prof_name).is_dir() {
                let dst_prof = user_data_dir.join(&prof_name);
                let existing: Vec<(&str, std::path::PathBuf)> = PRE_BACKUP_PROFILE_FILES
                    .iter()
                    .filter_map(|&fname| {
                        let p = dst_prof.join(fname);
                        p.is_file().then_some((fname, p))
                    })
                    .collect();
                if !existing.is_empty() {
                    if let Some(dir) = create_pre_restore_dir_in(
                        &pre_restore_root(),
                        &format!("browser_{prof_name}"),
                    ) {
                        for (fname, src_file) in existing {
                            let _ = fs::copy(&src_file, dir.join(fname));
                        }
                    }
                }
            }
        }
    }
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
        Some(names) => {
            copy_selected_entries_with_options(src, user_data_dir, &names, &copy_opts, &mut |_| {})
        }
        None => copy_path_with_options(src, user_data_dir, &copy_opts, &mut |_| {}),
    };
    summarize_copy_stats_lang(tr(lang, K::OutBrowserRestored), stats, lang)
}
