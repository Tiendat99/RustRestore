use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use super::preflight::{check_self_backup_guard, self_exclude_for_source};
use super::{AppDataChoice, BackupOptions, BackupSelection, CustomChoice};
use crate::crypto::{verify_snapshot_archive, ENCRYPTED_ARCHIVE_FILE};
use crate::fs_ops::{
    dir_size_and_count, format_bytes, probe_path_excluding_root, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{builtin_item_texts, fmt_dry_run_report, fmt_verify_snap_ok, tr, Lang, K};
use crate::targets::{find_steam_dir, BackupItem, ItemStrategy, Manifest, MANIFEST_FILE};
use crate::win::{
    appdata_local, appdata_roaming, disk_free_bytes, hosts_file_path, read_text_no_bom,
    validate_manifest_subdir, CancelToken,
};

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

pub(super) fn estimate_selection_bytes(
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
