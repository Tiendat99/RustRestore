use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fs_ops::{
    copy_path_with_exclusions, copy_path_with_mode, copy_selected_entries_with_exclusions,
    format_bytes, inspect_dir_trace_lang, is_reparse_point, normalize_rel_key, probe_path,
    CopyMode, CopyStats, TraceDecision, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    fmt_apps_exported, fmt_apps_partial_export, fmt_apps_reg_count, fmt_backed_up_profiles,
    fmt_cannot_create_dir, fmt_copy_rw_summary, fmt_custom_entries, fmt_editor_backed_up,
    fmt_editor_not_found, fmt_editor_restored, fmt_editor_restored_ext, fmt_env_applied,
    fmt_env_exported, fmt_env_json_err, fmt_env_read_err, fmt_ext_label, fmt_folder_label,
    fmt_hosts_admin_fail, fmt_partial_export, fmt_pkg_failed, fmt_pkg_install_log,
    fmt_pkg_installed, fmt_process_running, fmt_profile_label, fmt_ref_only_path, fmt_reg_exported,
    fmt_reg_imported, fmt_reg_partial, fmt_restored_to, fmt_store_exported, fmt_tasks_exported,
    fmt_wifi_exported, fmt_wifi_imported, fmt_wifi_partial, tr, Lang, K,
};
use crate::theme::CellTone;
use crate::win::{
    appdata_local, appdata_roaming, has_choco, has_scoop, has_winget, hidden_cmd,
    is_process_running, parse_winget_packages, program_data, ps_quote, remap_user_path, run_ps,
    shell_folder, user_profile, AppPackage, PackageSource,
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

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    #[serde(default)]
    pub schema_version: u32,
    pub created_at: String,
    pub hostname: String,
    pub username: String,
    #[serde(default)]
    pub encrypted: bool,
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
    /// Firefox profile directory.
    FirefoxBrowser,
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

const CHROMIUM_FILES: &[&str] = &[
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

pub fn build_builtin_items() -> Vec<BackupItem> {
    let profile = user_profile();
    let roaming = appdata_roaming();
    let local = appdata_local();
    let progdata = program_data();

    let desktop = shell_folder("Desktop", "Desktop");
    let documents = shell_folder("Personal", "Documents");
    let downloads = shell_folder("{374DE290-123F-4565-9164-39C4925E467B}", "Downloads");
    let pictures = shell_folder("My Pictures", "Pictures");
    let saved_games = shell_folder("{4C5C32FF-BB9D-43b0-B5B4-2D72E54EAAA4}", "Saved Games");

    vec![
        // ── Apps ──────────────────────────────────────────────────────────
        BackupItem {
            id: "apps_list".into(),
            display: "Apps   | Installed Apps List (CSV + TXT + Winget)".into(),
            category: "Apps".into(),
            subdir: "Apps".into(),
            default_on: true,
            restorable: true,
            restore_note: "winget reinstall picker".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::AppsList,
        },
        BackupItem {
            id: "store_apps".into(),
            display: "Apps   | Microsoft Store Apps List".into(),
            category: "Apps".into(),
            subdir: "Apps".into(),
            default_on: false,
            restorable: false,
            restore_note: "reference only".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::StoreApps,
        },
        // ── User Folders ──────────────────────────────────────────────────
        BackupItem {
            id: "desktop".into(),
            display: "User   | Desktop".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Desktop".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), desktop)],
                exclude_caches: false,
            },
        },
        BackupItem {
            id: "documents".into(),
            display: "User   | Documents".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Documents".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), documents.clone())],
                exclude_caches: false,
            },
        },
        BackupItem {
            id: "downloads".into(),
            display: "User   | Downloads".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Downloads".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), downloads)],
                exclude_caches: false,
            },
        },
        BackupItem {
            id: "pictures".into(),
            display: "User   | Pictures".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Pictures".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), pictures)],
                exclude_caches: false,
            },
        },
        // ── Browsers ──────────────────────────────────────────────────────
        BackupItem {
            id: "brave".into(),
            display: "Web    | Brave Browser (Bookmarks, Extensions, Settings)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Brave".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: local
                    .join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data"),
                process_exe: "brave.exe",
            },
        },
        BackupItem {
            id: "chrome".into(),
            display: "Web    | Google Chrome (Bookmarks, Extensions, Settings)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Chrome".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: local.join("Google").join("Chrome").join("User Data"),
                process_exe: "chrome.exe",
            },
        },
        BackupItem {
            id: "edge".into(),
            display: "Web    | Microsoft Edge (Bookmarks, Extensions, Settings)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Edge".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: local.join("Microsoft").join("Edge").join("User Data"),
                process_exe: "msedge.exe",
            },
        },
        BackupItem {
            id: "coccoc".into(),
            display: "Web    | Coc Coc Browser (Bookmarks, Extensions, Settings)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\CocCoc".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: local.join("CocCoc").join("Browser").join("User Data"),
                process_exe: "browser.exe",
            },
        },
        BackupItem {
            id: "firefox".into(),
            display: "Web    | Firefox Profile".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Firefox".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FirefoxBrowser,
        },
        // ── Gaming ────────────────────────────────────────────────────────
        BackupItem {
            id: "steam".into(),
            display: "Game   | Steam Config, Userdata & Library List".into(),
            category: "Gaming".into(),
            subdir: r"Gaming\Steam".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::SteamConfig,
        },
        BackupItem {
            id: "game_saves".into(),
            display: "Game   | Game Saves (Saved Games, My Games, Wukong)".into(),
            category: "Gaming".into(),
            subdir: r"Gaming\Saves".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![
                    ("SavedGames".into(), saved_games),
                    ("MyGames".into(), documents.join("My Games")),
                    (
                        "BlackMythWukong_Roaming".into(),
                        roaming.join("BlackMythWukong"),
                    ),
                    ("BlackMythWukong_b1".into(), local.join("b1").join("Saved")),
                ],
                exclude_caches: true,
            },
        },
        // ── System Setup ──────────────────────────────────────────────────
        BackupItem {
            id: "env_vars".into(),
            display: "Sys    | Environment Variables & PATH".into(),
            category: "System".into(),
            subdir: r"System\EnvVars".into(),
            default_on: true,
            restorable: true,
            restore_note: "apply user vars + merge PATH".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::EnvVars,
        },
        BackupItem {
            id: "hosts".into(),
            display: "Sys    | Hosts File".into(),
            category: "System".into(),
            subdir: r"System\Hosts".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (needs Admin)".into(),
            needs_admin_restore: true,
            strategy: ItemStrategy::HostsFile,
        },
        BackupItem {
            id: "registry".into(),
            display: "Sys    | Windows Setup Registry (Explorer, Theme, Startup)".into(),
            category: "System".into(),
            subdir: r"System\Registry".into(),
            default_on: true,
            restorable: true,
            restore_note: "reg import (HKLM needs Admin)".into(),
            needs_admin_restore: true,
            strategy: ItemStrategy::RegistrySetup,
        },
        BackupItem {
            id: "fonts".into(),
            display: "Sys    | Custom User Fonts".into(),
            category: "System".into(),
            subdir: r"System\Fonts".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy + register".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::UserFonts,
        },
        BackupItem {
            id: "scheduled_tasks".into(),
            display: "Sys    | Custom Scheduled Tasks (XML)".into(),
            category: "System".into(),
            subdir: r"System\ScheduledTasks".into(),
            default_on: false,
            restorable: false,
            restore_note: "reference / manual import".into(),
            needs_admin_restore: true,
            strategy: ItemStrategy::ScheduledTasks,
        },
        BackupItem {
            id: "sys_ref".into(),
            display: "Sys    | Drivers, Services & Power Plan Info".into(),
            category: "System".into(),
            subdir: r"System\Reference".into(),
            default_on: false,
            restorable: false,
            restore_note: "reference only".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::SystemRef,
        },
        // ── Network ───────────────────────────────────────────────────────
        BackupItem {
            id: "wifi".into(),
            display: "Net    | WiFi Profiles & Passwords".into(),
            category: "Network".into(),
            subdir: r"Network\WiFi".into(),
            default_on: true,
            restorable: true,
            restore_note: "netsh wlan import (needs Admin)".into(),
            needs_admin_restore: true,
            strategy: ItemStrategy::WiFiProfiles,
        },
        BackupItem {
            id: "network_ref".into(),
            display: "Net    | Network Adapter, IP & DNS Config".into(),
            category: "Network".into(),
            subdir: r"Network\Config".into(),
            default_on: true,
            restorable: false,
            restore_note: "reference only".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::NetworkRef,
        },
        // ── Dev Tools ─────────────────────────────────────────────────────
        BackupItem {
            id: "ssh".into(),
            display: "Dev    | SSH Keys (.ssh)".into(),
            category: "Dev".into(),
            subdir: r"Dev\SSH".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), profile.join(".ssh"))],
                exclude_caches: false,
            },
        },
        BackupItem {
            id: "git".into(),
            display: "Dev    | Git Config (.gitconfig, .gitignore_global)".into(),
            category: "Dev".into(),
            subdir: r"Dev\Git".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![
                    (".gitconfig".into(), profile.join(".gitconfig")),
                    (
                        ".gitignore_global".into(),
                        profile.join(".gitignore_global"),
                    ),
                ],
                exclude_caches: false,
            },
        },
        BackupItem {
            id: "vscode".into(),
            display: "Dev    | VS Code Settings & Extensions List".into(),
            category: "Dev".into(),
            subdir: r"Dev\VSCode".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy + install extensions".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::CodeEditor {
                name: "VS Code",
                user_dir: roaming.join("Code").join("User"),
                cli_cmd: "code",
            },
        },
        BackupItem {
            id: "cursor".into(),
            display: "Dev    | Cursor Settings & Extensions List".into(),
            category: "Dev".into(),
            subdir: r"Dev\Cursor".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy + install extensions".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::CodeEditor {
                name: "Cursor",
                user_dir: roaming.join("Cursor").join("User"),
                cli_cmd: "cursor",
            },
        },
        BackupItem {
            id: "gemini".into(),
            display: "Dev    | Gemini / Antigravity Config (.gemini)".into(),
            category: "Dev".into(),
            subdir: r"Dev\Gemini".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), profile.join(".gemini"))],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "terminal_ps".into(),
            display: "Dev    | Windows Terminal & PowerShell Profiles".into(),
            category: "Dev".into(),
            subdir: r"Dev\TerminalAndPS".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::TerminalAndPs,
        },
        // ── Key AppData ───────────────────────────────────────────────────
        BackupItem {
            id: "windhawk".into(),
            display: "App    | Windhawk Mods & Config".into(),
            category: "AppData".into(),
            subdir: r"AppData\Windhawk".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (needs Admin for ProgramData)".into(),
            needs_admin_restore: true,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), progdata.join("Windhawk"))],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "uniget".into(),
            display: "App    | UniGetUI Config".into(),
            category: "AppData".into(),
            subdir: r"AppData\UniGetUI".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), local.join("UniGetUI"))],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "localsend".into(),
            display: "App    | LocalSend Config".into(),
            category: "AppData".into(),
            subdir: r"AppData\LocalSend".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![
                    (
                        "Roaming".into(),
                        roaming.join("org.localsend.localsend_app"),
                    ),
                    ("RoamingLegacy".into(), roaming.join("LocalSend")),
                    ("Local".into(), local.join("LocalSend")),
                ],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "sticky_notes".into(),
            display: "App    | Windows Sticky Notes".into(),
            category: "AppData".into(),
            subdir: r"AppData\StickyNotes".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![(
                    "".into(),
                    local
                        .join("Packages")
                        .join("Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe")
                        .join("LocalState"),
                )],
                exclude_caches: false,
            },
        },
        // ── Licenses ──────────────────────────────────────────────────────
        BackupItem {
            id: "licenses".into(),
            display: "Key    | Windows & Office Activation Info".into(),
            category: "Licenses".into(),
            subdir: "Licenses".into(),
            default_on: true,
            restorable: false,
            restore_note: "reference only".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ActivationInfo,
        },
    ]
}

/// Probe items quickly so the UI shows live existence/sizes and disables missing ones by default.
pub fn probe_all(items: Vec<BackupItem>) -> Vec<ProbedItem> {
    probe_all_lang(items, Lang::En)
}

pub fn probe_all_lang(items: Vec<BackupItem>, lang: Lang) -> Vec<ProbedItem> {
    items
        .into_iter()
        .map(|item| {
            let (badge, found, badge_tone) = probe_item_lang(&item.strategy, lang);
            let suggested_on = item.default_on && found;
            ProbedItem {
                item,
                status_badge: badge,
                suggested_on,
                found,
                badge_tone,
            }
        })
        .collect()
}

fn probe_item_lang(strategy: &ItemStrategy, lang: Lang) -> (String, bool, CellTone) {
    match strategy {
        ItemStrategy::FolderPairs {
            pairs,
            exclude_caches,
        } => {
            let excl = if *exclude_caches {
                CACHE_DIR_EXCLUDES
            } else {
                &[]
            };
            let mut any_exists = false;
            let mut total_files = 0usize;
            let mut total_bytes = 0u64;
            let mut trunc = false;
            for (_, p) in pairs {
                let res = probe_path(p, excl, 800);
                if res.exists {
                    any_exists = true;
                    total_files += res.files;
                    total_bytes += res.bytes;
                    trunc |= res.truncated;
                }
            }
            if !any_exists {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            } else if total_files == 0 && !trunc {
                (tr(lang, K::BadgeEmpty).into(), false, CellTone::Muted)
            } else {
                let probe = crate::fs_ops::QuickProbe {
                    exists: true,
                    files: total_files,
                    bytes: total_bytes,
                    truncated: trunc,
                };
                (probe.format_badge_lang(lang), true, CellTone::Green)
            }
        }
        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            if user_data_dir.join("Default").exists() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::FirefoxBrowser => {
            let dir = appdata_roaming().join("Mozilla").join("Firefox");
            if dir.exists() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::SteamConfig => {
            if find_steam_dir().is_some() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::AppsList | ItemStrategy::StoreApps => {
            (tr(lang, K::BadgeReady).into(), true, CellTone::Green)
        }
        ItemStrategy::EnvVars => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
        ItemStrategy::HostsFile => {
            let p = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
            if let Ok(text) = fs::read_to_string(p) {
                let custom = text
                    .lines()
                    .filter(|l| {
                        let t = l.trim();
                        !t.is_empty() && !t.starts_with('#')
                    })
                    .count();
                (fmt_custom_entries(lang, custom), true, CellTone::Text)
            } else {
                (tr(lang, K::BadgeReady).into(), true, CellTone::Green)
            }
        }
        ItemStrategy::RegistrySetup => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
        ItemStrategy::UserFonts => {
            let dir = appdata_local()
                .join("Microsoft")
                .join("Windows")
                .join("Fonts");
            let p = probe_path(&dir, &[], 500);
            if p.exists && p.files > 0 {
                (p.format_badge_lang(lang), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNone).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::ScheduledTasks => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
        ItemStrategy::SystemRef => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
        ItemStrategy::WiFiProfiles => {
            let has = hidden_cmd("netsh")
                .args(["wlan", "show", "profiles"])
                .output()
                .map(|o| {
                    o.status.success()
                        && String::from_utf8_lossy(&o.stdout).contains("All User Profile")
                })
                .unwrap_or(false);
            if has {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNoneWifi).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::NetworkRef => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
        ItemStrategy::CodeEditor { user_dir, .. } => {
            if user_dir.exists() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::TerminalAndPs => {
            let wt = appdata_local()
                .join("Packages")
                .join("Microsoft.WindowsTerminal_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json");
            let docs = shell_folder("Personal", "Documents");
            let ps7 = docs
                .join("PowerShell")
                .join("Microsoft.PowerShell_profile.ps1");
            let ps5 = docs
                .join("WindowsPowerShell")
                .join("Microsoft.PowerShell_profile.ps1");
            if wt.exists() || ps7.exists() || ps5.exists() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted)
            }
        }
        ItemStrategy::ActivationInfo => (tr(lang, K::BadgeReady).into(), true, CellTone::Green),
    }
}

fn subkey_allowed(subkeys: Option<&HashSet<String>>, key: &str) -> bool {
    subkeys.is_none_or(|set| set.contains(key))
}

fn entry_name_set(subkeys: Option<&HashSet<String>>) -> Option<HashSet<String>> {
    let set = subkeys?;
    let names: HashSet<String> = set
        .iter()
        .filter_map(|k| k.strip_prefix("entry::"))
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        None
    } else {
        Some(names)
    }
}

pub fn exclude_rel_set(subkeys: Option<&HashSet<String>>) -> HashSet<String> {
    let Some(set) = subkeys else {
        return HashSet::new();
    };
    set.iter()
        .filter_map(|k| k.strip_prefix("exclude::"))
        .map(normalize_rel_key)
        .collect()
}

fn friendly_dir_label_lang(name: &str, path: &Path, lang: Lang) -> String {
    if name.len() == 32 && name.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
        if let Ok(entries) = fs::read_dir(path) {
            for ent in entries.flatten() {
                let mp = ent.path().join("manifest.json");
                if mp.is_file() {
                    if let Ok(raw) = fs::read_to_string(&mp) {
                        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                            if let Some(ext_name) = v.get("name").and_then(|n| n.as_str()) {
                                if !ext_name.is_empty() && !ext_name.starts_with("__MSG_") {
                                    return fmt_ext_label(lang, ext_name, &name[..8]);
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    fmt_folder_label(lang, name)
}

fn format_dir_node_detail_lang(
    path: &Path,
    exclude_dirs: &[&str],
    depth: u8,
    lang: Lang,
) -> (String, bool, CellTone) {
    let probe = probe_path(path, exclude_dirs, 250);
    let badge = probe.format_badge_lang(lang);
    match inspect_dir_trace_lang(path, exclude_dirs, depth, lang) {
        TraceDecision::Expandable => (badge, true, probe.badge_tone()),
        TraceDecision::StopLeaf(Some(reason)) => {
            (format!("{badge} · {reason}"), false, CellTone::Amber)
        }
        TraceDecision::StopLeaf(None) => (badge, false, probe.badge_tone()),
    }
}

/// Probe directory entries as multi-level `TreeNode`s up to 5 total tree levels (depths 0..=4).
pub fn probe_dir_tree_nodes_lang(
    dir: &Path,
    exclude_dirs: &[&str],
    exclude_caches: bool,
    rel_prefix: &str,
    depth: u8,
    lang: Lang,
) -> Vec<TreeNode> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let norm_prefix = normalize_rel_key(rel_prefix);

    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if meta.is_dir() && exclude_dirs.iter().any(|ex| name.eq_ignore_ascii_case(ex)) {
            continue;
        }
        let child_rel = if norm_prefix.is_empty() {
            name.to_ascii_lowercase()
        } else {
            format!("{norm_prefix}/{}", name.to_ascii_lowercase())
        };
        let key = if depth == 1 {
            format!("entry::{name}")
        } else {
            format!("rel::{child_rel}")
        };
        if meta.is_dir() {
            let (detail, expandable, detail_tone) =
                format_dir_node_detail_lang(&p, exclude_dirs, depth, lang);
            let label = friendly_dir_label_lang(&name, &p, lang);
            dirs.push(TreeNode {
                key,
                rel_path: Some(child_rel),
                fs_path: Some(p),
                exclude_caches,
                is_chromium_profile: false,
                label,
                detail,
                detail_tone,
                depth,
                expandable,
                expanded: false,
                checked: true,
                children_loaded: false,
                children: Vec::new(),
            });
        } else if meta.is_file() {
            files.push(TreeNode {
                key,
                rel_path: Some(child_rel),
                fs_path: None,
                exclude_caches,
                is_chromium_profile: false,
                label: name,
                detail: format_bytes(meta.len()),
                detail_tone: CellTone::Text,
                depth,
                expandable: false,
                expanded: false,
                checked: true,
                children_loaded: false,
                children: Vec::new(),
            });
        }
    }
    dirs.sort_by_key(|c| c.label.to_ascii_lowercase());
    files.sort_by_key(|c| c.label.to_ascii_lowercase());
    dirs.truncate(80);
    files.truncate(80);
    dirs.extend(files);
    dirs
}

/// Probe direct children (level 2, `depth = 1`) for a built-in BackupItem.
#[cfg(test)]
pub fn probe_item_children(item: &BackupItem) -> Vec<TreeNode> {
    probe_item_children_lang(item, Lang::En)
}

pub fn probe_item_children_lang(item: &BackupItem, lang: Lang) -> Vec<TreeNode> {
    match &item.strategy {
        ItemStrategy::FolderPairs {
            pairs,
            exclude_caches,
        } => {
            let excl = if *exclude_caches {
                CACHE_DIR_EXCLUDES
            } else {
                &[]
            };
            if pairs.len() == 1 && pairs[0].0.is_empty() {
                let target = &pairs[0].1;
                if target.is_dir() {
                    return probe_dir_tree_nodes_lang(target, excl, *exclude_caches, "", 1, lang);
                }
                return Vec::new();
            }
            pairs
                .iter()
                .filter(|(_, p)| p.exists())
                .map(|(name, p)| {
                    let is_dir = p.is_dir();
                    let (detail, expandable, detail_tone) = if is_dir {
                        format_dir_node_detail_lang(p, excl, 1, lang)
                    } else {
                        let pr = probe_path(p, excl, 400);
                        (pr.format_badge_lang(lang), false, pr.badge_tone())
                    };
                    TreeNode {
                        key: format!("pair::{name}"),
                        rel_path: Some(normalize_rel_key(name)),
                        fs_path: if is_dir { Some(p.clone()) } else { None },
                        exclude_caches: *exclude_caches,
                        is_chromium_profile: false,
                        label: name.clone(),
                        detail,
                        detail_tone,
                        depth: 1,
                        expandable,
                        expanded: false,
                        checked: true,
                        children_loaded: false,
                        children: Vec::new(),
                    }
                })
                .collect()
        }
        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            let mut out = Vec::new();
            for prof in detect_chromium_profiles(user_data_dir) {
                let pdir = user_data_dir.join(&prof);
                let has_inner = CHROMIUM_FILES.iter().any(|f| pdir.join(f).exists());
                let pr = probe_path(&pdir, CACHE_DIR_EXCLUDES, 250);
                out.push(TreeNode {
                    key: format!("profile::{prof}"),
                    rel_path: Some(normalize_rel_key(&prof)),
                    fs_path: Some(pdir.clone()),
                    exclude_caches: true,
                    is_chromium_profile: true,
                    label: fmt_profile_label(lang, &prof),
                    detail: pr.format_badge_lang(lang),
                    detail_tone: pr.badge_tone(),
                    depth: 1,
                    expandable: has_inner,
                    expanded: false,
                    checked: true,
                    children_loaded: false,
                    children: Vec::new(),
                });
            }
            for (k, lbl_k, desc_k) in [
                ("part::bookmarks", K::SubBookmarksLabel, K::SubBookmarksDesc),
                ("part::prefs", K::SubPrefsLabel, K::SubPrefsDesc),
                ("part::exts", K::SubExtsLabel, K::SubExtsDesc),
                ("part::misc", K::SubMiscLabel, K::SubMiscDesc),
            ] {
                out.push(TreeNode::leaf(k, tr(lang, lbl_k), tr(lang, desc_k), 1));
            }
            out
        }
        ItemStrategy::FirefoxBrowser => {
            let dir = appdata_roaming().join("Mozilla").join("Firefox");
            probe_dir_tree_nodes_lang(&dir, CACHE_DIR_EXCLUDES, true, "", 1, lang)
        }
        ItemStrategy::SteamConfig => {
            let Some(steam) = find_steam_dir() else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for (sub, lbl, p) in [
                (
                    "config",
                    tr(lang, K::SteamConfigLabel),
                    steam.join("config"),
                ),
                (
                    "userdata",
                    tr(lang, K::SteamUserdataLabel),
                    steam.join("userdata"),
                ),
                (
                    "libraryfolders.vdf",
                    "libraryfolders.vdf",
                    steam.join("steamapps").join("libraryfolders.vdf"),
                ),
            ] {
                if p.exists() {
                    let is_dir = p.is_dir();
                    let (detail, expandable, detail_tone) = if is_dir {
                        format_dir_node_detail_lang(&p, CACHE_DIR_EXCLUDES, 1, lang)
                    } else {
                        let pr = probe_path(&p, CACHE_DIR_EXCLUDES, 300);
                        (pr.format_badge_lang(lang), false, pr.badge_tone())
                    };
                    out.push(TreeNode {
                        key: format!("sub::{sub}"),
                        rel_path: Some(normalize_rel_key(sub)),
                        fs_path: if is_dir { Some(p) } else { None },
                        exclude_caches: true,
                        is_chromium_profile: false,
                        label: lbl.to_string(),
                        detail,
                        detail_tone,
                        depth: 1,
                        expandable,
                        expanded: false,
                        checked: true,
                        children_loaded: false,
                        children: Vec::new(),
                    });
                }
            }
            if steam.join("steamapps").is_dir() {
                out.push(TreeNode::leaf(
                    "sub::games_list",
                    tr(lang, K::SteamGamesListLabel),
                    tr(lang, K::SteamGamesManifests),
                    1,
                ));
            }
            out
        }
        ItemStrategy::AppsList => vec![
            TreeNode::leaf(
                "apps::reg",
                tr(lang, K::AppsRegLabel),
                tr(lang, K::AppsRegDesc),
                1,
            ),
            TreeNode::leaf(
                "apps::winget",
                tr(lang, K::AppsWingetLabel),
                if has_winget() {
                    tr(lang, K::StatusAvailable)
                } else {
                    tr(lang, K::StatusNotInstalled)
                },
                1,
            ),
            TreeNode::leaf(
                "apps::scoop",
                tr(lang, K::AppsScoopLabel),
                if has_scoop() {
                    tr(lang, K::StatusAvailable)
                } else {
                    tr(lang, K::StatusNotInstalled)
                },
                1,
            ),
            TreeNode::leaf(
                "apps::choco",
                tr(lang, K::AppsChocoLabel),
                if has_choco() {
                    tr(lang, K::StatusAvailable)
                } else {
                    tr(lang, K::StatusNotInstalled)
                },
                1,
            ),
        ],
        ItemStrategy::RegistrySetup => vec![
            ("HKCU_Run.reg", K::RegHkcuRun),
            ("HKLM_Run.reg", K::RegHklmRun),
            ("Explorer_Advanced.reg", K::RegExplorer),
            ("Themes_Personalize.reg", K::RegThemes),
            ("Desktop.reg", K::RegDesktop),
        ]
        .into_iter()
        .map(|(f, lbl_k)| TreeNode::leaf(format!("reg::{f}"), tr(lang, lbl_k), f, 1))
        .collect(),
        ItemStrategy::UserFonts => {
            let dir = appdata_local()
                .join("Microsoft")
                .join("Windows")
                .join("Fonts");
            probe_dir_tree_nodes_lang(&dir, &[], false, "", 1, lang)
        }
        ItemStrategy::WiFiProfiles => list_wifi_ssids()
            .into_iter()
            .map(|ssid| {
                TreeNode::leaf(
                    format!("wifi::{ssid}"),
                    ssid,
                    tr(lang, K::WifiProfileKey),
                    1,
                )
            })
            .collect(),
        ItemStrategy::CodeEditor { user_dir, .. } => {
            let mut out = Vec::new();
            for name in ["settings.json", "keybindings.json", "snippets", "profiles"] {
                let p = user_dir.join(name);
                if p.exists() {
                    let is_dir = p.is_dir();
                    let (detail, expandable, detail_tone) = if is_dir {
                        format_dir_node_detail_lang(&p, &[], 1, lang)
                    } else {
                        let pr = probe_path(&p, &[], 200);
                        (pr.format_badge_lang(lang), false, pr.badge_tone())
                    };
                    out.push(TreeNode {
                        key: format!("code::{name}"),
                        rel_path: Some(normalize_rel_key(name)),
                        fs_path: if is_dir { Some(p) } else { None },
                        exclude_caches: false,
                        is_chromium_profile: false,
                        label: name.to_string(),
                        detail,
                        detail_tone,
                        depth: 1,
                        expandable,
                        expanded: false,
                        checked: true,
                        children_loaded: false,
                        children: Vec::new(),
                    });
                }
            }
            if user_dir.exists() {
                out.push(TreeNode::leaf(
                    "code::extensions",
                    tr(lang, K::CodeExtsLabel),
                    tr(lang, K::CodeExtsDesc),
                    1,
                ));
            }
            out
        }
        ItemStrategy::TerminalAndPs => terminal_ps_pairs()
            .into_iter()
            .filter(|(_, p)| p.exists())
            .map(|(name, p)| {
                let pr = probe_path(&p, &[], 50);
                TreeNode::leaf_toned(
                    format!("pair::{name}"),
                    name,
                    pr.format_badge_lang(lang),
                    pr.badge_tone(),
                    1,
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Probe granular nested sub-items inside a built-in BackupItem (level 2 helper).
#[cfg(test)]
pub fn probe_subitems(item: &BackupItem) -> Vec<SubItemChoice> {
    probe_item_children(item)
        .into_iter()
        .map(|n| SubItemChoice {
            key: n.key,
            label: n.label,
            detail: n.detail,
            checked: n.checked,
        })
        .collect()
}

/// Lazily populate nested children (`depth + 1`) for an expandable `TreeNode`, capping at 5 levels total.
#[cfg(test)]
pub fn expand_tree_node_children(node: &mut TreeNode) -> bool {
    expand_tree_node_children_lang(node, Lang::En)
}

pub fn expand_tree_node_children_lang(node: &mut TreeNode, lang: Lang) -> bool {
    if node.children_loaded {
        return !node.children.is_empty();
    }
    node.children_loaded = true;
    if !node.expandable || node.depth >= crate::fs_ops::MAX_SUBTREE_DEPTH {
        node.expandable = false;
        return false;
    }
    let Some(dir) = node.fs_path.clone() else {
        node.expandable = false;
        return false;
    };
    let excl = if node.exclude_caches {
        CACHE_DIR_EXCLUDES
    } else {
        &[]
    };
    let next_depth = node.depth + 1;
    let rel_prefix = node.rel_path.as_deref().unwrap_or("");

    let mut kids = if node.is_chromium_profile {
        let mut out = Vec::new();
        for item_name in CHROMIUM_FILES {
            let p = dir.join(item_name);
            if !p.exists() {
                continue;
            }
            let child_rel = if rel_prefix.is_empty() {
                item_name.to_ascii_lowercase()
            } else {
                format!("{rel_prefix}/{}", item_name.to_ascii_lowercase())
            };
            let is_dir = p.is_dir();
            let (detail, expandable, detail_tone) = if is_dir {
                format_dir_node_detail_lang(&p, excl, next_depth, lang)
            } else {
                let pr = probe_path(&p, excl, 100);
                (pr.format_badge_lang(lang), false, pr.badge_tone())
            };
            out.push(TreeNode {
                key: format!("rel::{child_rel}"),
                rel_path: Some(child_rel),
                fs_path: if is_dir { Some(p) } else { None },
                exclude_caches: true,
                is_chromium_profile: false,
                label: if is_dir {
                    fmt_folder_label(lang, item_name)
                } else {
                    (*item_name).to_string()
                },
                detail,
                detail_tone,
                depth: next_depth,
                expandable,
                expanded: false,
                checked: node.checked,
                children_loaded: false,
                children: Vec::new(),
            });
        }
        out
    } else {
        probe_dir_tree_nodes_lang(
            &dir,
            excl,
            node.exclude_caches,
            rel_prefix,
            next_depth,
            lang,
        )
    };

    for k in &mut kids {
        k.checked = node.checked;
    }
    if kids.is_empty() {
        node.expandable = false;
        return false;
    }
    node.children = kids;
    true
}

fn tree_all_checked(nodes: &[TreeNode]) -> bool {
    nodes
        .iter()
        .all(|n| n.checked && tree_all_checked(&n.children))
}

fn collect_unchecked_rel_exclusions(node: &TreeNode, out: &mut HashSet<String>) {
    if !node.children_loaded || node.children.is_empty() {
        return;
    }
    for ch in &node.children {
        if !ch.checked {
            if let Some(rp) = &ch.rel_path {
                out.insert(format!("exclude::{rp}"));
            }
        } else {
            collect_unchecked_rel_exclusions(ch, out);
        }
    }
}

/// Convert a multi-level `TreeNode` tree into a `subkeys` + `exclude::` filter set for Backup/Restore.
pub fn collect_tree_selection(nodes: &[TreeNode]) -> Option<HashSet<String>> {
    if nodes.is_empty() || tree_all_checked(nodes) {
        return None;
    }
    let mut out = HashSet::new();
    for node in nodes {
        if node.checked {
            out.insert(node.key.clone());
            collect_unchecked_rel_exclusions(node, &mut out);
        }
    }
    Some(out)
}

/// Fast O(1) check whether a probed built-in item has nested sub-items to expand in the tree.
pub fn has_expandable_subitems(probed: &ProbedItem) -> bool {
    match &probed.item.strategy {
        ItemStrategy::FolderPairs { pairs, .. } => {
            if pairs.len() > 1 {
                pairs.iter().any(|(_, p)| p.exists())
            } else if pairs.len() == 1 {
                let p = &pairs[0].1;
                p.is_dir() && fs::read_dir(p).ok().is_some_and(|mut d| d.next().is_some())
            } else {
                false
            }
        }
        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            user_data_dir.exists() && probed.found
        }
        ItemStrategy::FirefoxBrowser
        | ItemStrategy::SteamConfig
        | ItemStrategy::WiFiProfiles
        | ItemStrategy::TerminalAndPs
        | ItemStrategy::UserFonts => probed.found,
        ItemStrategy::AppsList | ItemStrategy::RegistrySetup => true,
        ItemStrategy::CodeEditor { user_dir, .. } => user_dir.exists(),
        _ => false,
    }
}

/// Fast check whether a restore manifest entry has nested sub-items inside the snapshot folder.
pub fn has_restore_subitems(entry: &ManifestEntry, snap_item_dir: &Path, encrypted: bool) -> bool {
    if encrypted || !entry.restorable || !snap_item_dir.is_dir() {
        return false;
    }
    let target = if entry.id == "wifi" && snap_item_dir.join("profiles").is_dir() {
        snap_item_dir.join("profiles")
    } else if entry.id == "fonts" && snap_item_dir.join("Files").is_dir() {
        snap_item_dir.join("Files")
    } else {
        snap_item_dir.to_path_buf()
    };
    fs::read_dir(&target)
        .ok()
        .is_some_and(|mut d| d.next().is_some())
}

/// Probe granular nested children (`depth = 1`, expandable up to level 5) inside a snapshot folder for Restore.
#[cfg(test)]
pub fn probe_restore_children(entry: &ManifestEntry, snap_item_dir: &Path) -> Vec<TreeNode> {
    probe_restore_children_lang(entry, snap_item_dir, Lang::En)
}

pub fn probe_restore_children_lang(
    entry: &ManifestEntry,
    snap_item_dir: &Path,
    lang: Lang,
) -> Vec<TreeNode> {
    if !snap_item_dir.exists() {
        return Vec::new();
    }
    if entry.id == "wifi" {
        let pdir = snap_item_dir.join("profiles");
        if pdir.is_dir() {
            return probe_dir_tree_nodes_lang(&pdir, &[], false, "", 1, lang)
                .into_iter()
                .filter(|c| c.key.to_ascii_lowercase().ends_with(".xml"))
                .collect();
        }
    }
    if entry.id == "fonts" {
        let fdir = snap_item_dir.join("Files");
        if fdir.is_dir() {
            return probe_dir_tree_nodes_lang(&fdir, &[], false, "", 1, lang);
        }
    }
    probe_dir_tree_nodes_lang(snap_item_dir, &[], false, "", 1, lang)
}

#[cfg(test)]
pub fn probe_restore_subitems(entry: &ManifestEntry, snap_item_dir: &Path) -> Vec<SubItemChoice> {
    probe_restore_children(entry, snap_item_dir)
        .into_iter()
        .map(|n| SubItemChoice {
            key: n.key,
            label: n.label,
            detail: n.detail,
            checked: n.checked,
        })
        .collect()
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

pub fn execute_backup_with_options_lang(
    item: &BackupItem,
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    match &item.strategy {
        ItemStrategy::FolderPairs {
            pairs,
            exclude_caches,
        } => backup_folder_pairs_opts(pairs, dest, *exclude_caches, mode, subkeys, lang),

        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            backup_chromium_opts(user_data_dir, dest, mode, subkeys, lang)
        }

        ItemStrategy::FirefoxBrowser => {
            let dir = appdata_roaming().join("Mozilla").join("Firefox");
            if !dir.exists() {
                return ItemOutcome::skipped(tr(lang, K::OutFirefoxNotFound));
            }
            let excl_rels = exclude_rel_set(subkeys);
            let stats = match entry_name_set(subkeys) {
                Some(names) => copy_selected_entries_with_exclusions(
                    &dir,
                    dest,
                    &names,
                    CACHE_DIR_EXCLUDES,
                    &["tmp", "log"],
                    &excl_rels,
                    "",
                    mode,
                ),
                None => copy_path_with_exclusions(
                    &dir,
                    dest,
                    CACHE_DIR_EXCLUDES,
                    &["tmp", "log"],
                    &excl_rels,
                    "",
                    mode,
                ),
            };
            summarize_copy_stats_lang(tr(lang, K::OutFirefoxBackedUp), stats, lang)
        }

        ItemStrategy::SteamConfig => backup_steam_opts(dest, mode, subkeys, lang),
        ItemStrategy::AppsList => backup_apps_list_opts(dest, subkeys, lang),
        ItemStrategy::StoreApps => backup_store_apps(dest, lang),
        ItemStrategy::EnvVars => backup_env_vars(dest, lang),
        ItemStrategy::HostsFile => backup_hosts(dest, mode, lang),
        ItemStrategy::RegistrySetup => backup_registry_opts(dest, subkeys, lang),
        ItemStrategy::UserFonts => backup_fonts_opts(dest, mode, subkeys, lang),
        ItemStrategy::ScheduledTasks => backup_scheduled_tasks(dest, lang),
        ItemStrategy::SystemRef => backup_system_ref(dest, lang),
        ItemStrategy::WiFiProfiles => backup_wifi_opts(dest, subkeys, lang),
        ItemStrategy::NetworkRef => backup_network_ref(dest, lang),
        ItemStrategy::CodeEditor {
            name,
            user_dir,
            cli_cmd,
        } => backup_code_editor_opts(name, user_dir, cli_cmd, dest, mode, subkeys, lang),
        ItemStrategy::TerminalAndPs => backup_terminal_ps_opts(dest, mode, subkeys, lang),
        ItemStrategy::ActivationInfo => backup_activation(dest, lang),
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

pub fn execute_restore_with_options_lang(
    item: &BackupItem,
    src: &Path,
    selected_packages: &[AppPackage],
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    if !src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBackupSrcMissing));
    }

    match &item.strategy {
        ItemStrategy::FolderPairs { pairs, .. } => {
            restore_folder_pairs_opts(pairs, src, subkeys, lang)
        }

        ItemStrategy::ChromiumBrowser {
            user_data_dir,
            process_exe,
        } => restore_chromium_opts(user_data_dir, process_exe, src, subkeys, lang),

        ItemStrategy::FirefoxBrowser => {
            if is_process_running("firefox.exe") {
                return ItemOutcome::warn(tr(lang, K::OutFirefoxRunning));
            }
            let dir = appdata_roaming().join("Mozilla").join("Firefox");
            let excl_rels = exclude_rel_set(subkeys);
            let stats = match entry_name_set(subkeys) {
                Some(names) => copy_selected_entries_with_exclusions(
                    src,
                    &dir,
                    &names,
                    &[],
                    &[],
                    &excl_rels,
                    "",
                    CopyMode::Full,
                ),
                None => {
                    copy_path_with_exclusions(src, &dir, &[], &[], &excl_rels, "", CopyMode::Full)
                }
            };
            summarize_copy_stats_lang(tr(lang, K::OutFirefoxRestored), stats, lang)
        }

        ItemStrategy::SteamConfig => restore_steam_opts(src, subkeys, lang),
        ItemStrategy::AppsList => restore_packages(selected_packages, lang, log),
        ItemStrategy::EnvVars => restore_env_vars(src, lang),
        ItemStrategy::HostsFile => restore_hosts(src, lang),
        ItemStrategy::RegistrySetup => restore_registry_opts(src, subkeys, lang),
        ItemStrategy::UserFonts => restore_fonts_opts(src, subkeys, lang),
        ItemStrategy::WiFiProfiles => restore_wifi_opts(src, subkeys, lang),
        ItemStrategy::CodeEditor {
            name,
            user_dir,
            cli_cmd,
        } => restore_code_editor_opts(name, user_dir, cli_cmd, src, subkeys, lang),
        ItemStrategy::TerminalAndPs => restore_terminal_ps_opts(src, subkeys, lang),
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

pub fn execute_dynamic_restore_with_subkeys_lang(
    entry: &ManifestEntry,
    src: &Path,
    old_username: &str,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    if !src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBackupFolderMissing));
    }
    let dst = match entry.kind {
        EntryKind::AppDataRoaming => {
            let Some(name) = &entry.target_name else {
                return ItemOutcome::err(tr(lang, K::OutMissingTargetName));
            };
            appdata_roaming().join(name)
        }
        EntryKind::AppDataLocal => {
            let Some(name) = &entry.target_name else {
                return ItemOutcome::err(tr(lang, K::OutMissingTargetName));
            };
            appdata_local().join(name)
        }
        EntryKind::CustomPath => {
            let Some(orig) = &entry.original_path else {
                return ItemOutcome::err(tr(lang, K::OutMissingOrigPath));
            };
            remap_user_path(Path::new(orig), old_username)
        }
        EntryKind::BuiltIn => return ItemOutcome::err(tr(lang, K::OutUnexpectedBuiltin)),
    };

    let excl_rels = exclude_rel_set(subkeys);
    let stats = match entry_name_set(subkeys) {
        Some(names) => copy_selected_entries_with_exclusions(
            src,
            &dst,
            &names,
            &[],
            &[],
            &excl_rels,
            "",
            CopyMode::Full,
        ),
        None => copy_path_with_exclusions(src, &dst, &[], &[], &excl_rels, "", CopyMode::Full),
    };
    summarize_copy_stats_lang(
        &fmt_restored_to(lang, &dst.display().to_string()),
        stats,
        lang,
    )
}

// ═══════════════════════════════════════════════════════════════════════════
// Strategy Implementations
// ═══════════════════════════════════════════════════════════════════════════

fn summarize_copy_stats_lang(prefix: &str, stats: CopyStats, lang: Lang) -> ItemOutcome {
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

fn backup_folder_pairs_opts(
    pairs: &[(String, PathBuf)],
    dest: &Path,
    exclude_caches: bool,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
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
    let excl_rels = exclude_rel_set(subkeys);

    if pairs.len() == 1 && pairs[0].0.is_empty() {
        let src = &pairs[0].1;
        if !src.exists() {
            return ItemOutcome::skipped(tr(lang, K::OutSrcPathNotFound));
        }
        let stats = match entry_name_set(subkeys) {
            Some(names) if src.is_dir() => copy_selected_entries_with_exclusions(
                src, dest, &names, excl, exts, &excl_rels, "", mode,
            ),
            _ => copy_path_with_exclusions(src, dest, excl, exts, &excl_rels, "", mode),
        };
        return summarize_copy_stats_lang(tr(lang, K::VerbCopied), stats, lang);
    }

    let mut total = CopyStats::default();
    let mut found_any = false;
    for (sub, src) in pairs {
        if !src.exists() || !subkey_allowed(subkeys, &format!("pair::{sub}")) {
            continue;
        }
        found_any = true;
        let dst = if sub.is_empty() {
            dest.to_path_buf()
        } else {
            dest.join(sub)
        };
        total.merge(copy_path_with_exclusions(
            src, &dst, excl, exts, &excl_rels, sub, mode,
        ));
    }

    if !found_any {
        return ItemOutcome::skipped(tr(lang, K::OutSrcPathNotFound));
    }
    summarize_copy_stats_lang(tr(lang, K::VerbCopied), total, lang)
}

fn restore_folder_pairs_opts(
    pairs: &[(String, PathBuf)],
    src_root: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let excl_rels = exclude_rel_set(subkeys);
    if pairs.len() == 1 && pairs[0].0.is_empty() {
        if !src_root.exists() {
            return ItemOutcome::skipped(tr(lang, K::OutNothingInBackup));
        }
        let dst = &pairs[0].1;
        let stats = match entry_name_set(subkeys) {
            Some(names) if src_root.is_dir() => copy_selected_entries_with_exclusions(
                src_root,
                dst,
                &names,
                &[],
                &[],
                &excl_rels,
                "",
                CopyMode::Full,
            ),
            _ => copy_path_with_exclusions(src_root, dst, &[], &[], &excl_rels, "", CopyMode::Full),
        };
        return summarize_copy_stats_lang(tr(lang, K::VerbRestored), stats, lang);
    }

    let mut total = CopyStats::default();
    let mut found_any = false;
    let selected_names = entry_name_set(subkeys);
    for (sub, dst) in pairs {
        if let Some(names) = &selected_names {
            if !names.contains(sub) {
                continue;
            }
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
        total.merge(copy_path_with_exclusions(
            &src,
            dst,
            &[],
            &[],
            &excl_rels,
            sub,
            CopyMode::Full,
        ));
    }

    if !found_any {
        return ItemOutcome::skipped(tr(lang, K::OutNothingInBackup));
    }
    summarize_copy_stats_lang(tr(lang, K::VerbRestored), total, lang)
}

fn detect_chromium_profiles(user_data_dir: &Path) -> Vec<String> {
    let mut profiles: Vec<String> = Vec::new();
    if user_data_dir.join("Default").is_dir() {
        profiles.push("Default".into());
    }
    if let Ok(entries) = fs::read_dir(user_data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("Profile ") && entry.path().is_dir() {
                profiles.push(name);
            }
        }
    }
    profiles
}

fn chromium_item_allowed(subkeys: Option<&HashSet<String>>, item: &str) -> bool {
    let Some(set) = subkeys else {
        return true;
    };
    let has_any_part = set.iter().any(|k| k.starts_with("part::"));
    if !has_any_part {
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

fn backup_chromium_opts(
    user_data_dir: &Path,
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    if !user_data_dir.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutBrowserDataNotFound));
    }
    let all_profiles = detect_chromium_profiles(user_data_dir);
    let has_prof_filter = subkeys.is_some_and(|s| s.iter().any(|k| k.starts_with("profile::")));
    let profiles: Vec<String> = all_profiles
        .into_iter()
        .filter(|p| !has_prof_filter || subkey_allowed(subkeys, &format!("profile::{p}")))
        .collect();
    if profiles.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNoBrowserProfiles));
    }

    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for prof in &profiles {
        let p_src = user_data_dir.join(prof);
        let p_dst = dest.join(prof);
        for item in CHROMIUM_FILES {
            if !chromium_item_allowed(subkeys, item) {
                continue;
            }
            let sp = p_src.join(item);
            if sp.exists() {
                total.merge(copy_path_with_exclusions(
                    &sp,
                    &p_dst.join(item),
                    CACHE_DIR_EXCLUDES,
                    &[],
                    &excl_rels,
                    &format!("{prof}/{item}"),
                    mode,
                ));
            }
        }
    }
    summarize_copy_stats_lang(&fmt_backed_up_profiles(lang, profiles.len()), total, lang)
}

fn restore_chromium_opts(
    user_data_dir: &Path,
    process_exe: &str,
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    if is_process_running(process_exe) {
        return ItemOutcome::warn(fmt_process_running(lang, process_exe));
    }
    if !user_data_dir.exists() {
        if let Err(e) = fs::create_dir_all(user_data_dir) {
            return ItemOutcome::err(fmt_cannot_create_dir(lang, &e.to_string()));
        }
    }
    let excl_rels = exclude_rel_set(subkeys);
    let stats = match entry_name_set(subkeys) {
        Some(names) => copy_selected_entries_with_exclusions(
            src,
            user_data_dir,
            &names,
            &[],
            &[],
            &excl_rels,
            "",
            CopyMode::Full,
        ),
        None => {
            copy_path_with_exclusions(src, user_data_dir, &[], &[], &excl_rels, "", CopyMode::Full)
        }
    };
    summarize_copy_stats_lang(tr(lang, K::OutBrowserRestored), stats, lang)
}

fn query_reg_value(key: &str, value_name: &str) -> Option<String> {
    let out = hidden_cmd("reg")
        .args(["query", key, "/v", value_name])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(pos) = trimmed.find("REG_SZ") {
            let val = trimmed[pos + 6..].trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn find_steam_dir() -> Option<PathBuf> {
    let candidates = [
        query_reg_value(r"HKCU\Software\Valve\Steam", "SteamPath"),
        query_reg_value(r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        query_reg_value(r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ];
    for c in candidates.into_iter().flatten() {
        let p = PathBuf::from(c.replace('/', "\\"));
        if p.is_dir() {
            return Some(p);
        }
    }
    let default = PathBuf::from(r"C:\Program Files (x86)\Steam");
    if default.is_dir() {
        return Some(default);
    }
    None
}

fn backup_steam_opts(
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let Some(steam) = find_steam_dir() else {
        return ItemOutcome::skipped(tr(lang, K::OutSteamNotFound));
    };

    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for sub in ["config", "userdata"] {
        if !subkey_allowed(subkeys, &format!("sub::{sub}")) {
            continue;
        }
        let sp = steam.join(sub);
        if sp.exists() {
            total.merge(copy_path_with_exclusions(
                &sp,
                &dest.join(sub),
                CACHE_DIR_EXCLUDES,
                &["log"],
                &excl_rels,
                sub,
                mode,
            ));
        }
    }
    if subkey_allowed(subkeys, "sub::libraryfolders.vdf") {
        let vdf = steam.join("steamapps").join("libraryfolders.vdf");
        if vdf.exists() {
            total.merge(copy_path_with_mode(
                &vdf,
                &dest.join("libraryfolders.vdf"),
                &[],
                &[],
                mode,
            ));
        }
    }

    if subkey_allowed(subkeys, "sub::games_list") {
        let steamapps = steam.join("steamapps");
        if let Ok(entries) = fs::read_dir(&steamapps) {
            let mut games = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("appmanifest_") && name.ends_with(".acf") {
                    if let Ok(text) = fs::read_to_string(entry.path()) {
                        let game_name = text
                            .lines()
                            .find(|l| l.contains("\"name\""))
                            .and_then(|l| l.split('"').nth(3))
                            .unwrap_or(&name)
                            .to_string();
                        games.push(format!("{} ({})", game_name, name));
                    }
                }
            }
            games.sort();
            if !games.is_empty() {
                let _ = fs::write(dest.join("InstalledSteamGames.txt"), games.join("\r\n"));
            }
        }
    }

    summarize_copy_stats_lang(tr(lang, K::OutSteamBackedUp), total, lang)
}

fn restore_steam_opts(src: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    if is_process_running("steam.exe") {
        return ItemOutcome::warn(tr(lang, K::OutSteamRunning));
    }
    let Some(steam) = find_steam_dir() else {
        return ItemOutcome::warn(tr(lang, K::OutSteamNotInstalled));
    };
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for sub in ["config", "userdata"] {
        if let Some(names) = &selected_names {
            if !names.contains(sub) {
                continue;
            }
        }
        let sp = src.join(sub);
        if sp.exists() {
            total.merge(copy_path_with_exclusions(
                &sp,
                &steam.join(sub),
                &[],
                &[],
                &excl_rels,
                sub,
                CopyMode::Full,
            ));
        }
    }
    summarize_copy_stats_lang(tr(lang, K::OutSteamRestored), total, lang)
}

fn backup_apps_list_opts(
    dest: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let mut notes = Vec::new();
    let mut reg_err: Option<String> = None;

    if subkey_allowed(subkeys, "apps::reg") {
        let ps = format!(
            r#"
$paths = @(
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$apps = Get-ItemProperty $paths -ErrorAction SilentlyContinue |
    Where-Object {{ $_.DisplayName }} |
    Select-Object DisplayName, DisplayVersion, Publisher, InstallDate, InstallLocation |
    Sort-Object DisplayName -Unique
$dest = {dest}
$apps | Export-Csv (Join-Path $dest 'InstalledApps.csv') -NoTypeInformation -Encoding UTF8
$apps | Format-Table -AutoSize | Out-String -Width 240 | Out-File (Join-Path $dest 'InstalledApps.txt') -Encoding UTF8
Write-Output ("APPS=" + $apps.Count)
"#,
            dest = ps_quote(dest)
        );

        match run_ps(&ps) {
            Ok((true, out)) => {
                let count_str = out
                    .lines()
                    .find(|l| l.starts_with("APPS="))
                    .and_then(|l| l.strip_prefix("APPS="))
                    .unwrap_or("?");
                notes.push(fmt_apps_reg_count(lang, count_str));
            }
            Ok((false, out)) => reg_err = Some(out),
            Err(e) => reg_err = Some(e.to_string()),
        }
    }

    if subkey_allowed(subkeys, "apps::winget") && has_winget() {
        let wj = dest.join("WingetApps.json");
        if let Ok(o) = hidden_cmd("winget")
            .args([
                "export",
                "-o",
                &wj.to_string_lossy(),
                "--accept-source-agreements",
            ])
            .output()
        {
            if wj.exists() {
                let count = parse_winget_packages(&wj).len();
                let suffix = if o.status.success() {
                    ""
                } else {
                    tr(lang, K::SuffixPartial)
                };
                notes.push(format!("{count} winget{suffix}"));
            }
        }
    }

    if subkey_allowed(subkeys, "apps::scoop") && has_scoop() {
        let sj = dest.join("ScoopApps.json");
        if let Ok(o) = hidden_cmd("cmd").args(["/c", "scoop", "export"]).output() {
            if o.status.success() && !o.stdout.is_empty() {
                let _ = fs::write(&sj, &o.stdout);
                let count = crate::win::parse_scoop_packages(&sj).len();
                notes.push(format!("{count} scoop"));
            }
        }
    }

    if subkey_allowed(subkeys, "apps::choco") && has_choco() {
        let cj = dest.join("ChocoApps.json");
        if let Ok(o) = hidden_cmd("cmd")
            .args(["/c", "choco", "list", "--limit-output"])
            .output()
        {
            if o.status.success() {
                let text = String::from_utf8_lossy(&o.stdout);
                let pkgs: Vec<crate::win::WingetPackage> = text
                    .lines()
                    .filter_map(|line| {
                        let (id, ver) = line.trim().split_once('|')?;
                        if id.is_empty() || id.eq_ignore_ascii_case("chocolatey") {
                            return None;
                        }
                        Some(crate::win::WingetPackage {
                            id: id.trim().to_string(),
                            version: Some(ver.trim().to_string()),
                        })
                    })
                    .collect();
                if let Ok(json) = serde_json::to_string_pretty(&pkgs) {
                    let _ = fs::write(&cj, json);
                    notes.push(format!("{} choco", pkgs.len()));
                }
            }
        }
    }

    if let Some(err) = reg_err {
        ItemOutcome::warn(fmt_apps_partial_export(lang, &notes.join(", "), &err))
    } else if notes.is_empty() {
        ItemOutcome::skipped(tr(lang, K::OutAppsNoTargets))
    } else {
        ItemOutcome::ok(fmt_apps_exported(lang, &notes.join(", ")))
    }
}

fn restore_packages(selected: &[AppPackage], lang: Lang, log: &mut dyn FnMut(&str)) -> ItemOutcome {
    if selected.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNoPkgsSelected));
    }

    let need_winget = selected.iter().any(|p| p.source == PackageSource::Winget);
    let need_scoop = selected.iter().any(|p| p.source == PackageSource::Scoop);
    let need_choco = selected
        .iter()
        .any(|p| p.source == PackageSource::Chocolatey);

    let wg_ok = !need_winget || has_winget();
    let sc_ok = !need_scoop || has_scoop();
    let ch_ok = !need_choco || has_choco();

    let mut installed = 0usize;
    let mut failed: Vec<String> = Vec::new();
    for (idx, pkg) in selected.iter().enumerate() {
        log(&fmt_pkg_install_log(
            lang,
            idx + 1,
            selected.len(),
            pkg.source.label(),
            &pkg.id,
        ));

        let ok = match pkg.source {
            PackageSource::Winget => {
                if !wg_ok {
                    false
                } else {
                    hidden_cmd("winget")
                        .args([
                            "install",
                            "--id",
                            &pkg.id,
                            "--exact",
                            "--accept-package-agreements",
                            "--accept-source-agreements",
                        ])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                }
            }
            PackageSource::Scoop => {
                if !sc_ok {
                    false
                } else {
                    hidden_cmd("cmd")
                        .args(["/c", "scoop", "install", &pkg.id])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                }
            }
            PackageSource::Chocolatey => {
                if !ch_ok {
                    false
                } else {
                    hidden_cmd("cmd")
                        .args(["/c", "choco", "install", &pkg.id, "-y"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false)
                }
            }
        };

        if ok {
            installed += 1;
        } else {
            failed.push(pkg.display_label());
        }
    }

    if failed.is_empty() {
        ItemOutcome::ok(fmt_pkg_installed(lang, installed))
    } else {
        ItemOutcome::warn(fmt_pkg_failed(
            lang,
            installed,
            selected.len(),
            &failed.join(", "),
        ))
    }
}

fn backup_store_apps(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
if (-not (Get-Command Get-AppxPackage -ErrorAction SilentlyContinue)) {{
    Write-Output 'UNSUPPORTED'
    exit 0
}}
$apps = Get-AppxPackage | Select-Object Name, PackageFullName, Version | Sort-Object Name
$apps | Export-Csv (Join-Path {dest} 'StoreApps.csv') -NoTypeInformation -Encoding UTF8
Write-Output ("COUNT=" + $apps.Count)
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, out)) => {
            if out.lines().any(|l| l.trim() == "UNSUPPORTED") {
                return ItemOutcome::skipped(tr(lang, K::OutStoreUnsupported));
            }
            let count = out
                .lines()
                .find(|l| l.starts_with("COUNT="))
                .and_then(|l| l.strip_prefix("COUNT="))
                .unwrap_or("?");
            ItemOutcome::ok(fmt_store_exported(lang, count))
        }
        Ok((false, out)) => ItemOutcome::err(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn backup_env_vars(dest: &Path, lang: Lang) -> ItemOutcome {
    // Use PS 2.0-compatible PowerShell to distinguish User vs Machine env vars cleanly
    let ps = format!(
        r#"
$dest = {dest}
$u = [Environment]::GetEnvironmentVariables('User')
$m = [Environment]::GetEnvironmentVariables('Machine')
function Escape-JsonStr([string]$s) {{
    if ($null -eq $s) {{ return '' }}
    $s = $s.Replace('\', '\\').Replace('"', '\"').Replace("`r", '\r').Replace("`n", '\n').Replace("`t", '\t')
    return $s
}}
$lines = New-Object System.Collections.ArrayList
[void]$lines.Add('{{')
$keys = @($u.Keys | Sort-Object)
for ($i = 0; $i -lt $keys.Count; $i++) {{
    $k = [string]$keys[$i]
    $v = [string]$u[$k]
    $comma = if ($i -lt ($keys.Count - 1)) {{ ',' }} else {{ '' }}
    [void]$lines.Add(('  "' + (Escape-JsonStr $k) + '": "' + (Escape-JsonStr $v) + '"' + $comma))
}}
[void]$lines.Add('}}')
[System.IO.File]::WriteAllLines((Join-Path $dest 'User_EnvVars.json'), ($lines.ToArray() -as [string[]]), (New-Object System.Text.UTF8Encoding($false)))
$u.GetEnumerator() | Sort-Object Name | Format-Table -AutoSize | Out-String -Width 400 | Out-File (Join-Path $dest 'User_EnvVars.txt') -Encoding UTF8
$m.GetEnumerator() | Sort-Object Name | Format-Table -AutoSize | Out-String -Width 400 | Out-File (Join-Path $dest 'System_EnvVars.txt') -Encoding UTF8
($env:PATH -split ';') | Out-File (Join-Path $dest 'PATH_entries.txt') -Encoding UTF8
Write-Output ("UVARS=" + $u.Count)
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, out)) => {
            let count = out
                .lines()
                .find(|l| l.starts_with("UVARS="))
                .and_then(|l| l.strip_prefix("UVARS="))
                .unwrap_or("?");
            ItemOutcome::ok(fmt_env_exported(lang, count))
        }
        Ok((false, out)) => ItemOutcome::err(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn ps_str_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn restore_env_vars(src: &Path, lang: Lang) -> ItemOutcome {
    let json_path = src.join("User_EnvVars.json");
    if !json_path.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutEnvNotFound));
    }
    let content = match fs::read_to_string(&json_path) {
        Ok(c) => c,
        Err(e) => return ItemOutcome::err(fmt_env_read_err(lang, &e.to_string())),
    };
    let stripped = content.trim_start_matches('\u{FEFF}');
    let map: Value = match serde_json::from_str(stripped) {
        Ok(v) => v,
        Err(e) => return ItemOutcome::err(fmt_env_json_err(lang, &e.to_string())),
    };
    let Some(obj) = map.as_object() else {
        return ItemOutcome::skipped(tr(lang, K::OutEnvEmpty));
    };
    if obj.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutEnvEmpty));
    }

    // Build a PS 2.0-compatible script (works on Windows 7+ without ConvertFrom-Json / -Raw / ::new())
    let mut ps = String::from("$applied = 0\n");
    for (k, val) in obj {
        let v_str = match val {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        if k.eq_ignore_ascii_case("Path") {
            ps.push_str(&format!(
                "$curr = [Environment]::GetEnvironmentVariable('Path', 'User')\n\
                 $newList = New-Object System.Collections.ArrayList\n\
                 if ($curr) {{ foreach ($c in ($curr -split ';')) {{ if ($c -ne '') {{ [void]$newList.Add($c) }} }} }}\n\
                 foreach ($entry in ({} -split ';')) {{\n\
                     if ($entry -and ($newList -notcontains $entry)) {{ [void]$newList.Add($entry) }}\n\
                 }}\n\
                 [Environment]::SetEnvironmentVariable('Path', ($newList.ToArray() -join ';'), 'User')\n\
                 $applied++\n",
                ps_str_literal(&v_str)
            ));
        } else {
            ps.push_str(&format!(
                "[Environment]::SetEnvironmentVariable({}, {}, 'User')\n$applied++\n",
                ps_str_literal(k),
                ps_str_literal(&v_str)
            ));
        }
    }
    ps.push_str("Write-Output (\"APPLIED=\" + $applied)\n");

    match run_ps(&ps) {
        Ok((true, out)) => {
            let count = out
                .lines()
                .find(|l| l.starts_with("APPLIED="))
                .and_then(|l| l.strip_prefix("APPLIED="))
                .unwrap_or("?");
            ItemOutcome::ok(fmt_env_applied(lang, count))
        }
        Ok((false, out)) => ItemOutcome::err(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn backup_hosts(dest: &Path, mode: CopyMode, lang: Lang) -> ItemOutcome {
    let hosts = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    let stats = copy_path_with_mode(hosts, &dest.join("hosts"), &[], &[], mode);
    summarize_copy_stats_lang(tr(lang, K::OutHostsCopied), stats, lang)
}

fn restore_hosts(src: &Path, lang: Lang) -> ItemOutcome {
    let src_file = src.join("hosts");
    if !src_file.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutHostsMissing));
    }
    let dst_file = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    match fs::copy(&src_file, dst_file) {
        Ok(_) => ItemOutcome::ok(tr(lang, K::OutHostsRestored)),
        Err(e) => ItemOutcome::err(fmt_hosts_admin_fail(lang, &e.to_string())),
    }
}

fn backup_registry_opts(dest: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    let keys = [
        (
            "HKCU_Run.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
        ),
        (
            "HKLM_Run.reg",
            r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run",
        ),
        (
            "Explorer_Advanced.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        ),
        (
            "Themes_Personalize.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        ),
        ("Desktop.reg", r"HKCU\Control Panel\Desktop"),
    ];

    let mut exported = 0usize;
    for (file, key) in keys {
        if !subkey_allowed(subkeys, &format!("reg::{file}")) {
            continue;
        }
        let out_file = dest.join(file);
        if let Ok(status) = hidden_cmd("reg")
            .args(["export", key, &out_file.to_string_lossy(), "/y"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if status.success() {
                exported += 1;
            }
        }
    }

    if exported == 0 {
        ItemOutcome::warn(tr(lang, K::OutRegNoneExported))
    } else {
        ItemOutcome::ok(fmt_reg_exported(lang, exported))
    }
}

fn restore_registry_opts(src: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    let Ok(entries) = fs::read_dir(src) else {
        return ItemOutcome::skipped(tr(lang, K::OutRegFolderMissing));
    };
    let selected_names = entry_name_set(subkeys);
    let mut imported = 0usize;
    let mut failed: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("reg") {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(names) = &selected_names {
                if !names.contains(&name) {
                    continue;
                }
            }
            let ok = hidden_cmd("reg")
                .args(["import", &p.to_string_lossy()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                imported += 1;
            } else {
                failed.push(name);
            }
        }
    }
    if failed.is_empty() && imported > 0 {
        ItemOutcome::ok(fmt_reg_imported(lang, imported))
    } else if imported == 0 && failed.is_empty() {
        ItemOutcome::skipped(tr(lang, K::OutRegNoneFound))
    } else {
        ItemOutcome::warn(fmt_reg_partial(lang, imported, &failed.join(", ")))
    }
}

fn backup_fonts_opts(
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let dir = appdata_local()
        .join("Microsoft")
        .join("Windows")
        .join("Fonts");
    if !dir.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutFontsFolderMissing));
    }
    let excl_rels = exclude_rel_set(subkeys);
    let stats = match entry_name_set(subkeys) {
        Some(names) => copy_selected_entries_with_exclusions(
            &dir,
            &dest.join("Files"),
            &names,
            &[],
            &[],
            &excl_rels,
            "",
            mode,
        ),
        None => {
            copy_path_with_exclusions(&dir, &dest.join("Files"), &[], &[], &excl_rels, "", mode)
        }
    };
    let reg_out = dest.join("HKCU_Fonts.reg");
    let _ = hidden_cmd("reg")
        .args([
            "export",
            r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts",
            &reg_out.to_string_lossy(),
            "/y",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    summarize_copy_stats_lang(tr(lang, K::OutFontsBackedUp), stats, lang)
}

fn restore_fonts_opts(src: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    let files_src = src.join("Files");
    if !files_src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutFontsMissing));
    }
    let dir = appdata_local()
        .join("Microsoft")
        .join("Windows")
        .join("Fonts");
    let excl_rels = exclude_rel_set(subkeys);
    let stats = match entry_name_set(subkeys) {
        Some(names) => copy_selected_entries_with_exclusions(
            &files_src,
            &dir,
            &names,
            &[],
            &[],
            &excl_rels,
            "",
            CopyMode::Full,
        ),
        None => {
            copy_path_with_exclusions(&files_src, &dir, &[], &[], &excl_rels, "", CopyMode::Full)
        }
    };
    let reg_file = src.join("HKCU_Fonts.reg");
    if reg_file.exists() {
        let _ = hidden_cmd("reg")
            .args(["import", &reg_file.to_string_lossy()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    summarize_copy_stats_lang(tr(lang, K::OutFontsRestored), stats, lang)
}

fn backup_scheduled_tasks(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
if (Get-Command Get-ScheduledTask -ErrorAction SilentlyContinue) {{
    $tasks = Get-ScheduledTask -ErrorAction SilentlyContinue |
        Where-Object {{ $_.TaskPath -notlike '\Microsoft\*' -and $_.TaskName -notlike 'User_*' }}
    $count = 0
    foreach ($t in $tasks) {{
        $safe = ($t.TaskName -replace '[\\/:*?"<>|]', '_')
        $xml = Export-ScheduledTask -TaskName $t.TaskName -TaskPath $t.TaskPath -ErrorAction SilentlyContinue
        if ($xml) {{
            $xml | Out-File (Join-Path $dest ($safe + '.xml')) -Encoding UTF8
            $count++
        }}
    }}
    Write-Output ("TASKS=" + $count)
}} else {{
    schtasks /query /fo CSV /v > (Join-Path $dest 'ScheduledTasks.csv') 2>$null
    Write-Output 'FALLBACK_CSV'
}}
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, out)) => {
            if out.lines().any(|l| l.trim() == "FALLBACK_CSV") {
                return ItemOutcome::ok(tr(lang, K::OutTasksFallback));
            }
            let count = out
                .lines()
                .find(|l| l.starts_with("TASKS="))
                .and_then(|l| l.strip_prefix("TASKS="))
                .unwrap_or("0");
            if count == "0" {
                ItemOutcome::skipped(tr(lang, K::OutTasksNone))
            } else {
                ItemOutcome::ok(fmt_tasks_exported(lang, count))
            }
        }
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn backup_system_ref(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
dism /online /get-drivers /format:table > (Join-Path $dest 'DriversList.txt') 2>$null
pnputil /enum-drivers > (Join-Path $dest 'DriversDetailed.txt') 2>$null
Get-Service | Select-Object Name, DisplayName, Status, StartType | Export-Csv (Join-Path $dest 'Services.csv') -NoTypeInformation -Encoding UTF8
powercfg /list > (Join-Path $dest 'PowerPlans.txt') 2>$null
powercfg /query >> (Join-Path $dest 'PowerPlans.txt') 2>$null
systeminfo > (Join-Path $dest 'SystemInfo.txt') 2>$null
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutSysRefOk)),
        Ok((false, out)) => ItemOutcome::warn(fmt_partial_export(lang, &out)),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn list_wifi_ssids() -> Vec<String> {
    let Ok(out) = hidden_cmd("netsh")
        .args(["wlan", "show", "profiles"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter(|l| l.contains("All User Profile"))
        .filter_map(|l| l.split_once(':').map(|(_, r)| r.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn backup_wifi_opts(dest: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    let profiles_dir = dest.join("profiles");
    let _ = fs::create_dir_all(&profiles_dir);
    let ssids: Vec<String> = list_wifi_ssids()
        .into_iter()
        .filter(|ssid| subkey_allowed(subkeys, &format!("wifi::{ssid}")))
        .collect();
    if ssids.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutWifiNone));
    }

    let mut exported = 0usize;
    let mut pw_dump = String::new();
    for ssid in &ssids {
        let name_arg = format!("name={ssid}");
        let folder_arg = format!("folder={}", profiles_dir.to_string_lossy());
        let ok = hidden_cmd("netsh")
            .args([
                "wlan",
                "export",
                "profile",
                &name_arg,
                &folder_arg,
                "key=clear",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            exported += 1;
        }
        pw_dump.push_str(&format!("=== {ssid} ===\r\n"));
        if let Ok(out) = hidden_cmd("netsh")
            .args(["wlan", "show", "profile", &name_arg, "key=clear"])
            .output()
        {
            pw_dump.push_str(&String::from_utf8_lossy(&out.stdout));
            pw_dump.push_str("\r\n");
        }
    }
    let _ = fs::write(dest.join("AllPasswords.txt"), pw_dump);

    if exported == 0 {
        ItemOutcome::warn(tr(lang, K::OutWifiExportNone))
    } else {
        ItemOutcome::ok(fmt_wifi_exported(lang, exported))
    }
}

fn restore_wifi_opts(src: &Path, subkeys: Option<&HashSet<String>>, lang: Lang) -> ItemOutcome {
    let profiles_dir = src.join("profiles");
    let Ok(entries) = fs::read_dir(&profiles_dir) else {
        return ItemOutcome::skipped(tr(lang, K::OutWifiNoXmlInBak));
    };
    let selected_names = entry_name_set(subkeys);
    let mut added = 0usize;
    let mut failed = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("xml") {
            let fname = entry.file_name().to_string_lossy().to_string();
            if let Some(names) = &selected_names {
                if !names.contains(&fname) {
                    continue;
                }
            }
            let arg = format!("filename={}", p.to_string_lossy());
            let ok = hidden_cmd("netsh")
                .args(["wlan", "add", "profile", &arg])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                added += 1;
            } else {
                failed += 1;
            }
        }
    }
    if added == 0 && failed == 0 {
        ItemOutcome::skipped(tr(lang, K::OutWifiNoXml))
    } else if failed == 0 {
        ItemOutcome::ok(fmt_wifi_imported(lang, added))
    } else {
        ItemOutcome::warn(fmt_wifi_partial(lang, added, failed))
    }
}

fn backup_network_ref(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
ipconfig /all > (Join-Path $dest 'IPConfig.txt') 2>$null
if (Get-Command Get-NetAdapter -ErrorAction SilentlyContinue) {{
    Get-NetAdapter | Select-Object Name, InterfaceDescription, Status, MacAddress | Export-Csv (Join-Path $dest 'Adapters.csv') -NoTypeInformation -Encoding UTF8
    Get-DnsClientServerAddress | Export-Csv (Join-Path $dest 'DNS.csv') -NoTypeInformation -Encoding UTF8
}} else {{
    netsh interface ip show config > (Join-Path $dest 'NetshIPConfig.txt') 2>$null
}}
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutNetRefOk)),
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

fn backup_code_editor_opts(
    name: &str,
    user_dir: &Path,
    cli_cmd: &str,
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    if !user_dir.exists() {
        return ItemOutcome::skipped(fmt_editor_not_found(lang, name));
    }
    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for item in ["settings.json", "keybindings.json", "snippets", "profiles"] {
        if !subkey_allowed(subkeys, &format!("code::{item}")) {
            continue;
        }
        let sp = user_dir.join(item);
        if sp.exists() {
            total.merge(copy_path_with_exclusions(
                &sp,
                &dest.join(item),
                &[],
                &[],
                &excl_rels,
                item,
                mode,
            ));
        }
    }
    if subkey_allowed(subkeys, "code::extensions") {
        if let Ok(out) = hidden_cmd("cmd")
            .args(["/c", cli_cmd, "--list-extensions"])
            .output()
        {
            if out.status.success() && !out.stdout.is_empty() {
                let _ = fs::write(dest.join("extensions.txt"), &out.stdout);
            }
        }
    }
    summarize_copy_stats_lang(&fmt_editor_backed_up(lang, name), total, lang)
}

fn restore_code_editor_opts(
    name: &str,
    user_dir: &Path,
    cli_cmd: &str,
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for item in ["settings.json", "keybindings.json", "snippets", "profiles"] {
        if let Some(names) = &selected_names {
            if !names.contains(item) {
                continue;
            }
        }
        let sp = src.join(item);
        if sp.exists() {
            total.merge(copy_path_with_exclusions(
                &sp,
                &user_dir.join(item),
                &[],
                &[],
                &excl_rels,
                item,
                CopyMode::Full,
            ));
        }
    }

    let mut ext_ok = 0usize;
    let mut ext_fail = 0usize;
    let ext_allowed = selected_names
        .as_ref()
        .is_none_or(|names| names.contains("extensions.txt"));
    let ext_file = src.join("extensions.txt");
    if ext_allowed && ext_file.exists() {
        if let Ok(content) = fs::read_to_string(&ext_file) {
            for line in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let ok = hidden_cmd("cmd")
                    .args(["/c", cli_cmd, "--install-extension", line])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if ok {
                    ext_ok += 1;
                } else {
                    ext_fail += 1;
                }
            }
        }
    }

    let note = if ext_ok + ext_fail > 0 {
        fmt_editor_restored_ext(lang, name, total.files, ext_ok, ext_fail)
    } else {
        fmt_editor_restored(lang, name, total.files)
    };
    if ext_fail > 0 || !total.errors.is_empty() {
        ItemOutcome::warn(note)
    } else {
        ItemOutcome::ok(note)
    }
}

fn terminal_ps_pairs() -> Vec<(String, PathBuf)> {
    let local = appdata_local();
    let docs = shell_folder("Personal", "Documents");
    vec![
        (
            "WindowsTerminal_settings.json".into(),
            local
                .join("Packages")
                .join("Microsoft.WindowsTerminal_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
        ),
        (
            "WindowsTerminalPreview_settings.json".into(),
            local
                .join("Packages")
                .join("Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
        ),
        (
            "PS7_profile.ps1".into(),
            docs.join("PowerShell")
                .join("Microsoft.PowerShell_profile.ps1"),
        ),
        (
            "PS5_profile.ps1".into(),
            docs.join("WindowsPowerShell")
                .join("Microsoft.PowerShell_profile.ps1"),
        ),
    ]
}

fn backup_terminal_ps_opts(
    dest: &Path,
    mode: CopyMode,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    backup_folder_pairs_opts(&terminal_ps_pairs(), dest, false, mode, subkeys, lang)
}

fn restore_terminal_ps_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    restore_folder_pairs_opts(&terminal_ps_pairs(), src, subkeys, lang)
}

fn backup_activation(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
$winOut = Join-Path $dest 'WindowsActivation.txt'
cscript //nologo "$env:SystemRoot\System32\slmgr.vbs" /dli > $winOut 2>$null
cscript //nologo "$env:SystemRoot\System32\slmgr.vbs" /dlv >> $winOut 2>$null
foreach ($op in @(
    'C:\Program Files\Microsoft Office\Office16\ospp.vbs',
    'C:\Program Files (x86)\Microsoft Office\Office16\ospp.vbs'
)) {{
    if (Test-Path $op) {{
        cscript //nologo $op /dstatus > (Join-Path $dest 'OfficeActivation.txt') 2>$null
        break
    }}
}}
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutActivationOk)),
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_round_trip_preserves_dynamic_entries() {
        let m = Manifest {
            schema_version: 1,
            created_at: "2026-11-26T22:00:00".into(),
            hostname: "MYPC".into(),
            username: "Admin".into(),
            encrypted: false,
            items: vec![
                ManifestEntry {
                    id: "apps_list".into(),
                    display: "Apps List".into(),
                    category: "Apps".into(),
                    subdir: "Apps".into(),
                    restorable: true,
                    restore_note: "winget".into(),
                    kind: EntryKind::BuiltIn,
                    target_name: None,
                    original_path: None,
                    needs_admin: false,
                },
                ManifestEntry {
                    id: "appdata_roaming::LocalSend".into(),
                    display: "AppData| Roaming\\LocalSend".into(),
                    category: "AppData".into(),
                    subdir: r"AppData_Roaming\LocalSend".into(),
                    restorable: true,
                    restore_note: "copy back".into(),
                    kind: EntryKind::AppDataRoaming,
                    target_name: Some("LocalSend".into()),
                    original_path: None,
                    needs_admin: false,
                },
                ManifestEntry {
                    id: "custom::0".into(),
                    display: "Custom | C:\\Tools".into(),
                    category: "Custom".into(),
                    subdir: r"Custom\0_Tools".into(),
                    restorable: true,
                    restore_note: "restore".into(),
                    kind: EntryKind::CustomPath,
                    target_name: Some("Tools".into()),
                    original_path: Some(r"C:\Tools".into()),
                    needs_admin: false,
                },
            ],
        };

        let json = serde_json::to_string_pretty(&m).unwrap();
        let parsed: Manifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.items.len(), 3);
        assert!(!parsed.encrypted);
        assert_eq!(parsed.items[1].kind, EntryKind::AppDataRoaming);
        assert_eq!(parsed.items[1].target_name.as_deref(), Some("LocalSend"));
        assert_eq!(parsed.items[2].kind, EntryKind::CustomPath);
        assert_eq!(parsed.items[2].original_path.as_deref(), Some(r"C:\Tools"));
    }

    #[test]
    fn folder_pairs_backup_and_restore_round_trip_and_subkeys() {
        let base = std::env::temp_dir().join(format!("items_roundtrip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let origin = base.join("origin");
        let backup = base.join("backup");
        fs::create_dir_all(origin.join("keep_dir")).unwrap();
        fs::create_dir_all(origin.join("skip_dir")).unwrap();
        fs::write(origin.join("keep_dir").join("a.txt"), b"keep").unwrap();
        fs::write(origin.join("skip_dir").join("b.txt"), b"skip").unwrap();
        fs::write(origin.join("config.json"), b"{\"theme\":\"dark\"}").unwrap();

        let pairs = vec![("".into(), origin.clone())];
        let sub = HashSet::from([
            "entry::keep_dir".to_string(),
            "entry::config.json".to_string(),
        ]);
        let b_out =
            backup_folder_pairs_opts(&pairs, &backup, false, CopyMode::Full, Some(&sub), Lang::En);
        assert!(matches!(b_out.status, OutcomeStatus::Ok));
        assert!(backup.join("config.json").exists());
        assert!(backup.join("keep_dir").join("a.txt").exists());
        assert!(!backup.join("skip_dir").exists());

        fs::remove_dir_all(&origin).unwrap();
        let r_out = restore_folder_pairs_opts(&pairs, &backup, None, Lang::En);
        assert!(matches!(r_out.status, OutcomeStatus::Ok));
        assert_eq!(
            fs::read_to_string(origin.join("config.json")).unwrap(),
            "{\"theme\":\"dark\"}"
        );
        assert!(origin.join("keep_dir").join("a.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn build_builtin_items_has_32_unique_ids_and_valid_subdirs() {
        use std::collections::{HashMap, HashSet};

        let items = build_builtin_items();
        assert_eq!(items.len(), 32);

        let mut ids = HashSet::new();
        let mut by_subdir: HashMap<&str, Vec<&str>> = HashMap::new();
        for item in &items {
            assert!(!item.id.is_empty());
            assert!(!item.subdir.is_empty());
            assert!(ids.insert(item.id.as_str()), "duplicate id: {}", item.id);
            by_subdir
                .entry(item.subdir.as_str())
                .or_default()
                .push(item.id.as_str());
        }
        assert_eq!(ids.len(), 32);

        // `apps_list` and `store_apps` intentionally share `Apps` (writing separate files).
        let shared: Vec<(&str, &Vec<&str>)> = by_subdir
            .iter()
            .filter(|(_, group)| group.len() > 1)
            .map(|(k, v)| (*k, v))
            .collect();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].0, "Apps");
        assert_eq!(shared[0].1.as_slice(), &["apps_list", "store_apps"]);
    }

    #[test]
    fn execute_restore_handles_missing_source_and_reference_only_items() {
        let base = std::env::temp_dir().join(format!("items_restore_ref_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let items = build_builtin_items();
        let desktop = items.iter().find(|i| i.id == "desktop").unwrap();
        let store_apps = items.iter().find(|i| i.id == "store_apps").unwrap();
        let licenses = items.iter().find(|i| i.id == "licenses").unwrap();
        let mut noop_log = |_: &str| {};

        let missing = execute_restore(desktop, &base.join("missing_dir"), &[], &mut noop_log);
        assert!(matches!(missing.status, OutcomeStatus::Skipped));
        assert_eq!(missing.message, "backup source folder missing");

        let apps_src = base.join("Apps");
        fs::create_dir_all(&apps_src).unwrap();
        let store_out = execute_restore(store_apps, &apps_src, &[], &mut noop_log);
        assert!(matches!(store_out.status, OutcomeStatus::Skipped));
        assert!(store_out.message.starts_with("reference only ("));

        let lic_src = base.join("Licenses");
        fs::create_dir_all(&lic_src).unwrap();
        let lic_out = execute_restore(licenses, &lic_src, &[], &mut noop_log);
        assert!(matches!(lic_out.status, OutcomeStatus::Skipped));
        assert!(lic_out.message.starts_with("reference only ("));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn execute_dynamic_restore_validates_fields_and_missing_sources() {
        let base =
            std::env::temp_dir().join(format!("items_dynamic_restore_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let existing_src = base.join("src");
        fs::create_dir_all(&existing_src).unwrap();
        fs::write(existing_src.join("sample.txt"), b"data").unwrap();
        let missing_src = base.join("missing_src");

        let mk_entry = |kind: EntryKind, target_name: Option<&str>, original_path: Option<&str>| {
            ManifestEntry {
                id: "dyn".into(),
                display: "Dyn".into(),
                category: "Cat".into(),
                subdir: "Dyn".into(),
                restorable: true,
                restore_note: "restore".into(),
                kind,
                target_name: target_name.map(str::to_string),
                original_path: original_path.map(str::to_string),
                needs_admin: false,
            }
        };

        let missing_roaming_target = execute_dynamic_restore(
            &mk_entry(EntryKind::AppDataRoaming, None, None),
            &existing_src,
            "Old",
        );
        assert!(matches!(
            missing_roaming_target.status,
            OutcomeStatus::Error
        ));
        assert_eq!(
            missing_roaming_target.message,
            "missing target_name in manifest"
        );

        let missing_local_target = execute_dynamic_restore(
            &mk_entry(EntryKind::AppDataLocal, None, None),
            &existing_src,
            "Old",
        );
        assert!(matches!(missing_local_target.status, OutcomeStatus::Error));
        assert_eq!(
            missing_local_target.message,
            "missing target_name in manifest"
        );

        let missing_custom_orig = execute_dynamic_restore(
            &mk_entry(EntryKind::CustomPath, Some("Tools"), None),
            &existing_src,
            "Old",
        );
        assert!(matches!(missing_custom_orig.status, OutcomeStatus::Error));
        assert_eq!(
            missing_custom_orig.message,
            "missing original_path in manifest"
        );

        let builtin_err = execute_dynamic_restore(
            &mk_entry(EntryKind::BuiltIn, None, None),
            &existing_src,
            "Old",
        );
        assert!(matches!(builtin_err.status, OutcomeStatus::Error));
        assert_eq!(builtin_err.message, "unexpected BuiltIn kind");

        let roaming_missing_src = execute_dynamic_restore(
            &mk_entry(EntryKind::AppDataRoaming, Some("FakeApp"), None),
            &missing_src,
            "Old",
        );
        assert!(matches!(roaming_missing_src.status, OutcomeStatus::Skipped));
        assert_eq!(roaming_missing_src.message, "backup folder missing");

        let custom_missing_src = execute_dynamic_restore(
            &mk_entry(EntryKind::CustomPath, Some("Tools"), Some(r"D:\Tools")),
            &missing_src,
            "Old",
        );
        assert!(matches!(custom_missing_src.status, OutcomeStatus::Skipped));
        assert_eq!(custom_missing_src.message, "backup folder missing");

        let custom_dst = base.join("custom_restored");
        let custom_ok = execute_dynamic_restore(
            &mk_entry(
                EntryKind::CustomPath,
                Some("custom_restored"),
                Some(&custom_dst.to_string_lossy()),
            ),
            &existing_src,
            "",
        );
        assert!(matches!(custom_ok.status, OutcomeStatus::Ok));
        assert_eq!(
            fs::read_to_string(custom_dst.join("sample.txt")).unwrap(),
            "data"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn nested_subitems_probe_and_filtered_backup_work_for_chromium_and_restore() {
        let base = std::env::temp_dir().join(format!("items_nested_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let user_data = base.join("UserData");
        let prof_def = user_data.join("Default");
        let prof_1 = user_data.join("Profile 1");
        fs::create_dir_all(&prof_def).unwrap();
        fs::create_dir_all(&prof_1).unwrap();
        fs::write(prof_def.join("Bookmarks"), b"bm_def").unwrap();
        fs::write(prof_def.join("Preferences"), b"pref_def").unwrap();
        fs::write(prof_1.join("Bookmarks"), b"bm_p1").unwrap();

        let browser = BackupItem {
            id: "test_browser".into(),
            display: "Web | TestBrowser".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Test".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: user_data.clone(),
                process_exe: "nonexistent.exe",
            },
        };

        let subs = probe_subitems(&browser);
        assert!(subs.iter().any(|s| s.key == "profile::Default"));
        assert!(subs.iter().any(|s| s.key == "profile::Profile 1"));
        assert!(subs.iter().any(|s| s.key == "part::bookmarks"));

        // Back up only Default profile + Bookmarks part
        let bak_dest = base.join("bak");
        let filter = HashSet::from([
            "profile::Default".to_string(),
            "part::bookmarks".to_string(),
        ]);
        let out = execute_backup_with_options(&browser, &bak_dest, CopyMode::Full, Some(&filter));
        assert!(matches!(out.status, OutcomeStatus::Ok));
        assert!(bak_dest.join("Default").join("Bookmarks").is_file());
        assert!(!bak_dest.join("Default").join("Preferences").exists());
        assert!(!bak_dest.join("Profile 1").exists());

        // Check restore sub-item probing on snapshot directory
        let entry = ManifestEntry {
            id: "test_browser".into(),
            display: "Web | TestBrowser".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Test".into(),
            restorable: true,
            restore_note: "copy".into(),
            kind: EntryKind::BuiltIn,
            target_name: None,
            original_path: None,
            needs_admin: false,
        };
        let restore_subs = probe_restore_subitems(&entry, &bak_dest);
        assert_eq!(restore_subs.len(), 1);
        assert_eq!(restore_subs[0].key, "entry::Default");
        assert!(has_restore_subitems(&entry, &bak_dest, false));
        assert!(!has_restore_subitems(&entry, &bak_dest, true));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn five_level_tree_probing_cap_and_deep_filtered_backup_work() {
        let base = std::env::temp_dir().join(format!("items_5level_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root_src = base.join("Docs");
        let deep_5 = root_src
            .join("L1_Work")
            .join("L2_App")
            .join("L3_Src")
            .join("L4_Leaf");
        let deep_skip = root_src.join("L1_Work").join("L2_App").join("L3_Scratch");
        let same_type = root_src.join("L1_Album");
        fs::create_dir_all(&deep_5).unwrap();
        fs::create_dir_all(&deep_skip).unwrap();
        fs::create_dir_all(&same_type).unwrap();
        fs::write(deep_5.join("code.rs"), b"fn ok(){}").unwrap();
        fs::write(deep_skip.join("temp.dat"), b"discard").unwrap();
        fs::write(
            root_src.join("L1_Work").join("L2_App").join("README.md"),
            b"doc",
        )
        .unwrap();
        for i in 0..6 {
            fs::write(same_type.join(format!("pic_{i}.png")), b"img").unwrap();
        }

        let item = BackupItem {
            id: "test_docs".into(),
            display: "User | Docs".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Docs".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), root_src.clone())],
                exclude_caches: false,
            },
        };

        let mut tree = probe_item_children(&item);
        // L1_Album (only 6 .png files) must stop tracing cleanly (expandable == false)
        let album = tree
            .iter()
            .find(|n| n.key == "entry::L1_Album")
            .expect("album node");
        assert!(!album.expandable);
        assert!(album.detail.contains(".png"));

        // L1_Work (depth 1) -> L2_App (depth 2) -> L3_Src (depth 3) -> L4_Leaf (depth 4 = 5th tier cap)
        let l1 = tree
            .iter_mut()
            .find(|n| n.key == "entry::L1_Work")
            .expect("l1");
        assert!(l1.expandable && expand_tree_node_children(l1));
        let l2 = l1
            .children
            .iter_mut()
            .find(|n| n.label.contains("L2_App"))
            .expect("l2");
        assert_eq!(l2.depth, 2);
        assert!(l2.expandable && expand_tree_node_children(l2));

        let l3_src_idx = l2
            .children
            .iter()
            .position(|n| n.label.contains("L3_Src"))
            .unwrap();
        let l3_scratch_idx = l2
            .children
            .iter()
            .position(|n| n.label.contains("L3_Scratch"))
            .unwrap();
        l2.children[l3_scratch_idx].checked = false;

        assert_eq!(l2.children[l3_src_idx].depth, 3);
        assert!(
            l2.children[l3_src_idx].expandable
                && expand_tree_node_children(&mut l2.children[l3_src_idx])
        );
        let l4 = &mut l2.children[l3_src_idx].children[0];
        assert_eq!(l4.depth, 4);
        assert!(!l4.expandable); // Capped at 5 total levels (depth 0..=4)!
        assert!(!expand_tree_node_children(l4));

        // Backup with depth-3 sibling L3_Scratch unchecked
        let subkeys = collect_tree_selection(&tree).expect("selection filter expected");
        let bak_dest = base.join("bak");
        let out = execute_backup_with_options(&item, &bak_dest, CopyMode::Full, Some(&subkeys));
        assert!(matches!(out.status, OutcomeStatus::Ok));
        assert!(bak_dest
            .join("L1_Work/L2_App/L3_Src/L4_Leaf/code.rs")
            .is_file());
        assert!(!bak_dest.join("L1_Work/L2_App/L3_Scratch").exists());
        assert!(bak_dest.join("L1_Album/pic_0.png").is_file());

        let _ = fs::remove_dir_all(&base);
    }
}
