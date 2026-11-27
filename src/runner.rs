use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;

use anyhow::{bail, Result};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::crypto::{decrypt_snapshot_archive, encrypt_snapshot_dir, ENCRYPTED_ARCHIVE_FILE};
use crate::discovery::save_manifest;
use crate::fs_ops::{
    copy_path_with_mode, copy_selected_entries, dir_size, format_bytes, is_reparse_point,
    probe_path, CopyMode, CopyStats, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    builtin_item_texts, fmt_backup_finished_msg, fmt_copy_summary, fmt_log_backup_complete,
    fmt_log_backup_failed, fmt_log_decrypt_failed, fmt_log_decrypted_files,
    fmt_log_encrypted_files, fmt_msg_backup_failed, fmt_msg_decrypt_failed, fmt_prog_applying,
    fmt_prog_backing_up, fmt_prog_copying, fmt_restore_warning_text, fmt_snap_crypto_log,
    fmt_snap_crypto_progress, fmt_snap_encrypted_msg, fmt_snap_unlocked_msg, fmt_summary_created,
    fmt_summary_dest, fmt_summary_machine, fmt_summary_mode, tr, Lang, K,
};
use crate::items::{
    build_builtin_items, execute_backup_with_options_lang,
    execute_dynamic_restore_with_subkeys_lang, execute_restore_with_options_lang, BackupItem,
    EntryKind, ItemOutcome, Manifest, ManifestEntry, OutcomeStatus, ProbedItem, MANIFEST_FILE,
};
use crate::win::{appdata_local, appdata_roaming, AppPackage};

pub const WM_APP_WORKER: u32 = WM_APP + 1;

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

pub enum WorkerEvent {
    Log(String),
    Progress(usize, usize, String),
    Finished {
        was_backup: bool,
        title: String,
        message: String,
    },
    UpdateCheckFinished(Result<crate::updater::CheckOutcome, String>),
    UpdateReadyToRestart {
        version: String,
    },
    UpdateFailed(String),
}

#[derive(Clone)]
pub struct AppDataChoice {
    pub scope_roaming: bool,
    pub folder: String,
    pub badge: String,
    pub checked: bool,
}

impl AppDataChoice {
    pub fn label(&self) -> String {
        let scope = if self.scope_roaming {
            "Roaming"
        } else {
            "Local"
        };
        format!("{}\\{}", scope, self.folder)
    }
}

#[derive(Clone)]
pub struct CustomChoice {
    pub path: PathBuf,
    pub badge: String,
    pub checked: bool,
}

#[derive(Clone, Default)]
pub struct BackupOptions {
    pub incremental: bool,
    pub password: Option<String>,
    pub builtin_subkeys: HashMap<String, HashSet<String>>,
    pub appdata_subkeys: HashMap<String, HashSet<String>>,
    pub custom_subkeys: HashMap<PathBuf, HashSet<String>>,
    pub lang: Lang,
}

#[derive(Clone, Default)]
pub struct RestoreOptions {
    pub password: Option<String>,
    pub selected_packages: Vec<AppPackage>,
    pub item_subkeys: HashMap<String, HashSet<String>>,
    pub lang: Lang,
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn post_worker_wakeup(hwnd_raw: isize) {
    unsafe {
        PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0);
    }
}

pub fn scan_appdata_choices() -> Vec<AppDataChoice> {
    let mut choices = Vec::new();
    for (scope_roaming, base, skip) in [
        (true, appdata_roaming(), &["microsoft"][..]),
        (false, appdata_local(), LOCAL_APPDATA_SYSTEM_SKIP),
    ] {
        if let Ok(entries) = fs::read_dir(&base) {
            for entry in entries.flatten() {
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

fn sub_entry_names(set: &HashSet<String>) -> HashSet<String> {
    set.iter()
        .filter_map(|k| k.strip_prefix("entry::"))
        .map(str::to_string)
        .collect()
}

/// Core synchronous backup execution shared by GUI worker and headless `--auto-backup`.
pub fn run_backup_sync(
    backup_dir: &Path,
    created_iso: &str,
    selection: BackupSelection,
    opts: &BackupOptions,
    mut on_progress: impl FnMut(usize, usize, &str),
    mut on_log: impl FnMut(&str),
) -> Result<(String, u64)> {
    let total = selection.total();
    let BackupSelection {
        builtin: picked_builtin,
        appdata: picked_appdata,
        custom: picked_custom,
    } = selection;
    fs::create_dir_all(backup_dir)?;

    let copy_mode = if opts.incremental && opts.password.is_none() {
        CopyMode::Incremental
    } else {
        CopyMode::Full
    };

    // If overwriting an incremental dir with plaintext, remove stale encrypted archive if any
    let rrbak = backup_dir.join(ENCRYPTED_ARCHIVE_FILE);
    if opts.password.is_none() && rrbak.exists() {
        let _ = fs::remove_file(&rrbak);
    }

    let lang = opts.lang;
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

    let mut step = 0usize;

    for item in picked_builtin {
        step += 1;
        on_progress(step, total, &fmt_prog_backing_up(lang, &item.display));

        let item_dest = backup_dir.join(&item.subdir);
        let _ = fs::create_dir_all(&item_dest);
        let sub = opts.builtin_subkeys.get(&item.id);
        let outcome = execute_backup_with_options_lang(&item, &item_dest, copy_mode, sub, lang);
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
        step += 1;
        let scope_label = if app.scope_roaming {
            "Roaming"
        } else {
            "Local"
        };
        let label = format!("AppData| {}\\{}", scope_label, app.folder);
        on_progress(step, total, &fmt_prog_copying(lang, &label));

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
        let dst = backup_dir.join(&subdir);
        let app_key = app.label();
        let stats = match opts.appdata_subkeys.get(&app_key) {
            Some(set) => copy_selected_entries(
                &src,
                &dst,
                &sub_entry_names(set),
                CACHE_DIR_EXCLUDES,
                &["log", "tmp"],
                copy_mode,
            ),
            None => copy_path_with_mode(&src, &dst, CACHE_DIR_EXCLUDES, &["log", "tmp"], copy_mode),
        };
        let outcome = stats_to_outcome_lang(tr(lang, K::VerbCopied), stats, lang);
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

    for (idx, custom) in picked_custom.into_iter().enumerate() {
        step += 1;
        let name = custom
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("item")
            .to_string();
        let label = format!("Custom | {}", custom.path.display());
        on_progress(step, total, &fmt_prog_copying(lang, &label));

        let subdir = format!(r"Custom\{}_{}", idx, sanitize_filename(&name));
        let dst = backup_dir.join(&subdir);
        let stats = match opts.custom_subkeys.get(&custom.path) {
            Some(set) if custom.path.is_dir() => copy_selected_entries(
                &custom.path,
                &dst,
                &sub_entry_names(set),
                &[],
                &[],
                copy_mode,
            ),
            _ => copy_path_with_mode(&custom.path, &dst, &[], &[], copy_mode),
        };
        let outcome = stats_to_outcome_lang(tr(lang, K::VerbCopied), stats, lang);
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
                id: format!("custom::{}", idx),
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

    let manifest = Manifest {
        schema_version: 1,
        created_at: created_iso.to_string(),
        hostname: env::var("COMPUTERNAME").unwrap_or_default(),
        username: env::var("USERNAME").unwrap_or_default(),
        encrypted: opts.password.is_some(),
        items: manifest_items,
    };
    save_manifest(backup_dir, &manifest)?;
    let _ = fs::write(
        backup_dir.join("BACKUP_SUMMARY.txt"),
        summary_lines.join("\r\n"),
    );

    if let Some(pw) = &opts.password {
        on_progress(total, total, tr(lang, K::ProgCompressing));
        on_log(tr(lang, K::LogCompressing));
        let estats = encrypt_snapshot_dir(backup_dir, pw)?;
        on_log(&fmt_log_encrypted_files(
            lang,
            estats.files,
            &format_bytes(estats.raw_bytes),
            &format_bytes(estats.archive_bytes),
        ));
    }

    let sz = dir_size(backup_dir);
    let msg = fmt_backup_finished_msg(
        lang,
        &backup_dir.display().to_string(),
        &format_bytes(sz),
        opts.password.is_some(),
    );
    Ok((msg, sz))
}

pub fn spawn_backup_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    created_iso: String,
    selection: BackupSelection,
    opts: BackupOptions,
) {
    thread::spawn(move || {
        let lang = opts.lang;
        let post = || post_worker_wakeup(hwnd_raw);
        let res = run_backup_sync(
            &backup_dir,
            &created_iso,
            selection,
            &opts,
            |step, total, status| {
                let _ = tx.send(WorkerEvent::Progress(step, total, status.to_string()));
                post();
            },
            |line| {
                let _ = tx.send(WorkerEvent::Log(line.to_string()));
                post();
            },
        );
        match res {
            Ok((msg, sz)) => {
                let _ = tx.send(WorkerEvent::Log(fmt_log_backup_complete(
                    lang,
                    &format_bytes(sz),
                )));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: true,
                    title: tr(lang, K::TitleBackupComplete).into(),
                    message: msg,
                });
            }
            Err(e) => {
                let err_str = format!("{:#}", e);
                let _ = tx.send(WorkerEvent::Log(fmt_log_backup_failed(lang, &err_str)));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: true,
                    title: tr(lang, K::TitleBackupFailed).into(),
                    message: fmt_msg_backup_failed(lang, &err_str),
                });
            }
        }
        post();
    });
}

pub fn spawn_restore_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    backup_dir: PathBuf,
    old_username: String,
    entries: Vec<ManifestEntry>,
    opts: RestoreOptions,
) {
    let total = entries.len();
    thread::spawn(move || {
        let lang = opts.lang;
        let post = || post_worker_wakeup(hwnd_raw);
        let builtins = build_builtin_items();

        let _temp_guard: Option<TempDirGuard>;
        let source_root = if backup_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
            let Some(pw) = opts.password.as_deref() else {
                let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogPwMissing).into()));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    title: tr(lang, K::TitleRestoreCancelled).into(),
                    message: tr(lang, K::MsgPwRequiredDecrypt).into(),
                });
                post();
                return;
            };
            let _ = tx.send(WorkerEvent::Progress(
                0,
                total.max(1),
                tr(lang, K::ProgDecrypting).into(),
            ));
            let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogDecrypting).into()));
            post();

            let temp_dir = env::temp_dir().join(format!(
                "rust_restore_dec_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            ));
            match decrypt_snapshot_archive(&backup_dir.join(ENCRYPTED_ARCHIVE_FILE), &temp_dir, pw)
            {
                Ok(st) => {
                    let _ = tx.send(WorkerEvent::Log(fmt_log_decrypted_files(
                        lang,
                        st.files,
                        &format_bytes(st.raw_bytes),
                    )));
                    post();
                    _temp_guard = Some(TempDirGuard(temp_dir.clone()));
                    temp_dir
                }
                Err(e) => {
                    let _ = fs::remove_dir_all(&temp_dir);
                    let err_str = format!("{:#}", e);
                    let _ = tx.send(WorkerEvent::Log(fmt_log_decrypt_failed(lang, &err_str)));
                    let _ = tx.send(WorkerEvent::Finished {
                        was_backup: false,
                        title: tr(lang, K::TitleDecryptionFailed).into(),
                        message: fmt_msg_decrypt_failed(lang, &err_str),
                    });
                    post();
                    return;
                }
            }
        } else {
            _temp_guard = None;
            backup_dir
        };

        for (idx, entry) in entries.into_iter().enumerate() {
            let step = idx + 1;
            let _ = tx.send(WorkerEvent::Progress(
                step,
                total,
                fmt_prog_applying(lang, &entry.display),
            ));
            post();

            let src = source_root.join(&entry.subdir);
            let mut log_fn = |msg: &str| {
                let _ = tx.send(WorkerEvent::Log(msg.to_string()));
                post();
            };
            let sub = opts.item_subkeys.get(&entry.id);

            let outcome = match entry.kind {
                EntryKind::BuiltIn => {
                    if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                        execute_restore_with_options_lang(
                            def,
                            &src,
                            &opts.selected_packages,
                            sub,
                            lang,
                            &mut log_fn,
                        )
                    } else {
                        ItemOutcome::err(tr(lang, K::OutUnexpectedBuiltin))
                    }
                }
                EntryKind::AppDataRoaming | EntryKind::AppDataLocal | EntryKind::CustomPath => {
                    execute_dynamic_restore_with_subkeys_lang(
                        &entry,
                        &src,
                        &old_username,
                        sub,
                        lang,
                    )
                }
            };

            let _ = tx.send(WorkerEvent::Log(format!(
                "[{}] {}: {}",
                status_tag(&outcome.status),
                entry.display,
                outcome.message
            )));
            post();
        }

        let _ = tx.send(WorkerEvent::Log(tr(lang, K::LogRestoreFinished).into()));
        let _ = tx.send(WorkerEvent::Finished {
            was_backup: false,
            title: tr(lang, K::TitleRestoreComplete).into(),
            message: tr(lang, K::MsgRestoreComplete).into(),
        });
        post();
    });
}

/// Encrypt or decrypt an existing snapshot directory in the background.
pub fn spawn_snapshot_crypto_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    snapshot_dir: PathBuf,
    password: String,
    encrypt: bool,
    lang: Lang,
) {
    thread::spawn(move || {
        let post = || post_worker_wakeup(hwnd_raw);
        let _ = tx.send(WorkerEvent::Progress(
            0,
            1,
            fmt_snap_crypto_progress(lang, encrypt),
        ));
        let _ = tx.send(WorkerEvent::Log(fmt_snap_crypto_log(
            lang,
            encrypt,
            &snapshot_dir.display().to_string(),
        )));
        post();

        let res: Result<String> = (|| {
            let mpath = snapshot_dir.join(MANIFEST_FILE);
            let content = fs::read_to_string(&mpath)?;
            let mut manifest: Manifest =
                serde_json::from_str(content.trim_start_matches('\u{FEFF}'))?;
            if encrypt {
                if snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file() {
                    bail!("{}", tr(lang, K::ErrSnapAlreadyEncrypted));
                }
                let st = encrypt_snapshot_dir(&snapshot_dir, &password)?;
                manifest.encrypted = true;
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
                let st = decrypt_snapshot_archive(&rrbak, &snapshot_dir, &password)?;
                manifest.encrypted = false;
                save_manifest(&snapshot_dir, &manifest)?;
                let _ = fs::remove_file(&rrbak);
                Ok(fmt_snap_unlocked_msg(
                    lang,
                    st.files,
                    &format_bytes(st.raw_bytes),
                ))
            }
        })();

        match res {
            Ok(msg) => {
                let _ = tx.send(WorkerEvent::Progress(1, 1, tr(lang, K::ProgDone).into()));
                let _ = tx.send(WorkerEvent::Log(format!("[OK] {msg}")));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    title: if encrypt {
                        tr(lang, K::TitleSnapEncrypted).into()
                    } else {
                        tr(lang, K::TitleSnapUnlocked).into()
                    },
                    message: msg,
                });
            }
            Err(e) => {
                let _ = tx.send(WorkerEvent::Log(format!("[ERR] {:#}", e)));
                let _ = tx.send(WorkerEvent::Finished {
                    was_backup: false,
                    title: tr(lang, K::TitleSnapOpFailed).into(),
                    message: format!("{:#}", e),
                });
            }
        }
        post();
    });
}

#[cfg(test)]
pub fn stats_to_outcome(verb: &str, stats: CopyStats) -> ItemOutcome {
    stats_to_outcome_lang(verb, stats, Lang::En)
}

pub fn stats_to_outcome_lang(verb: &str, stats: CopyStats, lang: Lang) -> ItemOutcome {
    if stats.files == 0 && stats.unchanged == 0 && stats.errors.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNothingToCopy));
    }
    let (clean, msg) = fmt_copy_summary(
        lang,
        verb,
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

pub fn status_tag(status: &OutcomeStatus) -> &'static str {
    match status {
        OutcomeStatus::Ok => "OK",
        OutcomeStatus::Skipped => "SKIP",
        OutcomeStatus::Warning => "WARN",
        OutcomeStatus::Error => "ERR",
    }
}

pub struct BackupSelection {
    pub builtin: Vec<BackupItem>,
    pub appdata: Vec<AppDataChoice>,
    pub custom: Vec<CustomChoice>,
}

impl BackupSelection {
    pub fn total(&self) -> usize {
        self.builtin.len() + self.appdata.len() + self.custom.len()
    }
}

pub fn collect_backup_selection(
    probed: &[ProbedItem],
    backup_checked: &[bool],
    appdata_choices: &[AppDataChoice],
    custom_choices: &[CustomChoice],
) -> BackupSelection {
    BackupSelection {
        builtin: probed
            .iter()
            .enumerate()
            .filter(|(i, _)| backup_checked.get(*i).copied().unwrap_or(false))
            .map(|(_, p)| p.item.clone())
            .collect(),
        appdata: appdata_choices
            .iter()
            .filter(|c| c.checked)
            .cloned()
            .collect(),
        custom: custom_choices
            .iter()
            .filter(|c| c.checked)
            .cloned()
            .collect(),
    }
}

pub fn normalize_backup_target_root(mut root: PathBuf) -> PathBuf {
    // Avoid nesting a new Backup_* inside an existing snapshot when user browsed directly to one.
    if root.join(MANIFEST_FILE).is_file() {
        if let Some(parent) = root.parent() {
            root = parent.to_path_buf();
        }
    }
    root
}

pub fn collect_restore_entries(items: &[ManifestEntry], checked: &[bool]) -> Vec<ManifestEntry> {
    items
        .iter()
        .enumerate()
        .filter(|(i, _)| checked.get(*i).copied().unwrap_or(false))
        .map(|(_, e)| e.clone())
        .collect()
}

#[cfg(test)]
pub fn build_restore_warning(snap_name: &str, entries: &[ManifestEntry], is_admin: bool) -> String {
    build_restore_warning_lang(snap_name, entries, is_admin, Lang::En)
}

pub fn build_restore_warning_lang(
    snap_name: &str,
    entries: &[ManifestEntry],
    is_admin: bool,
    lang: Lang,
) -> String {
    let admin_items: Vec<&str> = entries
        .iter()
        .filter(|e| e.needs_admin && e.restorable)
        .map(|e| {
            if lang != Lang::En && e.kind == EntryKind::BuiltIn {
                builtin_item_texts(lang, &e.id)
                    .map(|t| t.short_name)
                    .unwrap_or(e.display.as_str())
            } else {
                e.display.as_str()
            }
        })
        .collect();
    fmt_restore_warning_text(lang, snap_name, entries.len(), &admin_items, is_admin)
}

pub fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::ItemStrategy;
    use crate::theme::CellTone;

    fn sample_manifest_entry(id: &str, restorable: bool, needs_admin: bool) -> ManifestEntry {
        ManifestEntry {
            id: id.into(),
            display: format!("Cat | {}", id),
            category: "Cat".into(),
            subdir: id.into(),
            restorable,
            restore_note: "copy back".into(),
            kind: EntryKind::BuiltIn,
            target_name: None,
            original_path: None,
            needs_admin,
        }
    }

    #[test]
    fn sanitize_filename_replaces_all_windows_reserved_chars() {
        assert_eq!(
            sanitize_filename(r#"a\b/c:d*e?f"g<h>i|j.txt"#),
            "a_b_c_d_e_f_g_h_i_j.txt"
        );
        assert_eq!(sanitize_filename("normal-file_1.txt"), "normal-file_1.txt");
    }

    #[test]
    fn status_tag_maps_all_outcome_variants() {
        assert_eq!(status_tag(&OutcomeStatus::Ok), "OK");
        assert_eq!(status_tag(&OutcomeStatus::Skipped), "SKIP");
        assert_eq!(status_tag(&OutcomeStatus::Warning), "WARN");
        assert_eq!(status_tag(&OutcomeStatus::Error), "ERR");
    }

    #[test]
    fn stats_to_outcome_handles_empty_clean_and_errors() {
        let skipped = stats_to_outcome("copied", CopyStats::default());
        assert!(matches!(skipped.status, OutcomeStatus::Skipped));

        let ok = stats_to_outcome(
            "copied",
            CopyStats {
                files: 3,
                bytes: 2048,
                ..Default::default()
            },
        );
        assert!(matches!(ok.status, OutcomeStatus::Ok));
        assert_eq!(ok.message, "copied (3 files, 2 KB)");

        let inc_ok = stats_to_outcome(
            "copied",
            CopyStats {
                unchanged: 4,
                ..Default::default()
            },
        );
        assert!(matches!(inc_ok.status, OutcomeStatus::Ok));
        assert_eq!(inc_ok.message, "copied (0 files, 0 B; 4 unchanged)");

        let warn = stats_to_outcome(
            "restored",
            CopyStats {
                files: 1,
                bytes: 512,
                errors: vec!["access denied".into(), "locked".into()],
                ..Default::default()
            },
        );
        assert!(matches!(warn.status, OutcomeStatus::Warning));
        assert_eq!(
            warn.message,
            "restored (1 files, 512 B) [2 errors, e.g. access denied]"
        );

        let warn_zero_files = stats_to_outcome(
            "copied",
            CopyStats {
                errors: vec!["not found".into()],
                ..Default::default()
            },
        );
        assert!(matches!(warn_zero_files.status, OutcomeStatus::Warning));
    }

    #[test]
    fn appdata_choice_label_formats_scope_and_folder() {
        let roaming = AppDataChoice {
            scope_roaming: true,
            folder: "Code".into(),
            badge: "1 files, 10 B".into(),
            checked: false,
        };
        let local = AppDataChoice {
            scope_roaming: false,
            folder: "UniGetUI".into(),
            badge: "2 files, 20 B".into(),
            checked: true,
        };
        assert_eq!(roaming.label(), r"Roaming\Code");
        assert_eq!(local.label(), r"Local\UniGetUI");
    }

    #[test]
    fn collect_backup_selection_filters_checked_items() {
        let mk_probed = |id: &str| ProbedItem {
            item: BackupItem {
                id: id.into(),
                display: id.into(),
                category: "Cat".into(),
                subdir: id.into(),
                default_on: true,
                restorable: true,
                restore_note: "copy".into(),
                needs_admin_restore: false,
                strategy: ItemStrategy::EnvVars,
            },
            status_badge: "ready".into(),
            suggested_on: true,
            found: true,
            badge_tone: CellTone::Green,
        };

        let probed = vec![mk_probed("one"), mk_probed("two")];
        let appdata = vec![
            AppDataChoice {
                scope_roaming: true,
                folder: "Keep".into(),
                badge: "1 files, 1 B".into(),
                checked: true,
            },
            AppDataChoice {
                scope_roaming: false,
                folder: "Skip".into(),
                badge: "1 files, 1 B".into(),
                checked: false,
            },
        ];
        let custom = vec![
            CustomChoice {
                path: PathBuf::from(r"D:\Skip"),
                badge: "1 files, 1 B".into(),
                checked: false,
            },
            CustomChoice {
                path: PathBuf::from(r"D:\Keep"),
                badge: "1 files, 1 B".into(),
                checked: true,
            },
        ];

        let sel = collect_backup_selection(&probed, &[true], &appdata, &custom);
        assert_eq!(sel.builtin.len(), 1);
        assert_eq!(sel.builtin[0].id, "one");
        assert_eq!(sel.appdata.len(), 1);
        assert_eq!(sel.appdata[0].folder, "Keep");
        assert_eq!(sel.custom.len(), 1);
        assert_eq!(sel.custom[0].path, PathBuf::from(r"D:\Keep"));
        assert_eq!(sel.total(), 3);
    }

    #[test]
    fn normalize_backup_target_root_steps_up_when_manifest_exists() {
        let base = std::env::temp_dir().join(format!("runner_norm_root_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let snap = base.join("Backup_2026-11-26");
        let plain = base.join("PlainRoot");
        fs::create_dir_all(&snap).unwrap();
        fs::create_dir_all(&plain).unwrap();
        fs::write(snap.join(MANIFEST_FILE), "{}").unwrap();

        assert_eq!(normalize_backup_target_root(snap), base);
        assert_eq!(normalize_backup_target_root(plain.clone()), plain);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn collect_restore_entries_and_build_restore_warning_work_accurately() {
        let items = vec![
            sample_manifest_entry("hosts", true, true),
            sample_manifest_entry("scheduled_tasks", false, true),
            sample_manifest_entry("desktop", true, false),
        ];

        let selected = collect_restore_entries(&items, &[true, true]);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].id, "hosts");
        assert_eq!(selected[1].id, "scheduled_tasks");

        let non_admin_warn = build_restore_warning("Snap1", &selected, false);
        assert!(non_admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
        assert!(non_admin_warn.contains("NOTE: Not running as Administrator"));
        assert!(non_admin_warn.contains("Cat | hosts"));
        assert!(!non_admin_warn.contains("scheduled_tasks"));

        let admin_warn = build_restore_warning("Snap1", &selected, true);
        assert!(admin_warn.contains("Apply 2 selected item(s) from 'Snap1'"));
        assert!(!admin_warn.contains("Not running as Administrator"));
    }

    #[test]
    fn e2e_encrypted_backup_discovery_decryption_and_selective_restore() {
        let base = std::env::temp_dir().join(format!("runner_e2e_enc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src_dir = base.join("src_tools");
        let root_dir = base.join("backup_root");
        let snap_dir = root_dir.join("Backup_2026-11-27_100000");
        fs::create_dir_all(src_dir.join("keep_sub")).unwrap();
        fs::write(src_dir.join("keep_sub").join("k.txt"), b"keep_val").unwrap();
        fs::write(src_dir.join("drop.txt"), b"drop_val").unwrap();

        let sel = BackupSelection {
            builtin: Vec::new(),
            appdata: Vec::new(),
            custom: vec![CustomChoice {
                path: src_dir.clone(),
                badge: "2 files".into(),
                checked: true,
            }],
        };
        let opts = BackupOptions {
            incremental: false,
            password: Some("Pass#1234".into()),
            ..Default::default()
        };
        run_backup_sync(
            &snap_dir,
            "2026-11-27T10:00:00",
            sel,
            &opts,
            |_, _, _| {},
            |_| {},
        )
        .unwrap();

        let snaps = crate::discovery::discover_snapshots(&root_dir);
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].encrypted);
        assert!(snaps[0].combo_label().starts_with("[LOCKED] "));
        assert!(!snap_dir.join("Custom").exists());
        assert!(snap_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file());

        // Decrypt and selectively restore only keep_sub into a fresh target
        let dec_dir = base.join("dec");
        decrypt_snapshot_archive(
            &snap_dir.join(ENCRYPTED_ARCHIVE_FILE),
            &dec_dir,
            "Pass#1234",
        )
        .unwrap();

        let mut entry = snaps[0].manifest.items[0].clone();
        let restored_target = base.join("restored_tools");
        entry.original_path = Some(restored_target.to_string_lossy().to_string());
        let subkeys = HashSet::from(["entry::keep_sub".to_string()]);
        let out = execute_dynamic_restore_with_subkeys_lang(
            &entry,
            &dec_dir.join(&entry.subdir),
            "",
            Some(&subkeys),
            Lang::En,
        );
        assert!(matches!(out.status, OutcomeStatus::Ok));
        assert_eq!(
            fs::read_to_string(restored_target.join("keep_sub").join("k.txt")).unwrap(),
            "keep_val"
        );
        assert!(!restored_target.join("drop.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }
}
