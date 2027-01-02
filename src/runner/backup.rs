use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};

use super::lock::{BackupLockGuard, InProgressMarker};
use super::preflight::{
    builtin_subkeys_with_self_excludes, check_cancelled, check_self_backup_guard,
    compute_selection_fingerprint, relative_exclude_key, required_backup_free_bytes,
    self_exclude_for_source, stable_path_hash, sub_entry_names,
};
use super::verify::estimate_selection_bytes;
use super::{stats_to_outcome_lang, status_tag, BackupOptions, BackupSelection};
use crate::crypto::{
    decrypt_snapshot_archive_filtered, encrypt_snapshot_dir_with_progress, verify_snapshot_archive,
    ENCRYPTED_ARCHIVE_FILE, PBKDF2_ITERATIONS,
};
use crate::discovery::{is_cloud_synced_path, is_same_drive_as_os, save_manifest};
use crate::fs_ops::{
    copy_path_with_options_excluding_root, copy_selected_entries_with_options, dir_size,
    dir_size_and_count, format_bytes, CopyMode, CopyOptions, CopyStats, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    fmt_backup_finished_msg, fmt_log_encrypted_files, fmt_prog_backing_up, fmt_prog_copying,
    fmt_summary_created, fmt_summary_dest, fmt_summary_machine, fmt_summary_mode, tr, K,
};
use crate::targets::{
    exclude_rel_set, execute_backup_with_ctx, BackupExecCtx, EntryKind, Manifest, ManifestEntry,
    OutcomeStatus, MANIFEST_FILE,
};
use crate::win::{
    appdata_local, appdata_roaming, atomic_write, disk_free_bytes, read_text_no_bom,
    safe_file_stem, TempDirGuard,
};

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
