use std::fs;

use crate::fs_ops::{probe_path, QuickProbe, CACHE_DIR_EXCLUDES};
use crate::i18n::{fmt_custom_entries, tr, Lang, K};
use crate::theme::CellTone;
use crate::win::{
    appdata_local, appdata_roaming, hosts_file_path, program_data, shell_folder, user_profile,
};

use super::browsers::{detect_chromium_profiles, CHROMIUM_FILES};
use super::dev::{find_steam_dir, terminal_ps_pairs};
use super::system::list_wifi_ssids;
use super::{BackupItem, ItemStrategy, ProbedItem};

pub fn build_builtin_items() -> Vec<BackupItem> {
    let profile = user_profile();
    let roaming = appdata_roaming();
    let local = appdata_local();
    let progdata = program_data();

    let desktop = shell_folder("Desktop", "Desktop");
    let documents = shell_folder("Personal", "Documents");
    let downloads = shell_folder("{374DE290-123F-4565-9164-39C4925E467B}", "Downloads");
    let pictures = shell_folder("My Pictures", "Pictures");
    let videos = shell_folder("My Video", "Videos");
    let music = shell_folder("My Music", "Music");
    let saved_games = shell_folder("{4C5C32FF-BB9D-43b0-B5B4-2D72E54EAAA4}", "Saved Games");

    vec![
        // ── Apps ──────────────────────────────────────────────────────────
        BackupItem {
            id: "apps_list".into(),
            display: "Apps   | Installed Apps List (Winget / Scoop / Choco)".into(),
            category: "Apps".into(),
            subdir: "Apps".into(),
            default_on: true,
            restorable: true,
            restore_note: "package reinstall picker".into(),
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
        BackupItem {
            id: "videos".into(),
            display: "User   | Videos".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Videos".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), videos)],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "music".into(),
            display: "User   | Music".into(),
            category: "User Folders".into(),
            subdir: r"UserFolders\Music".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![("".into(), music)],
                exclude_caches: true,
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
            strategy: ItemStrategy::GeckoBrowser {
                root_dir: roaming.join("Mozilla").join("Firefox"),
                process_exe: "firefox.exe",
            },
        },
        BackupItem {
            id: "opera".into(),
            display: "Web    | Opera & Opera GX (Bookmarks, Settings, Themes)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Opera".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first; logins/cookies excluded)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![
                    (
                        "OperaStable".into(),
                        roaming.join("Opera Software").join("Opera Stable"),
                    ),
                    (
                        "OperaGX".into(),
                        roaming.join("Opera Software").join("Opera GX Stable"),
                    ),
                ],
                exclude_caches: true,
            },
        },
        BackupItem {
            id: "vivaldi".into(),
            display: "Web    | Vivaldi Browser (Bookmarks, Extensions, Settings)".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Vivaldi".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::ChromiumBrowser {
                user_data_dir: local.join("Vivaldi").join("User Data"),
                process_exe: "vivaldi.exe",
            },
        },
        BackupItem {
            id: "zen".into(),
            display: "Web    | Zen Browser Profile".into(),
            category: "Browsers".into(),
            subdir: r"Browsers\Zen".into(),
            default_on: true,
            restorable: true,
            restore_note: "copy back (close browser first)".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::GeckoBrowser {
                root_dir: roaming.join("zen"),
                process_exe: "zen.exe",
            },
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
            display: "Game   | Game Saves (Saved Games, My Games)".into(),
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
            default_on: false,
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
        BackupItem {
            id: "dotfiles".into(),
            display: "Dev    | Home Dotfiles (.claude, .codex, .npmrc, .cargo, .wslconfig)".into(),
            category: "Dev".into(),
            subdir: r"Dev\Dotfiles".into(),
            default_on: false,
            restorable: true,
            restore_note: "copy back".into(),
            needs_admin_restore: false,
            strategy: ItemStrategy::FolderPairs {
                pairs: vec![
                    (".claude".into(), profile.join(".claude")),
                    (".claude.json".into(), profile.join(".claude.json")),
                    (".codex".into(), profile.join(".codex")),
                    (".npmrc".into(), profile.join(".npmrc")),
                    (".yarnrc.yml".into(), profile.join(".yarnrc.yml")),
                    (
                        ".cargo-config".into(),
                        profile.join(".cargo").join("config.toml"),
                    ),
                    (".wslconfig".into(), profile.join(".wslconfig")),
                    (".vimrc".into(), profile.join(".vimrc")),
                ],
                exclude_caches: true,
            },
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

/// Probe items in parallel using bounded worker threads while preserving deterministic order.
pub fn probe_all(items: Vec<BackupItem>) -> Vec<ProbedItem> {
    probe_all_lang(items, Lang::En)
}

pub fn probe_all_lang(items: Vec<BackupItem>, lang: Lang) -> Vec<ProbedItem> {
    let n = items.len();
    if n <= 4 {
        return items
            .into_iter()
            .map(|item| {
                let (badge, found, badge_tone, est_bytes) = probe_item_lang(&item.strategy, lang);
                let suggested_on = item.default_on && found;
                ProbedItem {
                    item,
                    status_badge: badge,
                    suggested_on,
                    found,
                    badge_tone,
                    est_bytes,
                }
            })
            .collect();
    }

    let worker_count = 6usize.min(n);
    let slots: Vec<std::sync::Mutex<Option<ProbedItem>>> =
        (0..n).map(|_| std::sync::Mutex::new(None)).collect();
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| loop {
                let idx = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if idx >= n {
                    break;
                }
                let item = &items[idx];
                let (badge, found, badge_tone, est_bytes) = probe_item_lang(&item.strategy, lang);
                let suggested_on = item.default_on && found;
                let probed = ProbedItem {
                    item: item.clone(),
                    status_badge: badge,
                    suggested_on,
                    found,
                    badge_tone,
                    est_bytes,
                };
                if let Ok(mut slot) = slots[idx].lock() {
                    *slot = Some(probed);
                }
            });
        }
    });
    slots
        .into_iter()
        .filter_map(|m| m.into_inner().ok().flatten())
        .collect()
}

fn probe_item_lang(strategy: &ItemStrategy, lang: Lang) -> (String, bool, CellTone, u64) {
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
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            } else if total_files == 0 && !trunc {
                (tr(lang, K::BadgeEmpty).into(), false, CellTone::Muted, 0)
            } else {
                let probe = QuickProbe {
                    exists: true,
                    files: total_files,
                    bytes: total_bytes,
                    truncated: trunc,
                };
                (
                    probe.format_badge_lang(lang),
                    true,
                    CellTone::Green,
                    total_bytes,
                )
            }
        }
        ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
            let profiles = detect_chromium_profiles(user_data_dir);
            if !profiles.is_empty() {
                const MAX_CHROMIUM_PROBE_ENTRIES: usize = 256;
                let mut total_files = 0usize;
                let mut total_bytes = 0u64;
                let mut trunc = profiles.len() > 4;
                let ls = probe_path(&user_data_dir.join("Local State"), &[], 1);
                if ls.exists {
                    total_files = total_files.saturating_add(ls.files);
                    total_bytes = total_bytes.saturating_add(ls.bytes);
                }
                for prof in profiles.iter().take(4) {
                    let pdir = user_data_dir.join(prof);
                    for f in CHROMIUM_FILES {
                        if total_files >= MAX_CHROMIUM_PROBE_ENTRIES {
                            trunc = true;
                            break;
                        }
                        let rem = (MAX_CHROMIUM_PROBE_ENTRIES - total_files).min(80);
                        let p = probe_path(&pdir.join(f), CACHE_DIR_EXCLUDES, rem);
                        if p.exists {
                            total_files = total_files.saturating_add(p.files);
                            total_bytes = total_bytes.saturating_add(p.bytes);
                            trunc |= p.truncated;
                        }
                    }
                    if total_files >= MAX_CHROMIUM_PROBE_ENTRIES {
                        break;
                    }
                }
                let badge = if total_files > 0 {
                    QuickProbe {
                        exists: true,
                        files: total_files,
                        bytes: total_bytes,
                        truncated: trunc,
                    }
                    .format_badge_lang(lang)
                } else {
                    tr(lang, K::BadgeFound).into()
                };
                (badge, true, CellTone::Green, total_bytes)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::GeckoBrowser { root_dir, .. } => {
            if root_dir.exists() {
                let p = probe_path(root_dir, CACHE_DIR_EXCLUDES, 250);
                let badge = if p.files > 0 {
                    p.format_badge_lang(lang)
                } else {
                    tr(lang, K::BadgeFound).into()
                };
                (badge, true, CellTone::Green, p.bytes)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::SteamConfig => {
            if let Some(steam) = find_steam_dir() {
                let bytes = probe_path(&steam.join("config"), CACHE_DIR_EXCLUDES, 120).bytes
                    + probe_path(&steam.join("userdata"), CACHE_DIR_EXCLUDES, 120).bytes;
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green, bytes)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::AppsList | ItemStrategy::StoreApps => {
            (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0)
        }
        ItemStrategy::EnvVars => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
        ItemStrategy::HostsFile => {
            let p = hosts_file_path();
            if let Ok(text) = fs::read_to_string(&p) {
                let custom = text
                    .lines()
                    .filter(|l| {
                        let t = l.trim();
                        !t.is_empty() && !t.starts_with('#')
                    })
                    .count();
                (
                    fmt_custom_entries(lang, custom),
                    true,
                    CellTone::Text,
                    text.len() as u64,
                )
            } else {
                (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0)
            }
        }
        ItemStrategy::RegistrySetup => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
        ItemStrategy::UserFonts => {
            let dir = appdata_local()
                .join("Microsoft")
                .join("Windows")
                .join("Fonts");
            let p = probe_path(&dir, &[], 500);
            if p.exists && p.files > 0 {
                (p.format_badge_lang(lang), true, CellTone::Green, p.bytes)
            } else {
                (tr(lang, K::BadgeNone).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::ScheduledTasks => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
        ItemStrategy::SystemRef => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
        ItemStrategy::WiFiProfiles => {
            if !list_wifi_ssids().is_empty() {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green, 0)
            } else {
                (tr(lang, K::BadgeNoneWifi).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::NetworkRef => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
        ItemStrategy::CodeEditor { user_dir, .. } => {
            if user_dir.exists() {
                let bytes: u64 = ["settings.json", "keybindings.json", "snippets", "profiles"]
                    .iter()
                    .map(|sub| probe_path(&user_dir.join(sub), CACHE_DIR_EXCLUDES, 150).bytes)
                    .sum();
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green, bytes)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::TerminalAndPs => {
            let pairs = terminal_ps_pairs();
            let mut found = false;
            let mut bytes = 0u64;
            for (_, p) in pairs {
                if p.exists() {
                    found = true;
                    if let Ok(m) = fs::metadata(&p) {
                        bytes = bytes.saturating_add(m.len());
                    }
                }
            }
            if found {
                (tr(lang, K::BadgeFound).into(), true, CellTone::Green, bytes)
            } else {
                (tr(lang, K::BadgeNotFound).into(), false, CellTone::Muted, 0)
            }
        }
        ItemStrategy::ActivationInfo => (tr(lang, K::BadgeReady).into(), true, CellTone::Green, 0),
    }
}
