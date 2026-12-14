use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::fs_ops::{
    format_bytes, inspect_dir_trace_lang, is_reparse_point, normalize_rel_key, probe_path,
    TraceDecision, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{fmt_ext_label, fmt_folder_label, tr, Lang, K};
use crate::theme::CellTone;
use crate::win::{appdata_local, has_choco, has_scoop, has_winget, remap_user_path};

use super::browsers::{chromium_profile_display_label, detect_chromium_profiles, CHROMIUM_FILES};
use super::dev::{find_steam_dir, terminal_ps_pairs};
use super::system::list_wifi_ssids;
#[cfg(test)]
use super::SubItemChoice;
use super::{BackupItem, ItemStrategy, ManifestEntry, ProbedItem, TreeNode};

pub(super) fn subkey_allowed(subkeys: Option<&HashSet<String>>, key: &str) -> bool {
    subkeys.is_none_or(|set| set.contains(key))
}

pub(super) fn entry_name_set(subkeys: Option<&HashSet<String>>) -> Option<HashSet<String>> {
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
    dirs.truncate(200);
    files.truncate(200);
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
                    label: chromium_profile_display_label(user_data_dir, &prof, lang),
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
        ItemStrategy::GeckoBrowser { root_dir, .. } => {
            probe_dir_tree_nodes_lang(root_dir, CACHE_DIR_EXCLUDES, true, "", 1, lang)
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
    let all_fs_entries = nodes
        .iter()
        .all(|n| n.key.starts_with("entry::") && n.rel_path.is_some());
    let mut out = HashSet::new();
    if all_fs_entries {
        // Use exclusion keys for filesystem folder trees so truncated entries (201+) are never dropped.
        for node in nodes {
            if !node.checked {
                if let Some(rp) = &node.rel_path {
                    out.insert(format!("exclude::{rp}"));
                }
            } else {
                collect_unchecked_rel_exclusions(node, &mut out);
            }
        }
        return Some(out);
    }
    for node in nodes {
        if node.checked {
            out.insert(node.key.clone());
            collect_unchecked_rel_exclusions(node, &mut out);
        }
    }
    if nodes.iter().any(|n| n.key.starts_with("part::")) {
        out.insert("__chromium_parts_active".to_string());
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
        ItemStrategy::GeckoBrowser { .. }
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
    if matches!(entry.id.as_str(), "apps_list" | "env_vars" | "hosts") {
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
    if !snap_item_dir.exists() || matches!(entry.id.as_str(), "apps_list" | "env_vars" | "hosts") {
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

/// Level-1 metadata preview nodes for entries inside an encrypted snapshot before decryption.
pub fn probe_encrypted_manifest_preview_lang(
    entry: &ManifestEntry,
    snap_username: &str,
    lang: Lang,
) -> Vec<TreeNode> {
    let dest_hint = entry
        .original_path
        .as_deref()
        .map(|o| {
            remap_user_path(Path::new(o), snap_username)
                .display()
                .to_string()
        })
        .or_else(|| entry.target_name.clone())
        .unwrap_or_else(|| entry.category.clone());
    let mut out = vec![
        TreeNode::leaf(
            "preview::subdir",
            tr(lang, K::PreviewArchiveFolder),
            &entry.subdir,
            1,
        ),
        TreeNode::leaf(
            "preview::target",
            tr(lang, K::PreviewTargetPath),
            dest_hint,
            1,
        ),
    ];
    if !entry.restore_note.trim().is_empty() {
        out.push(TreeNode::leaf(
            "preview::action",
            tr(lang, K::PreviewRestoreAction),
            &entry.restore_note,
            1,
        ));
    }
    out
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
