use std::env;
use std::fs;
use std::path::PathBuf;
use std::thread;

use anyhow::{bail, Context, Result};
use async_channel::Sender;

use super::lock::BackupLockGuard;
use super::preflight::required_restore_temp_bytes;
use super::{status_tag, RestoreOptions, WorkerEvent, WorkerOutcome};
use crate::cng::zeroize_string;
use crate::crypto::{
    decrypt_snapshot_archive_filtered, encrypt_snapshot_dir_with_progress, ENCRYPTED_ARCHIVE_FILE,
    PBKDF2_ITERATIONS,
};
use crate::discovery::save_manifest;
use crate::fs_ops::{dir_size_and_count, format_bytes};
use crate::i18n::{
    fmt_log_decrypt_failed, fmt_log_decrypted_files, fmt_msg_decrypt_failed, fmt_prog_applying,
    fmt_snap_crypto_log, fmt_snap_crypto_progress, fmt_snap_encrypted_msg, fmt_snap_unlocked_msg,
    tr, Lang, K,
};
use crate::targets::{
    build_builtin_items, execute_dynamic_restore_with_ctx, execute_restore_with_ctx, EntryKind,
    ItemOutcome, Manifest, ManifestEntry, OutcomeStatus, MANIFEST_FILE,
};
use crate::win::{
    disk_free_bytes, read_text_no_bom, unique_temp_path, validate_manifest_subdir, CancelToken,
    TempDirGuard,
};

pub fn spawn_restore_worker(
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    old_username: String,
    entries: Vec<ManifestEntry>,
    mut opts: RestoreOptions,
) {
    let total = entries.len();
    thread::spawn(move || {
        let lang = opts.lang;
        let builtins = build_builtin_items();
        let mut pw_opt = opts.password.take();
        let _backup_lock = match BackupLockGuard::acquire_if_exists(&backup_dir) {
            Ok(guard) => guard,
            Err(e) => {
                if let Some(ref mut pw) = pw_opt {
                    zeroize_string(pw);
                }
                let err_str = format!("{e:#}");
                let _ = tx.send_blocking(WorkerEvent::Log(format!("[ERR] {err_str}")));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleSnapOpFailed).into(),
                    message: err_str,
                });
                return;
            }
        };
        let selected_subdirs: Vec<String> = entries
            .iter()
            .filter_map(|e| validate_manifest_subdir(&e.subdir).ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        let cancel = opts.cancel.clone();

        let _temp_guard: Option<TempDirGuard>;
        let source_root = if backup_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
            let rrbak_path = backup_dir.join(ENCRYPTED_ARCHIVE_FILE);
            let rrbak_size = fs::metadata(&rrbak_path).map(|m| m.len()).unwrap_or(0);
            let required_tmp = required_restore_temp_bytes(rrbak_size);
            if !opts.allow_low_temp_space {
                if let Some(free_tmp) = disk_free_bytes(&env::temp_dir()) {
                    if rrbak_size > 0 && free_tmp < required_tmp {
                        if let Some(ref mut pw) = pw_opt {
                            zeroize_string(pw);
                        }
                        let _ = tx.send_blocking(WorkerEvent::Log(format!(
                            "[ERR] {}",
                            tr(lang, K::MsgTempLowSpace)
                        )));
                        let _ = tx.send_blocking(WorkerEvent::Finished {
                            was_backup: false,
                            outcome: WorkerOutcome::Error,
                            title: tr(lang, K::TitleLowDiskSpace).into(),
                            message: tr(lang, K::MsgTempLowSpace).into(),
                        });
                        return;
                    }
                }
            }
            let Some(mut pw) = pw_opt.take() else {
                let _ = tx.send_blocking(WorkerEvent::Log(tr(lang, K::LogPwMissing).into()));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleRestoreCancelled).into(),
                    message: tr(lang, K::MsgPwRequiredDecrypt).into(),
                });
                return;
            };
            let _ = tx.send_blocking(WorkerEvent::Progress(
                0,
                total.max(1),
                tr(lang, K::ProgDecrypting).into(),
            ));
            let _ = tx.send_blocking(WorkerEvent::Log(tr(lang, K::LogDecrypting).into()));

            let temp_dir = unique_temp_path("rust_restore_dec");
            _temp_guard = Some(TempDirGuard(temp_dir.clone()));
            let dec_res = decrypt_snapshot_archive_filtered(
                &rrbak_path,
                &temp_dir,
                &pw,
                Some(&selected_subdirs),
                cancel.as_ref(),
                |done, tot| {
                    if tot > 0 {
                        let step = ((done as u128 * total.max(1) as u128) / tot as u128) as usize;
                        let _ = tx.send_blocking(WorkerEvent::Progress(
                            step.min(total.max(1)),
                            total.max(1),
                            format!("{} ({})", tr(lang, K::ProgDecrypting), format_bytes(done)),
                        ));
                    }
                },
            );
            zeroize_string(&mut pw);
            match dec_res {
                Ok(st) => {
                    let _ = tx.send_blocking(WorkerEvent::Log(fmt_log_decrypted_files(
                        lang,
                        st.files,
                        &format_bytes(st.raw_bytes),
                    )));
                    temp_dir
                }
                Err(_) if cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                    let _ = tx.send_blocking(WorkerEvent::Finished {
                        was_backup: false,
                        outcome: WorkerOutcome::Cancelled,
                        title: tr(lang, K::TitleCancelled).into(),
                        message: tr(lang, K::MsgOperationCancelled).into(),
                    });
                    return;
                }
                Err(e) => {
                    let err_str = format!("{:#}", e);
                    let _ =
                        tx.send_blocking(WorkerEvent::Log(fmt_log_decrypt_failed(lang, &err_str)));
                    let _ = tx.send_blocking(WorkerEvent::Finished {
                        was_backup: false,
                        outcome: WorkerOutcome::Error,
                        title: tr(lang, K::TitleDecryptionFailed).into(),
                        message: fmt_msg_decrypt_failed(lang, &err_str),
                    });
                    return;
                }
            }
        } else {
            if let Some(ref mut pw) = pw_opt {
                zeroize_string(pw);
            }
            _temp_guard = None;
            backup_dir
        };

        let mut was_cancelled = false;
        let mut warn_or_err_items = 0usize;
        for (idx, entry) in entries.into_iter().enumerate() {
            if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                was_cancelled = true;
                break;
            }
            let step = idx + 1;
            let _ = tx.send_blocking(WorkerEvent::Progress(
                step,
                total,
                fmt_prog_applying(lang, &entry.display),
            ));

            let Ok(safe_subdir) = validate_manifest_subdir(&entry.subdir) else {
                let _ = tx.send_blocking(WorkerEvent::Log(format!(
                    "[ERR] {}: invalid manifest subdir ({})",
                    entry.display, entry.subdir
                )));
                continue;
            };
            let src = source_root.join(&safe_subdir);
            let mut log_fn = |msg: &str| {
                let _ = tx.send_blocking(WorkerEvent::Log(msg.to_string()));
            };
            let sub = opts.item_subkeys.get(&entry.id);

            let outcome = match entry.kind {
                EntryKind::BuiltIn => {
                    if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                        execute_restore_with_ctx(
                            def,
                            &src,
                            &opts.selected_packages,
                            sub,
                            lang,
                            cancel.as_ref(),
                            &mut log_fn,
                        )
                    } else {
                        ItemOutcome::err(tr(lang, K::OutUnexpectedBuiltin))
                    }
                }
                EntryKind::AppDataRoaming | EntryKind::AppDataLocal | EntryKind::CustomPath => {
                    execute_dynamic_restore_with_ctx(
                        &entry,
                        &src,
                        &old_username,
                        sub,
                        lang,
                        cancel.as_ref(),
                    )
                }
            };

            if matches!(
                outcome.status,
                OutcomeStatus::Warning | OutcomeStatus::Error
            ) {
                warn_or_err_items += 1;
            }
            let _ = tx.send_blocking(WorkerEvent::Log(format!(
                "[{}] {}: {}",
                status_tag(&outcome.status),
                entry.display,
                outcome.message
            )));
            if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                was_cancelled = true;
                break;
            }
        }

        if was_cancelled {
            let _ = tx.send_blocking(WorkerEvent::Log(format!(
                "[WARN] {}",
                tr(lang, K::TitleCancelled)
            )));
            let _ = tx.send_blocking(WorkerEvent::Finished {
                was_backup: false,
                outcome: WorkerOutcome::Cancelled,
                title: tr(lang, K::TitleCancelled).into(),
                message: tr(lang, K::MsgOperationCancelled).into(),
            });
        } else {
            let outcome = if warn_or_err_items > 0 {
                WorkerOutcome::Warning
            } else {
                WorkerOutcome::Success
            };
            let _ = tx.send_blocking(WorkerEvent::Log(tr(lang, K::LogRestoreFinished).into()));
            let mut done_msg = tr(lang, K::MsgRestoreComplete).to_string();
            if warn_or_err_items > 0 {
                done_msg.push_str(&format!("\n\nWarnings/Errors: {warn_or_err_items} item(s). See Activity Log for details."));
            }
            let _ = tx.send_blocking(WorkerEvent::Finished {
                was_backup: false,
                outcome,
                title: tr(lang, K::TitleRestoreComplete).into(),
                message: done_msg,
            });
        }
    });
}

/// Encrypt or decrypt an existing snapshot directory in the background.
pub fn spawn_snapshot_crypto_worker(
    tx: Sender<WorkerEvent>,
    snapshot_dir: PathBuf,
    mut password: String,
    encrypt: bool,
    lang: Lang,
    cancel: Option<CancelToken>,
) {
    thread::spawn(move || {
        let _ = tx.send_blocking(WorkerEvent::Progress(
            0,
            1,
            fmt_snap_crypto_progress(lang, encrypt),
        ));
        let _ = tx.send_blocking(WorkerEvent::Log(fmt_snap_crypto_log(
            lang,
            encrypt,
            &snapshot_dir.display().to_string(),
        )));

        let res: Result<String> = (|| {
            let _lock = BackupLockGuard::acquire_if_exists(&snapshot_dir)?;
            let mpath = snapshot_dir.join(MANIFEST_FILE);
            let content = read_text_no_bom(&mpath)?;
            let mut manifest: Manifest = serde_json::from_str(&content)?;
            if encrypt {
                if snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
                    bail!("{}", tr(lang, K::ErrSnapAlreadyEncrypted));
                }
                let st = encrypt_snapshot_dir_with_progress(
                    &snapshot_dir,
                    &password,
                    PBKDF2_ITERATIONS,
                    cancel.as_ref(),
                    |_, _| {},
                )?;
                manifest.schema_version = 2;
                manifest.encrypted = true;
                manifest.file_count = Some(st.files);
                manifest.total_bytes = Some(
                    fs::metadata(snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE))
                        .map(|m| m.len())
                        .unwrap_or(st.archive_bytes),
                );
                save_manifest(&snapshot_dir, &manifest)?;
                Ok(fmt_snap_encrypted_msg(
                    lang,
                    st.files,
                    &format_bytes(st.raw_bytes),
                    &format_bytes(st.archive_bytes),
                ))
            } else {
                let rrbak = snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE);
                if !rrbak.is_file() {
                    bail!("{}", tr(lang, K::ErrSnapNoArchive));
                }
                let st_dir = snapshot_dir.join(".unlock_staging");
                let _ = fs::remove_dir_all(&st_dir);
                fs::create_dir_all(&st_dir)?;
                let _st_guard = TempDirGuard(st_dir.clone());
                let st = decrypt_snapshot_archive_filtered(
                    &rrbak,
                    &st_dir,
                    &password,
                    None,
                    cancel.as_ref(),
                    |_, _| {},
                )?;
                // All chunks verified & extracted cleanly; promote entries into snapshot_dir.
                for ent in fs::read_dir(&st_dir)? {
                    let ent = ent?;
                    let dst = snapshot_dir.join(ent.file_name());
                    if dst.exists() {
                        if dst.is_dir() {
                            fs::remove_dir_all(&dst)?;
                        } else {
                            fs::remove_file(&dst)?;
                        }
                    }
                    fs::rename(ent.path(), &dst).with_context(|| {
                        format!("Failed to promote unlocked entry {}", dst.display())
                    })?;
                }
                drop(_st_guard);
                fs::remove_file(&rrbak).map_err(|e| {
                    anyhow::anyhow!(
                        "Decrypted snapshot files, but failed to remove {}: {e}",
                        rrbak.display()
                    )
                })?;
                let (sz_all, cnt_all) = dir_size_and_count(&snapshot_dir);
                manifest.encrypted = false;
                manifest.total_bytes = Some(sz_all);
                manifest.file_count = Some(cnt_all.max(st.files));
                save_manifest(&snapshot_dir, &manifest)?;
                Ok(fmt_snap_unlocked_msg(
                    lang,
                    st.files,
                    &format_bytes(st.raw_bytes),
                ))
            }
        })();
        zeroize_string(&mut password);

        match res {
            Ok(msg) => {
                let _ = tx.send_blocking(WorkerEvent::Progress(1, 1, tr(lang, K::ProgDone).into()));
                let _ = tx.send_blocking(WorkerEvent::Log(format!("[OK] {msg}")));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Success,
                    title: if encrypt {
                        tr(lang, K::TitleSnapEncrypted).into()
                    } else {
                        tr(lang, K::TitleSnapUnlocked).into()
                    },
                    message: msg,
                });
            }
            Err(_) if cancel.as_ref().is_some_and(CancelToken::is_cancelled) => {
                let _ = tx.send_blocking(WorkerEvent::Log(format!(
                    "[WARN] {}",
                    tr(lang, K::TitleCancelled)
                )));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Cancelled,
                    title: tr(lang, K::TitleCancelled).into(),
                    message: tr(lang, K::MsgOperationCancelled).into(),
                });
            }
            Err(e) => {
                let _ = tx.send_blocking(WorkerEvent::Log(format!("[ERR] {:#}", e)));
                let _ = tx.send_blocking(WorkerEvent::Finished {
                    was_backup: false,
                    outcome: WorkerOutcome::Error,
                    title: tr(lang, K::TitleSnapOpFailed).into(),
                    message: format!("{:#}", e),
                });
            }
        }
    });
}
