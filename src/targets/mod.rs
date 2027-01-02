//! Built-in backup/restore catalog, directory tree probing, and execution targets.

mod browsers;
mod catalog;
mod common;
mod dev;
mod packages;
pub mod system;
mod tree;

#[cfg(test)]
mod tests;

pub use catalog::{build_builtin_items, probe_all, probe_all_lang};
#[cfg(test)]
pub(crate) use common::create_pre_restore_dir_in;
pub use dev::find_steam_dir;
pub use tree::*;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fs_ops::{
    copy_path_with_options, copy_selected_entries_with_options, CopyMode, CopyOptions, CopyStats,
    CACHE_DIR_EXCLUDES,
};
use crate::i18n::{fmt_process_running, fmt_ref_only_path, fmt_restored_to, tr, Lang, K};
use crate::theme::CellTone;
#[cfg(test)]
use crate::win::PackageSource;
use crate::win::{
    appdata_local, appdata_roaming, is_process_running, remap_user_path,
    validate_custom_restore_path, validate_single_segment_name, AppPackage, CancelToken,
};

use browsers::{backup_chromium_ctx, restore_chromium_opts};
use common::{
    backup_folder_pairs_ctx, pre_backup_dir_if_small, pre_backup_file_if_exists,
    restore_folder_pairs_opts, summarize_copy_stats_lang,
};
use dev::{
    backup_code_editor_ctx, backup_steam_ctx, backup_terminal_ps_ctx, restore_code_editor_opts,
    restore_steam_opts, restore_terminal_ps_opts,
};
use packages::{backup_apps_list_opts, backup_store_apps, restore_packages};
use system::{
    backup_activation, backup_env_vars, backup_fonts_ctx, backup_hosts, backup_network_ref,
    backup_registry_opts, backup_scheduled_tasks, backup_system_ref, backup_wifi_opts,
    restore_env_vars, restore_fonts_opts, restore_hosts, restore_registry_opts, restore_wifi_opts,
};

pub const MANIFEST_FILE: &str = "backup_manifest.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum EntryKind {
    #[default]
    BuiltIn,
    AppDataRoaming,
    AppDataLocal,
    CustomPath,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Manifest {
    #[serde(default)]
    pub schema_version: u32,
    pub created_at: String,
    pub hostname: String,
    pub username: String,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub file_count: Option<usize>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    pub items: Vec<ManifestEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestEntry {
    pub id: String,
    pub display: String,
    pub category: String,
    pub subdir: String,
    pub restorable: bool,
    pub restore_note: String,
    #[serde(default)]
    pub kind: EntryKind,
    #[serde(default)]
    pub target_name: Option<String>,
    #[serde(default)]
    pub original_path: Option<String>,
    #[serde(default)]
    pub needs_admin: bool,
}

#[derive(Debug, Clone)]
pub enum OutcomeStatus {
    Ok,
    Skipped,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct ItemOutcome {
    pub status: OutcomeStatus,
    pub message: String,
}

impl ItemOutcome {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Ok,
            message: msg.into(),
        }
    }
    pub fn skipped(msg: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Skipped,
            message: msg.into(),
        }
    }
    pub fn warn(msg: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Warning,
            message: msg.into(),
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Error,
            message: msg.into(),
        }
    }
}

#[derive(Clone)]
pub enum ItemStrategy {
    /// Copy one or more (name, path) folders/files back and forth.
    FolderPairs {
        pairs: Vec<(String, PathBuf)>,
        exclude_caches: bool,
    },
    /// Chromium-based browser profile (bookmarks, preferences, extensions).
    ChromiumBrowser {
        user_data_dir: PathBuf,
        process_exe: &'static str,
    },
    /// Firefox / Zen Gecko browser profile directory.
    GeckoBrowser {
        root_dir: PathBuf,
        process_exe: &'static str,
    },
    /// Steam config, userdata, and library manifest list.
    SteamConfig,
    /// Installed apps list (Uninstall registry + winget export).
    AppsList,
    /// Microsoft Store / Appx list.
    StoreApps,
    /// User & System env vars (JSON + readable text; safe PATH merge on restore).
    EnvVars,
    /// Windows hosts file.
    HostsFile,
    /// Common Windows user setup registry keys.
    RegistrySetup,
    /// User-installed fonts.
    UserFonts,
    /// Non-Microsoft scheduled tasks.
    ScheduledTasks,
    /// System reference (Drivers, Services, Power Plan).
    SystemRef,
    /// WiFi profiles & keys.
    WiFiProfiles,
    /// Network adapters & IP/DNS config.
    NetworkRef,
    /// VS Code / Cursor settings + extensions list.
    CodeEditor {
        name: &'static str,
        user_dir: PathBuf,
        cli_cmd: &'static str,
    },
    /// Windows Terminal + PowerShell profiles.
    TerminalAndPs,
    /// Windows & Office activation info.
    ActivationInfo,
}

#[derive(Clone)]
pub struct BackupItem {
    pub id: String,
    pub display: String,
    pub category: String,
    pub subdir: String,
    pub default_on: bool,
    pub restorable: bool,
    pub restore_note: String,
    pub needs_admin_restore: bool,
    pub strategy: ItemStrategy,
}

#[derive(Clone)]
pub struct ProbedItem {
    pub item: BackupItem,
    pub status_badge: String,
    pub suggested_on: bool,
    pub found: bool,
    pub badge_tone: CellTone,
    pub est_bytes: u64,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubItemChoice {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub checked: bool,
}

/// Multi-level inline tree node (depth 1..=4, where root item is depth 0 -> max 5 levels).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub key: String,
    pub rel_path: Option<String>,
    pub fs_path: Option<PathBuf>,
    pub exclude_caches: bool,
    pub is_chromium_profile: bool,
    pub label: String,
    pub detail: String,
    pub detail_tone: CellTone,
    pub depth: u8,
    pub expandable: bool,
    pub expanded: bool,
    pub checked: bool,
    pub children_loaded: bool,
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    pub fn leaf(
        key: impl Into<String>,
        label: impl Into<String>,
        detail: impl Into<String>,
        depth: u8,
    ) -> Self {
        Self::leaf_toned(key, label, detail, CellTone::Text, depth)
    }

    pub fn leaf_toned(
        key: impl Into<String>,
        label: impl Into<String>,
        detail: impl Into<String>,
        detail_tone: CellTone,
        depth: u8,
    ) -> Self {
        Self {
            key: key.into(),
            rel_path: None,
            fs_path: None,
            exclude_caches: false,
            is_chromium_profile: false,
            label: label.into(),
            detail: detail.into(),
            detail_tone,
            depth,
            expandable: false,
            expanded: false,
            checked: true,
            children_loaded: false,
            children: Vec::new(),
        }
    }
}

pub struct BackupExecCtx<'a> {
    pub mode: CopyMode,
    pub mirror: bool,
    pub subkeys: Option<&'a HashSet<String>>,
    pub lang: Lang,
    pub cancel: Option<&'a CancelToken>,
}

#[cfg(test)]
pub fn execute_backup_with_options(
    item: &BackupItem,
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
) -> ItemOutcome {
    execute_backup_with_options_lang(item, dest, mode, subkeys, Lang::En)
}

#[cfg(test)]
pub fn execute_backup_with_options_lang(
    item: &BackupItem,
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let ctx = BackupExecCtx {
        mode,
        mirror: false,
        subkeys,
        lang,
        cancel: None,
    };
    execute_backup_with_ctx(item, dest, &ctx, &mut |_| {})
}

pub fn execute_backup_with_ctx(
    item: &BackupItem,
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let (mode, subkeys, lang) = (ctx.mode, ctx.subkeys, ctx.lang);
    if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }
    match &item.strategy {
        ItemStrategy::FolderPairs {
            pairs,
            exclude_caches,
        } => backup_folder_pairs_ctx(pairs, dest, *exclude_caches, ctx, on_bytes),

        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            backup_chromium_ctx(user_data_dir, dest, ctx, on_bytes)
        }

        ItemStrategy::GeckoBrowser {
            root_dir,
            process_exe,
        } => {
            if !root_dir.exists() {
                return ItemOutcome::skipped(tr(lang, K::OutFirefoxNotFound));
            }
            let excl_rels = exclude_rel_set(subkeys);
            let copy_opts = CopyOptions {
                exclude_dirs: CACHE_DIR_EXCLUDES,
                exclude_exts: &["tmp", "log"],
                exclude_rel_paths: &excl_rels,
                rel_prefix: "",
                mode,
                mirror: ctx.mirror,
                cancel: ctx.cancel,
            };
            let stats = match entry_name_set(subkeys) {
                Some(names) => {
                    copy_selected_entries_with_options(root_dir, dest, &names, &copy_opts, on_bytes)
                }
                None => copy_path_with_options(root_dir, dest, &copy_opts, on_bytes),
            };
            let label = if *process_exe == "firefox.exe" {
                tr(lang, K::OutFirefoxBackedUp).to_string()
            } else {
                format!("Backed up {process_exe} profile")
            };
            summarize_copy_stats_lang(&label, stats, lang)
        }

        ItemStrategy::SteamConfig => backup_steam_ctx(dest, ctx, on_bytes),
        ItemStrategy::AppsList => backup_apps_list_opts(dest, subkeys, lang, ctx.cancel),
        ItemStrategy::StoreApps => backup_store_apps(dest, lang, ctx.cancel),
        ItemStrategy::EnvVars => backup_env_vars(dest, lang),
        ItemStrategy::HostsFile => backup_hosts(dest, mode, lang),
        ItemStrategy::RegistrySetup => backup_registry_opts(dest, subkeys, lang, ctx.cancel),
        ItemStrategy::UserFonts => backup_fonts_ctx(dest, ctx, on_bytes),
        ItemStrategy::ScheduledTasks => backup_scheduled_tasks(dest, lang, ctx.cancel),
        ItemStrategy::SystemRef => backup_system_ref(dest, lang, ctx.cancel),
        ItemStrategy::WiFiProfiles => backup_wifi_opts(dest, subkeys, lang, ctx.cancel),
        ItemStrategy::NetworkRef => backup_network_ref(dest, lang, ctx.cancel),
        ItemStrategy::CodeEditor {
            name,
            user_dir,
            cli_cmd,
        } => backup_code_editor_ctx(name, user_dir, cli_cmd, dest, ctx, on_bytes),
        ItemStrategy::TerminalAndPs => backup_terminal_ps_ctx(dest, ctx, on_bytes),
        ItemStrategy::ActivationInfo => backup_activation(dest, lang, ctx.cancel),
    }
}

#[cfg(test)]
pub fn execute_restore(
    item: &BackupItem,
    src: &Path,
    selected_winget_ids: &[String],
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    let pkgs: Vec<AppPackage> = selected_winget_ids
        .iter()
        .map(|id| AppPackage {
            source: PackageSource::Winget,
            id: id.clone(),
            version: None,
            extra: None,
        })
        .collect();
    execute_restore_with_options(item, src, &pkgs, None, log)
}

#[cfg(test)]
pub fn execute_restore_with_options(
    item: &BackupItem,
    src: &Path,
    selected_packages: &[AppPackage],
    subkeys: Option<&HashSet<String>>,
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    execute_restore_with_options_lang(item, src, selected_packages, subkeys, Lang::En, log)
}

#[cfg(test)]
pub fn execute_restore_with_options_lang(
    item: &BackupItem,
    src: &Path,
    selected_packages: &[AppPackage],
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    execute_restore_with_ctx(item, src, selected_packages, subkeys, lang, None, log)
}

pub fn execute_restore_with_ctx(
    item: &BackupItem,
    src: &Path,
    selected_packages: &[AppPackage],
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }
    if !src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBackupSrcMissing));
    }

    match &item.strategy {
        ItemStrategy::FolderPairs { pairs, .. } => {
            if item.id == "ssh" {
                pre_backup_dir_if_small("ssh", &pairs[0].1, 25 * 1024 * 1024);
            } else if item.id == "opera" {
                if is_process_running("opera.exe") {
                    return ItemOutcome::warn(fmt_process_running(lang, "opera.exe"));
                }
                for (sub, dst) in pairs {
                    pre_backup_file_if_exists(
                        &format!("opera_{sub}_bookmarks"),
                        &dst.join("Bookmarks"),
                    );
                    pre_backup_file_if_exists(
                        &format!("opera_{sub}_prefs"),
                        &dst.join("Preferences"),
                    );
                }
            }
            restore_folder_pairs_opts(pairs, src, subkeys, lang, cancel)
        }

        ItemStrategy::ChromiumBrowser {
            user_data_dir,
            process_exe,
        } => restore_chromium_opts(user_data_dir, process_exe, src, subkeys, lang, cancel),

        ItemStrategy::GeckoBrowser {
            root_dir,
            process_exe,
        } => {
            if is_process_running(process_exe) {
                let msg = if *process_exe == "firefox.exe" {
                    tr(lang, K::OutFirefoxRunning).to_string()
                } else {
                    fmt_process_running(lang, process_exe)
                };
                return ItemOutcome::warn(msg);
            }
            let excl_rels = exclude_rel_set(subkeys);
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
                Some(names) => copy_selected_entries_with_options(
                    src,
                    root_dir,
                    &names,
                    &copy_opts,
                    &mut |_| {},
                ),
                None => copy_path_with_options(src, root_dir, &copy_opts, &mut |_| {}),
            };
            summarize_copy_stats_lang(tr(lang, K::OutFirefoxRestored), stats, lang)
        }

        ItemStrategy::SteamConfig => restore_steam_opts(src, subkeys, lang, cancel),
        ItemStrategy::AppsList => restore_packages(selected_packages, lang, cancel, log),
        ItemStrategy::EnvVars => restore_env_vars(src, lang),
        ItemStrategy::HostsFile => restore_hosts(src, lang),
        ItemStrategy::RegistrySetup => restore_registry_opts(src, subkeys, lang, cancel),
        ItemStrategy::UserFonts => restore_fonts_opts(src, subkeys, lang, cancel),
        ItemStrategy::WiFiProfiles => restore_wifi_opts(src, subkeys, lang, cancel),
        ItemStrategy::CodeEditor {
            name,
            user_dir,
            cli_cmd,
        } => restore_code_editor_opts(name, user_dir, cli_cmd, src, subkeys, lang, cancel),
        ItemStrategy::TerminalAndPs => restore_terminal_ps_opts(src, subkeys, lang, cancel),
        ItemStrategy::StoreApps
        | ItemStrategy::ScheduledTasks
        | ItemStrategy::SystemRef
        | ItemStrategy::NetworkRef
        | ItemStrategy::ActivationInfo => {
            ItemOutcome::skipped(fmt_ref_only_path(lang, &src.display().to_string()))
        }
    }
}

/// Restore a dynamic AppData or CustomPath manifest entry.
#[cfg(test)]
pub fn execute_dynamic_restore(
    entry: &ManifestEntry,
    src: &Path,
    old_username: &str,
) -> ItemOutcome {
    execute_dynamic_restore_with_subkeys(entry, src, old_username, None)
}

/// Restore a dynamic AppData or CustomPath manifest entry with optional nested sub-entry filtering.
#[cfg(test)]
pub fn execute_dynamic_restore_with_subkeys(
    entry: &ManifestEntry,
    src: &Path,
    old_username: &str,
    subkeys: Option<&HashSet<String>>,
) -> ItemOutcome {
    execute_dynamic_restore_with_subkeys_lang(entry, src, old_username, subkeys, Lang::En)
}

#[cfg(test)]
pub fn execute_dynamic_restore_with_subkeys_lang(
    entry: &ManifestEntry,
    src: &Path,
    old_username: &str,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    execute_dynamic_restore_with_ctx(entry, src, old_username, subkeys, lang, None)
}

pub fn execute_dynamic_restore_with_ctx(
    entry: &ManifestEntry,
    src: &Path,
    old_username: &str,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }
    if !src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBackupFolderMissing));
    }
    let dst = match entry.kind {
        EntryKind::AppDataRoaming => {
            let Some(name) = &entry.target_name else {
                return ItemOutcome::err(tr(lang, K::OutMissingTargetName));
            };
            if let Err(e) = validate_single_segment_name(name) {
                return ItemOutcome::err(format!("Unsafe target name {name:?}: {e}"));
            }
            appdata_roaming().join(name)
        }
        EntryKind::AppDataLocal => {
            let Some(name) = &entry.target_name else {
                return ItemOutcome::err(tr(lang, K::OutMissingTargetName));
            };
            if let Err(e) = validate_single_segment_name(name) {
                return ItemOutcome::err(format!("Unsafe target name {name:?}: {e}"));
            }
            appdata_local().join(name)
        }
        EntryKind::CustomPath => {
            let Some(orig) = &entry.original_path else {
                return ItemOutcome::err(tr(lang, K::OutMissingOrigPath));
            };
            if let Err(e) = validate_custom_restore_path(Path::new(orig)) {
                return ItemOutcome::err(format!("Unsafe restore path {orig:?}: {e}"));
            }
            let remapped = remap_user_path(Path::new(orig), old_username);
            if let Err(e) = validate_custom_restore_path(&remapped) {
                return ItemOutcome::err(format!(
                    "Unsafe remapped restore path {:?}: {e}",
                    remapped.display()
                ));
            }
            remapped
        }
        EntryKind::BuiltIn => return ItemOutcome::err(tr(lang, K::OutUnexpectedBuiltin)),
    };

    let excl_rels = exclude_rel_set(subkeys);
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
            copy_selected_entries_with_options(src, &dst, &names, &copy_opts, &mut |_| {})
        }
        None => copy_path_with_options(src, &dst, &copy_opts, &mut |_| {}),
    };
    summarize_copy_stats_lang(
        &fmt_restored_to(lang, &dst.display().to_string()),
        stats,
        lang,
    )
}
