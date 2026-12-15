//! Tree state helpers, tri-state checkboxes, search filtering, and GPUI virtualized row rebuilding.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::select::SearchableVec;
use gpui_kit::component::IndexPath;
use gpui_kit::gpui::{App, Context, SharedString, Window};

use crate::discovery::{clean_root_input, SnapshotInfo};
use crate::i18n::{
    builtin_item_texts, fmt_adv_sync_summary, fmt_backup_summary_with_size, fmt_restore_summary,
    fmt_scope_level, fmt_scope_partial, fmt_scope_partial_subitems, fmt_scope_selected,
    fmt_scope_subitems, fmt_snapshot_meta, tr, Lang, K,
};
use crate::runner::{
    normalize_backup_target_root, spawn_backup_scan_worker, spawn_snapshots_worker,
};
use crate::targets::{
    expand_tree_node_children_lang, has_restore_subitems, probe_dir_tree_nodes_lang,
    probe_encrypted_manifest_preview_lang, probe_item_children_lang, probe_restore_children_lang,
    ProbedItem, TreeNode,
};
use crate::theme::CellTone;
use crate::win::{appdata_local, appdata_roaming};

use super::state::{
    BackupData, BackupFilter, BackupSelectMode, RestoreData, RestoreSelectMode, RowKind,
    RustRestoreApp, SelectOption, VisibleRow,
};

pub fn apply_excluded_subkeys(nodes: &mut [TreeNode], excluded: &HashSet<String>) {
    for n in nodes {
        if excluded.contains(&n.key) {
            set_subtree_checked(n, false);
        } else if !n.children.is_empty() {
            apply_excluded_subkeys(&mut n.children, excluded);
        }
    }
}

pub fn backup_item_matches_filter(
    filter: BackupFilter,
    hide_missing: bool,
    found: bool,
    checked: bool,
    category: &str,
) -> bool {
    if hide_missing && !found {
        return false;
    }
    match filter {
        BackupFilter::All => true,
        BackupFilter::Found => found,
        BackupFilter::Selected => checked,
        BackupFilter::Browsers => category == "Browsers",
        BackupFilter::Dev => category == "Dev",
        BackupFilter::System => category == "System" || category == "Network",
        BackupFilter::Extra => !matches!(category, "Browsers" | "Dev" | "System" | "Network"),
    }
}

pub fn node_at<'a>(nodes: &'a [TreeNode], path: &[usize]) -> Option<&'a TreeNode> {
    let (&first, rest) = path.split_first()?;
    let mut cur = nodes.get(first)?;
    for &idx in rest {
        cur = cur.children.get(idx)?;
    }
    Some(cur)
}

pub fn node_at_mut<'a>(nodes: &'a mut [TreeNode], path: &[usize]) -> Option<&'a mut TreeNode> {
    let (&first, rest) = path.split_first()?;
    let mut cur = nodes.get_mut(first)?;
    for &idx in rest {
        cur = cur.children.get_mut(idx)?;
    }
    Some(cur)
}

pub fn set_subtree_checked(node: &mut TreeNode, checked: bool) {
    node.checked = checked;
    for ch in &mut node.children {
        set_subtree_checked(ch, checked);
    }
}

pub fn has_unchecked_descendant(node: &TreeNode) -> bool {
    !node.checked || node.children.iter().any(has_unchecked_descendant)
}

/// Compute 3-state checkbox status: `1` = unchecked, `2` = checked, `3` = indeterminate `[-]`.
pub fn compute_node_check_state(node: &TreeNode) -> u32 {
    if !node.checked {
        return 1;
    }
    if node.children_loaded && !node.children.is_empty() && has_unchecked_descendant(node) {
        return 3;
    }
    2
}

/// Compute parent row 3-state checkbox status: `1` = unchecked, `2` = checked, `3` = indeterminate.
pub fn compute_parent_check_state(root_checked: bool, roots: Option<&[TreeNode]>) -> u32 {
    if !root_checked {
        return 1;
    }
    if let Some(list) = roots {
        if !list.is_empty()
            && list
                .iter()
                .any(|c| !c.checked || has_unchecked_descendant(c))
        {
            return 3;
        }
    }
    2
}

pub fn node_scope_note_lang(node: &TreeNode, lang: Lang) -> (String, CellTone) {
    let base = fmt_scope_level(lang, node.depth + 1);
    if !node.children_loaded || node.children.is_empty() {
        return (base, CellTone::Muted);
    }
    let picked = node.children.iter().filter(|c| c.checked).count();
    let total = node.children.len();
    let deep_partial = node
        .children
        .iter()
        .any(|c| c.checked && has_unchecked_descendant(c));
    if picked == 0 || (picked == total && !deep_partial) {
        (base, CellTone::Muted)
    } else if picked < total {
        (
            fmt_scope_selected(lang, picked, total, &base),
            CellTone::Amber,
        )
    } else {
        (fmt_scope_partial(lang, &base), CellTone::Amber)
    }
}

pub fn summarize_tree_scope_lang(
    base_note: &str,
    base_tone: CellTone,
    nodes: &[TreeNode],
    lang: Lang,
) -> (String, CellTone) {
    if nodes.is_empty() {
        return (base_note.to_string(), base_tone);
    }
    let picked = nodes.iter().filter(|c| c.checked).count();
    let total = nodes.len();
    let any_partial_child = nodes
        .iter()
        .any(|c| c.checked && has_unchecked_descendant(c));
    if (picked == total && !any_partial_child) || picked == 0 {
        (base_note.to_string(), base_tone)
    } else if picked < total {
        (
            fmt_scope_subitems(lang, picked, total, base_note),
            CellTone::Amber,
        )
    } else {
        (fmt_scope_partial_subitems(lang, base_note), CellTone::Amber)
    }
}

pub fn collapse_tree_nodes(nodes: &mut [TreeNode]) {
    for n in nodes {
        n.expanded = false;
        collapse_tree_nodes(&mut n.children);
    }
}

pub fn has_collapsed_expandable<'a>(
    expandable: &[bool],
    ids: impl Iterator<Item = &'a str>,
    expanded: &HashSet<String>,
) -> bool {
    expandable
        .iter()
        .zip(ids)
        .any(|(&can_exp, id)| can_exp && !expanded.contains(id))
}

pub fn matches_search(query: &str, fields: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    fields
        .iter()
        .any(|f| f.to_ascii_lowercase().contains(query))
}

pub fn node_matches_search(nodes: &[TreeNode], query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    nodes.iter().any(|n| {
        matches_search(query, &[&n.label, &n.key]) || node_matches_search(&n.children, query)
    })
}

pub fn appdata_tree_key(ap: &crate::runner::AppDataChoice) -> String {
    if ap.scope_roaming {
        format!("appdata::R::{}", ap.folder)
    } else {
        format!("appdata::L::{}", ap.folder)
    }
}

pub fn custom_tree_key(path: &std::path::Path) -> String {
    format!("custom::{}", path.to_string_lossy().to_ascii_lowercase())
}

fn appdata_source_dir(ap: &crate::runner::AppDataChoice) -> PathBuf {
    if ap.scope_roaming {
        appdata_roaming().join(&ap.folder)
    } else {
        appdata_local().join(&ap.folder)
    }
}

fn push_subtree_rows(
    out: &mut Vec<VisibleRow>,
    kind: RowKind,
    prefix: &mut Vec<usize>,
    nodes: &[TreeNode],
    parent_category: &str,
    parent_cat_id: &str,
    lang: Lang,
) {
    for (idx, n) in nodes.iter().enumerate() {
        prefix.push(idx);
        let state = compute_node_check_state(n);
        let (scope, col3_tone) = node_scope_note_lang(n, lang);
        out.push(VisibleRow {
            kind,
            path: prefix.clone(),
            depth: n.depth,
            expandable: n.expandable,
            expanded: n.expanded,
            checked: state != 1,
            indeterminate: state == 3,
            label: SharedString::from(n.label.clone()),
            category: SharedString::from(parent_category.to_string()),
            category_id: SharedString::from(parent_cat_id.to_string()),
            status: SharedString::from(n.detail.clone()),
            status_tone: n.detail_tone,
            details: SharedString::from(scope),
            details_tone: col3_tone,
        });
        if n.expanded && !n.children.is_empty() {
            push_subtree_rows(
                out,
                kind,
                prefix,
                &n.children,
                parent_category,
                parent_cat_id,
                lang,
            );
        }
        prefix.pop();
    }
}

impl RustRestoreApp {
    pub fn trigger_backup_scan(&mut self) {
        if !self.busy {
            self.status_text = tr(self.lang, K::StatusScanningTargets).to_string();
        }
        spawn_backup_scan_worker(0, self.tx.clone(), self.lang);
    }

    pub fn apply_backup_scan_ready(
        &mut self,
        probed: Vec<ProbedItem>,
        expandable: Vec<bool>,
        cx: &App,
    ) {
        let old_checks: HashMap<String, bool> = self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
            .map(|(p, chk)| (p.item.id.clone(), chk))
            .collect();
        let initial_saved = old_checks
            .is_empty()
            .then(|| self.backup.pending_builtin_ids.take())
            .flatten();
        self.backup.checked =
            resolve_initial_backup_checked(&probed, &old_checks, initial_saved.as_deref());
        self.backup.probed = probed;
        self.backup.expandable = expandable;
        let valid_ids: HashSet<&str> = self
            .backup
            .probed
            .iter()
            .map(|p| p.item.id.as_str())
            .collect();
        self.backup
            .expanded
            .retain(|id| valid_ids.contains(id.as_str()));
        self.backup
            .tree
            .retain(|id, _| valid_ids.contains(id.as_str()));

        self.rebuild_backup_tree(cx);
        if !self.busy {
            self.status_text = tr(self.lang, K::Ready).to_string();
        }
    }

    pub fn rebuild_backup_tree(&mut self, cx: &App) {
        let lang = self.lang;
        let query = self.bk_search_query(cx);
        self.backup.rows.clear();

        // 1. Built-in items
        for (item_idx, p) in self.backup.probed.iter().enumerate() {
            let (short, cat, base_note) = if let Some(t) = builtin_item_texts(lang, &p.item.id) {
                (
                    t.short_name.to_string(),
                    t.category.to_string(),
                    t.restore_note.to_string(),
                )
            } else {
                let d = &p.item.display;
                (
                    d.split_once('|')
                        .map_or(d.as_str(), |(_, r)| r.trim())
                        .to_string(),
                    p.item.category.clone(),
                    p.item.restore_note.clone(),
                )
            };
            let is_checked = self.backup.checked[item_idx];
            if !backup_item_matches_filter(
                self.backup.filter,
                self.backup.hide_missing,
                p.found,
                is_checked,
                &p.item.category,
            ) {
                continue;
            }
            let tree_match = self
                .backup
                .tree
                .get(&p.item.id)
                .is_some_and(|n| node_matches_search(n, &query));
            if !matches_search(
                &query,
                &[&p.item.id, &short, &cat, &p.status_badge, &base_note],
            ) && !tree_match
            {
                continue;
            }

            let expandable = self.backup.expandable[item_idx];
            let is_exp = expandable && self.backup.expanded.contains(&p.item.id);
            let base_tone = if p.item.needs_admin_restore {
                CellTone::Amber
            } else {
                CellTone::Muted
            };
            let (scope, col3_tone) = self
                .backup
                .tree
                .get(&p.item.id)
                .map(|s| summarize_tree_scope_lang(&base_note, base_tone, s, lang))
                .unwrap_or((base_note, base_tone));

            let st = compute_parent_check_state(
                is_checked,
                self.backup.tree.get(&p.item.id).map(|v| v.as_slice()),
            );
            self.backup.rows.push(VisibleRow {
                kind: RowKind::BuiltIn(item_idx),
                path: Vec::new(),
                depth: 0,
                expandable,
                expanded: is_exp,
                checked: st != 1,
                indeterminate: st == 3,
                label: SharedString::from(short),
                category: SharedString::from(cat.clone()),
                category_id: SharedString::from(p.item.category.clone()),
                status: SharedString::from(p.status_badge.clone()),
                status_tone: p.badge_tone,
                details: SharedString::from(scope),
                details_tone: col3_tone,
            });
            if is_exp {
                if let Some(roots) = self.backup.tree.get(&p.item.id) {
                    let mut prefix = Vec::new();
                    push_subtree_rows(
                        &mut self.backup.rows,
                        RowKind::BuiltIn(item_idx),
                        &mut prefix,
                        roots,
                        &cat,
                        &p.item.category,
                        lang,
                    );
                }
            }
        }

        let show_extra_buckets = matches!(
            self.backup.filter,
            BackupFilter::All | BackupFilter::Found | BackupFilter::Selected | BackupFilter::Extra
        );
        // 2. Checked AppData folders
        for (ap_idx, ap) in self.backup.appdata.iter().enumerate() {
            if !show_extra_buckets || !ap.checked {
                continue;
            }
            let label = ap.label();
            let key = appdata_tree_key(ap);
            let tree_match = self
                .backup
                .appdata_tree
                .get(&key)
                .is_some_and(|n| node_matches_search(n, &query));
            if !matches_search(&query, &[&label, "appdata", &ap.badge]) && !tree_match {
                continue;
            }
            let src_dir = appdata_source_dir(ap);
            let expandable = src_dir.is_dir();
            let is_exp = expandable && self.backup.appdata_expanded.contains(&key);
            let base_note = tr(
                lang,
                if ap.scope_roaming {
                    K::ActionCopyAppDataRoaming
                } else {
                    K::ActionCopyAppDataLocal
                },
            );
            let (scope, col3_tone) = self
                .backup
                .appdata_tree
                .get(&key)
                .map(|s| summarize_tree_scope_lang(base_note, CellTone::Muted, s, lang))
                .unwrap_or_else(|| (base_note.to_string(), CellTone::Muted));
            let cat_str = tr(lang, K::CatAppData);
            let st = compute_parent_check_state(
                ap.checked,
                self.backup.appdata_tree.get(&key).map(|v| v.as_slice()),
            );
            self.backup.rows.push(VisibleRow {
                kind: RowKind::AppData(ap_idx),
                path: Vec::new(),
                depth: 0,
                expandable,
                expanded: is_exp,
                checked: st != 1,
                indeterminate: st == 3,
                label: SharedString::from(label),
                category: SharedString::from(cat_str),
                category_id: "AppData".into(),
                status: SharedString::from(ap.badge.clone()),
                status_tone: CellTone::Green,
                details: SharedString::from(scope),
                details_tone: col3_tone,
            });
            if is_exp {
                if let Some(roots) = self.backup.appdata_tree.get(&key) {
                    let mut prefix = Vec::new();
                    push_subtree_rows(
                        &mut self.backup.rows,
                        RowKind::AppData(ap_idx),
                        &mut prefix,
                        roots,
                        cat_str,
                        "AppData",
                        lang,
                    );
                }
            }
        }

        // 3. Custom folders/files
        for (cu_idx, cu) in self.backup.custom.iter().enumerate() {
            if !show_extra_buckets || !cu.checked {
                continue;
            }
            let disp = cu.path.to_string_lossy().to_string();
            let key = custom_tree_key(&cu.path);
            let tree_match = self
                .backup
                .custom_tree
                .get(&key)
                .is_some_and(|n| node_matches_search(n, &query));
            if !matches_search(&query, &[&disp, "custom", &cu.badge]) && !tree_match {
                continue;
            }
            let expandable = cu.path.is_dir();
            let is_exp = expandable && self.backup.custom_expanded.contains(&key);
            let base_note = disp.clone();
            let (scope, col3_tone) = self
                .backup
                .custom_tree
                .get(&key)
                .map(|s| summarize_tree_scope_lang(&base_note, CellTone::Muted, s, lang))
                .unwrap_or((base_note, CellTone::Muted));
            let cat_str = tr(lang, K::CatCustom);
            let st = compute_parent_check_state(
                cu.checked,
                self.backup.custom_tree.get(&key).map(|v| v.as_slice()),
            );
            self.backup.rows.push(VisibleRow {
                kind: RowKind::Custom(cu_idx),
                path: Vec::new(),
                depth: 0,
                expandable,
                expanded: is_exp,
                checked: st != 1,
                indeterminate: st == 3,
                label: SharedString::from(disp),
                category: SharedString::from(cat_str),
                category_id: "Custom".into(),
                status: SharedString::from(cu.badge.clone()),
                status_tone: CellTone::Green,
                details: SharedString::from(scope),
                details_tone: col3_tone,
            });
            if is_exp {
                if let Some(roots) = self.backup.custom_tree.get(&key) {
                    let mut prefix = Vec::new();
                    push_subtree_rows(
                        &mut self.backup.rows,
                        RowKind::Custom(cu_idx),
                        &mut prefix,
                        roots,
                        cat_str,
                        "Custom",
                        lang,
                    );
                }
            }
        }

        self.refresh_backup_summary();
    }

    pub fn ensure_backup_subitems(&mut self, kind: RowKind) -> bool {
        match kind {
            RowKind::BuiltIn(item_idx) => {
                let Some(p) = self.backup.probed.get(item_idx) else {
                    return false;
                };
                if !self
                    .backup
                    .expandable
                    .get(item_idx)
                    .copied()
                    .unwrap_or(false)
                {
                    return false;
                }
                let id = p.item.id.clone();
                if !self.backup.tree.contains_key(&id) {
                    let parent_chk = self.backup.checked[item_idx];
                    let mut list = probe_item_children_lang(&p.item, self.lang);
                    for c in &mut list {
                        set_subtree_checked(c, parent_chk);
                    }
                    if let Some(excl) = self.backup.pending_excluded_subkeys.remove(&id) {
                        let set: HashSet<String> = excl.into_iter().collect();
                        apply_excluded_subkeys(&mut list, &set);
                    }
                    if list.is_empty() {
                        self.backup.expandable[item_idx] = false;
                        return false;
                    }
                    self.backup.tree.insert(id, list);
                }
                true
            }
            RowKind::AppData(ap_idx) => {
                let Some(ap) = self.backup.appdata.get(ap_idx) else {
                    return false;
                };
                let src = appdata_source_dir(ap);
                if !src.is_dir() {
                    return false;
                }
                let key = appdata_tree_key(ap);
                if !self.backup.appdata_tree.contains_key(&key) {
                    let mut list = probe_dir_tree_nodes_lang(&src, &[], true, "", 1, self.lang);
                    for c in &mut list {
                        set_subtree_checked(c, ap.checked);
                    }
                    if let Some(excl) = self.backup.pending_excluded_subkeys.remove(&key) {
                        let set: HashSet<String> = excl.into_iter().collect();
                        apply_excluded_subkeys(&mut list, &set);
                    }
                    if list.is_empty() {
                        return false;
                    }
                    self.backup.appdata_tree.insert(key, list);
                }
                true
            }
            RowKind::Custom(cu_idx) => {
                let Some(cu) = self.backup.custom.get(cu_idx) else {
                    return false;
                };
                if !cu.path.is_dir() {
                    return false;
                }
                let key = custom_tree_key(&cu.path);
                if !self.backup.custom_tree.contains_key(&key) {
                    let mut list =
                        probe_dir_tree_nodes_lang(&cu.path, &[], false, "", 1, self.lang);
                    for c in &mut list {
                        set_subtree_checked(c, cu.checked);
                    }
                    if let Some(excl) = self.backup.pending_excluded_subkeys.remove(&key) {
                        let set: HashSet<String> = excl.into_iter().collect();
                        apply_excluded_subkeys(&mut list, &set);
                    }
                    if list.is_empty() {
                        return false;
                    }
                    self.backup.custom_tree.insert(key, list);
                }
                true
            }
        }
    }

    pub fn toggle_backup_expand(&mut self, row_idx: usize, cx: &App) -> bool {
        let Some(row) = self.backup.rows.get(row_idx).cloned() else {
            return false;
        };
        if !self.ensure_backup_subitems(row.kind) {
            return false;
        }
        let lang = self.lang;
        let toggled = if row.path.is_empty() {
            match row.kind {
                RowKind::BuiltIn(item_idx) => {
                    let id = self.backup.probed[item_idx].item.id.clone();
                    if self.backup.expanded.contains(&id) {
                        self.backup.expanded.remove(&id);
                    } else {
                        self.backup.expanded.insert(id);
                    }
                    true
                }
                RowKind::AppData(ap_idx) => {
                    let k = appdata_tree_key(&self.backup.appdata[ap_idx]);
                    if self.backup.appdata_expanded.contains(&k) {
                        self.backup.appdata_expanded.remove(&k);
                    } else {
                        self.backup.appdata_expanded.insert(k);
                    }
                    true
                }
                RowKind::Custom(cu_idx) => {
                    let k = custom_tree_key(&self.backup.custom[cu_idx].path);
                    if self.backup.custom_expanded.contains(&k) {
                        self.backup.custom_expanded.remove(&k);
                    } else {
                        self.backup.custom_expanded.insert(k);
                    }
                    true
                }
            }
        } else {
            let tree = match row.kind {
                RowKind::BuiltIn(item_idx) => {
                    let id = self.backup.probed[item_idx].item.id.clone();
                    self.backup.tree.get_mut(&id)
                }
                RowKind::AppData(ap_idx) => {
                    let k = appdata_tree_key(&self.backup.appdata[ap_idx]);
                    self.backup.appdata_tree.get_mut(&k)
                }
                RowKind::Custom(cu_idx) => {
                    let k = custom_tree_key(&self.backup.custom[cu_idx].path);
                    self.backup.custom_tree.get_mut(&k)
                }
            };
            let Some(roots) = tree else {
                return false;
            };
            let Some(target) = node_at_mut(roots, &row.path) else {
                return false;
            };
            if !target.expandable {
                return false;
            }
            if target.expanded {
                target.expanded = false;
            } else {
                if !target.children_loaded && !expand_tree_node_children_lang(target, lang) {
                    return false;
                }
                target.expanded = true;
            }
            true
        };
        if toggled {
            self.rebuild_backup_tree(cx);
        }
        toggled
    }

    pub fn toggle_all_backup_expand(&mut self, cx: &App) {
        let should_expand = has_collapsed_expandable(
            &self.backup.expandable,
            self.backup.probed.iter().map(|p| p.item.id.as_str()),
            &self.backup.expanded,
        );
        if should_expand {
            for idx in 0..self.backup.probed.len() {
                if self.backup.expandable[idx] {
                    let id = self.backup.probed[idx].item.id.clone();
                    if self.ensure_backup_subitems(RowKind::BuiltIn(idx)) {
                        self.backup.expanded.insert(id);
                    }
                }
            }
            for ap_idx in 0..self.backup.appdata.len() {
                if self.backup.appdata[ap_idx].checked {
                    let k = appdata_tree_key(&self.backup.appdata[ap_idx]);
                    if self.ensure_backup_subitems(RowKind::AppData(ap_idx)) {
                        self.backup.appdata_expanded.insert(k);
                    }
                }
            }
            for cu_idx in 0..self.backup.custom.len() {
                if self.backup.custom[cu_idx].checked {
                    let k = custom_tree_key(&self.backup.custom[cu_idx].path);
                    if self.ensure_backup_subitems(RowKind::Custom(cu_idx)) {
                        self.backup.custom_expanded.insert(k);
                    }
                }
            }
        } else {
            self.backup.expanded.clear();
            self.backup.appdata_expanded.clear();
            self.backup.custom_expanded.clear();
            for roots in self
                .backup
                .tree
                .values_mut()
                .chain(self.backup.appdata_tree.values_mut())
                .chain(self.backup.custom_tree.values_mut())
            {
                collapse_tree_nodes(roots);
            }
        }
        self.rebuild_backup_tree(cx);
    }

    pub fn set_all_backup_checks(&mut self, mode: BackupSelectMode, cx: &App) {
        apply_backup_select_mode(&mut self.backup, mode);
        self.rebuild_backup_tree(cx);
    }

    pub fn active_backup_select_mode(&self) -> Option<BackupSelectMode> {
        detect_backup_select_mode(&self.backup)
    }

    pub fn on_backup_row_checked(&mut self, row_idx: usize, checked: bool, cx: &App) {
        let Some(row) = self.backup.rows.get(row_idx).cloned() else {
            return;
        };
        match row.kind {
            RowKind::BuiltIn(idx) => {
                let Some(p) = self.backup.probed.get(idx) else {
                    return;
                };
                let id = p.item.id.clone();
                if row.path.is_empty() {
                    self.backup.checked[idx] = checked;
                    if let Some(roots) = self.backup.tree.get_mut(&id) {
                        for r in roots.iter_mut() {
                            set_subtree_checked(r, checked);
                        }
                    }
                } else if let Some(roots) = self.backup.tree.get_mut(&id) {
                    if let Some(target) = node_at_mut(roots, &row.path) {
                        set_subtree_checked(target, checked);
                    }
                    propagate_ancestor_check(roots, &row.path, &mut self.backup.checked[idx]);
                }
            }
            RowKind::AppData(ap_idx) => {
                let Some(ap) = self.backup.appdata.get_mut(ap_idx) else {
                    return;
                };
                let key = appdata_tree_key(ap);
                if row.path.is_empty() {
                    ap.checked = checked;
                    if let Some(roots) = self.backup.appdata_tree.get_mut(&key) {
                        for r in roots.iter_mut() {
                            set_subtree_checked(r, checked);
                        }
                    }
                } else if let Some(roots) = self.backup.appdata_tree.get_mut(&key) {
                    if let Some(target) = node_at_mut(roots, &row.path) {
                        set_subtree_checked(target, checked);
                    }
                    propagate_ancestor_check(roots, &row.path, &mut ap.checked);
                }
            }
            RowKind::Custom(cu_idx) => {
                let Some(cu) = self.backup.custom.get_mut(cu_idx) else {
                    return;
                };
                let key = custom_tree_key(&cu.path);
                if row.path.is_empty() {
                    cu.checked = checked;
                    if let Some(roots) = self.backup.custom_tree.get_mut(&key) {
                        for r in roots.iter_mut() {
                            set_subtree_checked(r, checked);
                        }
                    }
                } else if let Some(roots) = self.backup.custom_tree.get_mut(&key) {
                    if let Some(target) = node_at_mut(roots, &row.path) {
                        set_subtree_checked(target, checked);
                    }
                    propagate_ancestor_check(roots, &row.path, &mut cu.checked);
                }
            }
        }
        self.rebuild_backup_tree(cx);
    }

    pub fn refresh_backup_summary(&mut self) {
        let builtin_count = self.backup.checked.iter().filter(|&&b| b).count();
        let appdata_count = self.backup.appdata.iter().filter(|c| c.checked).count();
        let custom_count = self.backup.custom.iter().filter(|c| c.checked).count();
        let total = builtin_count + appdata_count + custom_count;
        self.bk_selected_count = total;

        let builtin_bytes: u64 = self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
            .filter_map(|(p, chk)| chk.then_some(p.est_bytes))
            .sum();
        let appdata_bytes: u64 = self
            .backup
            .appdata
            .iter()
            .filter_map(|c| c.checked.then_some(c.bytes))
            .sum();
        let custom_bytes: u64 = self
            .backup
            .custom
            .iter()
            .filter_map(|c| c.checked.then_some(c.bytes))
            .sum();
        let est_bytes = builtin_bytes
            .saturating_add(appdata_bytes)
            .saturating_add(custom_bytes);
        let lang = self.lang;

        let mode_lbl = tr(
            lang,
            if self.adv.incremental && !self.adv.encrypt_enabled {
                K::ModeLabelInc
            } else if self.adv.incremental && self.adv.encrypt_enabled {
                K::ModeLabelEncInc
            } else if self.adv.encrypt_enabled {
                K::ModeLabelEncSnap
            } else {
                K::ModeLabelSnap
            },
        );
        self.bk_summary_text =
            fmt_backup_summary_with_size(lang, total, est_bytes, self.cached_root_free, mode_lbl);
        self.bk_sync_summary =
            fmt_adv_sync_summary(lang, builtin_count, appdata_count, custom_count);
    }

    pub fn repopulate_snapshot_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let items: Vec<SelectOption> = if self.restore.snapshots.is_empty() {
            vec![SelectOption::new(tr(lang, K::NoSnapshotsFound), 0)]
        } else {
            self.restore
                .snapshots
                .iter()
                .enumerate()
                .map(|(i, s)| SelectOption::new(s.combo_label_lang(lang), i))
                .collect()
        };
        let active = self
            .restore
            .active
            .min(self.restore.snapshots.len().saturating_sub(1));
        self.restore.active = active;
        self.select_rs_snap.update(cx, |sel, cx| {
            sel.set_items(SearchableVec::new(items), window, cx);
            sel.set_selected_index(Some(IndexPath::new(active)), window, cx);
        });
    }

    pub fn trigger_snapshots_refresh(&mut self, cx: &App) {
        let root = normalize_backup_target_root(clean_root_input(&self.root_input_text(cx)));
        if !self.busy {
            self.status_text = tr(self.lang, K::StatusLoadingSnapshots).to_string();
        }
        spawn_snapshots_worker(0, self.tx.clone(), root);
    }

    pub fn apply_snapshots_ready(
        &mut self,
        root: PathBuf,
        snaps: Vec<SnapshotInfo>,
        free_bytes: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = normalize_backup_target_root(clean_root_input(&self.root_input_text(cx)));
        if current != root {
            return;
        }
        self.cached_root_free = free_bytes;
        self.restore.last_root = root.to_string_lossy().to_string();
        self.restore.snapshots = snaps;
        self.repopulate_snapshot_select(window, cx);
        self.load_active_snapshot_rows(cx);
        self.refresh_backup_summary();
        if !self.busy {
            self.status_text = tr(self.lang, K::Ready).to_string();
        }
    }

    pub fn load_active_snapshot_rows(&mut self, cx: &App) {
        self.restore.checked.clear();
        self.restore.expandable.clear();
        self.restore.expanded.clear();
        self.restore.tree.clear();
        self.restore.package_keys.clear();

        if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
            self.restore.package_keys = snap.default_package_keys();
            for entry in &snap.manifest.items {
                self.restore.checked.push(entry.restorable);
                self.restore.expandable.push(
                    snap.encrypted
                        || has_restore_subitems(
                            entry,
                            &snap.snapshot_dir.join(&entry.subdir),
                            false,
                        ),
                );
            }
        }
        self.rebuild_restore_tree(cx);
    }

    pub fn rebuild_restore_tree(&mut self, cx: &App) {
        let lang = self.lang;
        let query = self.rs_search_query(cx);
        self.restore.rows.clear();

        if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
            for (entry_idx, entry) in snap.manifest.items.iter().enumerate() {
                let (short_name, cat, action, base_notes, col2_tone, base_col3_tone) =
                    snap.format_restore_row_lang(entry, lang);
                let tree_match = self
                    .restore
                    .tree
                    .get(&entry.id)
                    .is_some_and(|n| node_matches_search(n, &query));
                if !matches_search(
                    &query,
                    &[&entry.id, &short_name, &cat, &action, &base_notes],
                ) && !tree_match
                {
                    continue;
                }
                let expandable = self.restore.expandable[entry_idx];
                let is_exp = expandable && self.restore.expanded.contains(&entry.id);
                let (notes, col3_tone) = self
                    .restore
                    .tree
                    .get(&entry.id)
                    .map(|s| summarize_tree_scope_lang(&base_notes, base_col3_tone, s, lang))
                    .unwrap_or((base_notes, base_col3_tone));

                let chk = self
                    .restore
                    .checked
                    .get(entry_idx)
                    .copied()
                    .unwrap_or(false);
                let st = compute_parent_check_state(
                    chk,
                    self.restore.tree.get(&entry.id).map(|v| v.as_slice()),
                );
                self.restore.rows.push(VisibleRow {
                    kind: RowKind::BuiltIn(entry_idx),
                    path: Vec::new(),
                    depth: 0,
                    expandable,
                    expanded: is_exp,
                    checked: st != 1,
                    indeterminate: st == 3,
                    label: SharedString::from(short_name),
                    category: SharedString::from(cat.clone()),
                    category_id: SharedString::from(entry.category.clone()),
                    status: SharedString::from(action),
                    status_tone: col2_tone,
                    details: SharedString::from(notes),
                    details_tone: col3_tone,
                });
                if is_exp {
                    if let Some(roots) = self.restore.tree.get(&entry.id) {
                        let mut prefix = Vec::new();
                        push_subtree_rows(
                            &mut self.restore.rows,
                            RowKind::BuiltIn(entry_idx),
                            &mut prefix,
                            roots,
                            &cat,
                            &entry.category,
                            lang,
                        );
                    }
                }
            }
        }
        self.refresh_restore_summary();
    }

    pub fn ensure_restore_subitems(&mut self, entry_idx: usize) -> Option<Vec<TreeNode>> {
        let snap = self.restore.snapshots.get(self.restore.active)?;
        let entry = snap.manifest.items.get(entry_idx)?;
        if !self
            .restore
            .expandable
            .get(entry_idx)
            .copied()
            .unwrap_or(false)
        {
            return None;
        }
        if !self.restore.tree.contains_key(&entry.id) {
            let parent_chk = self.restore.checked[entry_idx];
            let mut list = if snap.encrypted {
                probe_encrypted_manifest_preview_lang(entry, &snap.manifest.username, self.lang)
            } else {
                probe_restore_children_lang(
                    entry,
                    &snap.snapshot_dir.join(&entry.subdir),
                    self.lang,
                )
            };
            for c in &mut list {
                set_subtree_checked(c, parent_chk);
            }
            if list.is_empty() {
                self.restore.expandable[entry_idx] = false;
                return None;
            }
            self.restore.tree.insert(entry.id.clone(), list);
        }
        self.restore.tree.get(&entry.id).cloned()
    }

    pub fn toggle_restore_expand(&mut self, row_idx: usize, cx: &App) -> Option<(bool, bool)> {
        // Returns Some((was_locked_non_expandable, toggled))
        let row = self.restore.rows.get(row_idx)?.clone();
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return None;
        };
        let lang = self.lang;
        let is_encrypted = self
            .restore
            .snapshots
            .get(self.restore.active)
            .is_some_and(|s| s.encrypted);
        if self.ensure_restore_subitems(entry_idx).is_none() {
            return Some((is_encrypted && !row.path.is_empty(), false));
        }
        let id = self
            .restore
            .snapshots
            .get(self.restore.active)?
            .manifest
            .items
            .get(entry_idx)?
            .id
            .clone();

        let mut locked_notice = false;
        let toggled = if row.path.is_empty() {
            if self.restore.expanded.contains(&id) {
                self.restore.expanded.remove(&id);
            } else {
                self.restore.expanded.insert(id);
            }
            true
        } else {
            let roots = self.restore.tree.get_mut(&id)?;
            let target = node_at_mut(roots, &row.path)?;
            if !target.expandable {
                return Some((false, false));
            }
            if target.expanded {
                target.expanded = false;
                true
            } else if is_encrypted && !target.children_loaded {
                locked_notice = true;
                false
            } else {
                if !target.children_loaded && !expand_tree_node_children_lang(target, lang) {
                    return Some((false, false));
                }
                target.expanded = true;
                true
            }
        };
        if toggled {
            self.rebuild_restore_tree(cx);
        }
        Some((locked_notice, toggled))
    }

    pub fn toggle_all_restore_expand(&mut self, cx: &App) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let should_expand = has_collapsed_expandable(
            &self.restore.expandable,
            snap.manifest.items.iter().map(|e| e.id.as_str()),
            &self.restore.expanded,
        );
        if should_expand {
            let count = snap.manifest.items.len();
            for idx in 0..count {
                if self.restore.expandable[idx] {
                    let id = self.restore.snapshots[self.restore.active].manifest.items[idx]
                        .id
                        .clone();
                    if self.ensure_restore_subitems(idx).is_some() {
                        self.restore.expanded.insert(id);
                    }
                }
            }
        } else {
            self.restore.expanded.clear();
            for roots in self.restore.tree.values_mut() {
                collapse_tree_nodes(roots);
            }
        }
        self.rebuild_restore_tree(cx);
    }

    pub fn set_all_restore_checks(&mut self, mode: RestoreSelectMode, cx: &App) {
        apply_restore_select_mode(&mut self.restore, mode);
        self.rebuild_restore_tree(cx);
    }

    pub fn active_restore_select_mode(&self) -> Option<RestoreSelectMode> {
        detect_restore_select_mode(&self.restore)
    }

    pub fn on_restore_row_checked(&mut self, row_idx: usize, checked: bool, cx: &App) {
        let Some(row) = self.restore.rows.get(row_idx).cloned() else {
            return;
        };
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return;
        };
        let Some(entry_id) = self
            .restore
            .snapshots
            .get(self.restore.active)
            .and_then(|s| s.manifest.items.get(entry_idx))
            .map(|e| e.id.clone())
        else {
            return;
        };
        if row.path.is_empty() {
            if let Some(slot) = self.restore.checked.get_mut(entry_idx) {
                *slot = checked;
            }
            if let Some(roots) = self.restore.tree.get_mut(&entry_id) {
                for r in roots.iter_mut() {
                    set_subtree_checked(r, checked);
                }
            }
        } else if let Some(roots) = self.restore.tree.get_mut(&entry_id) {
            if let Some(target) = node_at_mut(roots, &row.path) {
                set_subtree_checked(target, checked);
            }
            if let Some(slot) = self.restore.checked.get_mut(entry_idx) {
                propagate_ancestor_check(roots, &row.path, slot);
            }
        }
        self.rebuild_restore_tree(cx);
    }

    pub fn refresh_restore_summary(&mut self) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            self.restore.snap_meta.clear();
            self.restore.summary_text = tr(lang, K::NoSnapshotSelected).to_string();
            return;
        };
        let restorable_cnt = snap
            .manifest
            .items
            .iter()
            .zip(self.restore.checked.iter().copied())
            .filter(|(e, chk)| *chk && e.restorable)
            .count();
        let ref_cnt = snap
            .manifest
            .items
            .iter()
            .zip(self.restore.checked.iter().copied())
            .filter(|(e, chk)| *chk && !e.restorable)
            .count();

        self.restore.snap_meta = fmt_snapshot_meta(
            lang,
            &snap.manifest.created_at,
            &snap.manifest.hostname,
            &snap.manifest.username,
            snap.manifest.items.len(),
            snap.size_bytes,
            snap.encrypted,
        );
        self.restore.summary_text = fmt_restore_summary(
            lang,
            restorable_cnt + ref_cnt,
            &snap.display_name,
            snap.encrypted,
        );
    }
}

fn propagate_ancestor_check(roots: &mut [TreeNode], child_path: &[usize], root_checked: &mut bool) {
    let mut depth = child_path.len();
    while depth > 1 {
        depth -= 1;
        if let Some(parent) = node_at_mut(roots, &child_path[..depth]) {
            parent.checked = parent.children.iter().any(|c| c.checked);
        }
    }
    *root_checked = roots.iter().any(|r| r.checked);
}

pub(crate) fn resolve_initial_backup_checked(
    probed: &[ProbedItem],
    old_checks: &HashMap<String, bool>,
    initial_saved: Option<&[String]>,
) -> Vec<bool> {
    probed
        .iter()
        .map(|p| {
            old_checks
                .get(&p.item.id)
                .copied()
                .or_else(|| initial_saved.map(|ids| ids.iter().any(|id| id == &p.item.id)))
                .unwrap_or(p.suggested_on)
        })
        .collect()
}

pub(crate) fn apply_backup_select_mode(data: &mut BackupData, mode: BackupSelectMode) {
    for (i, p) in data.probed.iter().enumerate() {
        let chk = match mode {
            BackupSelectMode::Recommended => p.suggested_on,
            BackupSelectMode::All => true,
            BackupSelectMode::None => false,
        };
        data.checked[i] = chk;
        if let Some(roots) = data.tree.get_mut(&p.item.id) {
            for r in roots.iter_mut() {
                set_subtree_checked(r, chk);
            }
        }
    }
    let extras_chk = matches!(mode, BackupSelectMode::All);
    for a in &mut data.appdata {
        a.checked = extras_chk;
        if let Some(roots) = data.appdata_tree.get_mut(&appdata_tree_key(a)) {
            for r in roots.iter_mut() {
                set_subtree_checked(r, extras_chk);
            }
        }
    }
    for c in &mut data.custom {
        c.checked = extras_chk;
        if let Some(roots) = data.custom_tree.get_mut(&custom_tree_key(&c.path)) {
            for r in roots.iter_mut() {
                set_subtree_checked(r, extras_chk);
            }
        }
    }
}

pub(crate) fn detect_backup_select_mode(data: &BackupData) -> Option<BackupSelectMode> {
    if data.probed.is_empty() && data.appdata.is_empty() && data.custom.is_empty() {
        return None;
    }
    let matches = |mode: BackupSelectMode| -> bool {
        let builtins_ok = data
            .probed
            .iter()
            .zip(data.checked.iter().copied())
            .all(|(p, chk)| match mode {
                BackupSelectMode::Recommended => chk == p.suggested_on,
                BackupSelectMode::All => chk,
                BackupSelectMode::None => !chk,
            });
        let extras_target = matches!(mode, BackupSelectMode::All);
        let appdata_ok = data.appdata.iter().all(|a| a.checked == extras_target);
        let custom_ok = data.custom.iter().all(|c| c.checked == extras_target);
        builtins_ok && appdata_ok && custom_ok
    };
    if matches(BackupSelectMode::Recommended) {
        Some(BackupSelectMode::Recommended)
    } else if matches(BackupSelectMode::All) {
        Some(BackupSelectMode::All)
    } else if matches(BackupSelectMode::None) {
        Some(BackupSelectMode::None)
    } else {
        None
    }
}

pub(crate) fn apply_restore_select_mode(data: &mut RestoreData, mode: RestoreSelectMode) {
    let Some(snap) = data.snapshots.get(data.active) else {
        return;
    };
    let len = snap.manifest.items.len().min(data.checked.len());
    for i in 0..len {
        let entry = &snap.manifest.items[i];
        let chk = match mode {
            RestoreSelectMode::Restorable => entry.restorable,
            RestoreSelectMode::All => true,
            RestoreSelectMode::None => false,
        };
        data.checked[i] = chk;
        if let Some(roots) = data.tree.get_mut(&entry.id) {
            for r in roots.iter_mut() {
                set_subtree_checked(r, chk);
            }
        }
    }
}

pub(crate) fn detect_restore_select_mode(data: &RestoreData) -> Option<RestoreSelectMode> {
    let snap = data.snapshots.get(data.active)?;
    if snap.manifest.items.is_empty() || data.checked.len() < snap.manifest.items.len() {
        return None;
    }
    let matches = |mode: RestoreSelectMode| -> bool {
        snap.manifest
            .items
            .iter()
            .zip(data.checked.iter().copied())
            .all(|(entry, chk)| match mode {
                RestoreSelectMode::Restorable => chk == entry.restorable,
                RestoreSelectMode::All => chk,
                RestoreSelectMode::None => !chk,
            })
    };
    if matches(RestoreSelectMode::Restorable) {
        Some(RestoreSelectMode::Restorable)
    } else if matches(RestoreSelectMode::All) {
        Some(RestoreSelectMode::All)
    } else if matches(RestoreSelectMode::None) {
        Some(RestoreSelectMode::None)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{AppDataChoice, CustomChoice};
    use crate::targets::{BackupItem, EntryKind, ItemStrategy, Manifest, ManifestEntry};

    fn make_probed(id: &str, default_on: bool, found: bool) -> ProbedItem {
        ProbedItem {
            item: BackupItem {
                id: id.into(),
                display: id.into(),
                category: "Test".into(),
                subdir: id.into(),
                default_on,
                restorable: true,
                restore_note: String::new(),
                needs_admin_restore: false,
                strategy: ItemStrategy::AppsList,
            },
            status_badge: if found { "ready" } else { "not found" }.into(),
            suggested_on: default_on && found,
            found,
            badge_tone: CellTone::Text,
            est_bytes: 0,
        }
    }

    #[test]
    fn initial_scan_checks_only_found_defaults() {
        let probed = vec![
            make_probed("desktop", true, true),
            make_probed("firefox", true, false),
            make_probed("pictures", false, true),
        ];
        let initial = resolve_initial_backup_checked(&probed, &HashMap::new(), None);
        assert_eq!(initial, vec![true, false, false]);
    }

    #[test]
    fn backup_select_modes_match_intended_semantics() {
        let mut data = BackupData {
            probed: vec![
                make_probed("desktop", true, true),
                make_probed("firefox", true, false),
                make_probed("pictures", false, true),
            ],
            checked: vec![false, false, false],
            appdata: vec![AppDataChoice {
                scope_roaming: true,
                folder: "Obsidian".into(),
                badge: "10 B".into(),
                checked: true,
                bytes: 10,
            }],
            custom: vec![CustomChoice {
                path: PathBuf::from("C:\\tmp\\Work"),
                badge: "20 B".into(),
                checked: true,
                bytes: 20,
            }],
            ..Default::default()
        };

        apply_backup_select_mode(&mut data, BackupSelectMode::Recommended);
        assert_eq!(data.checked, vec![true, false, false]);
        assert!(!data.appdata[0].checked);
        assert!(!data.custom[0].checked);
        assert_eq!(
            detect_backup_select_mode(&data),
            Some(BackupSelectMode::Recommended)
        );

        apply_backup_select_mode(&mut data, BackupSelectMode::All);
        assert_eq!(data.checked, vec![true, true, true]);
        assert!(data.appdata[0].checked);
        assert!(data.custom[0].checked);
        assert_eq!(
            detect_backup_select_mode(&data),
            Some(BackupSelectMode::All)
        );

        apply_backup_select_mode(&mut data, BackupSelectMode::None);
        assert_eq!(data.checked, vec![false, false, false]);
        assert!(!data.appdata[0].checked);
        assert!(!data.custom[0].checked);
        assert_eq!(
            detect_backup_select_mode(&data),
            Some(BackupSelectMode::None)
        );
    }

    #[test]
    fn restore_select_modes_match_intended_semantics() {
        let mut data = RestoreData {
            snapshots: vec![SnapshotInfo {
                snapshot_dir: PathBuf::from("C:\\tmp\\snap"),
                display_name: "snap".into(),
                manifest: Manifest {
                    items: vec![
                        ManifestEntry {
                            id: "desktop".into(),
                            display: "Desktop".into(),
                            category: "User".into(),
                            subdir: "Desktop".into(),
                            restorable: true,
                            restore_note: String::new(),
                            kind: EntryKind::BuiltIn,
                            target_name: None,
                            original_path: None,
                            needs_admin: false,
                        },
                        ManifestEntry {
                            id: "store_apps".into(),
                            display: "Store".into(),
                            category: "Apps".into(),
                            subdir: "Apps".into(),
                            restorable: false,
                            restore_note: "ref".into(),
                            kind: EntryKind::BuiltIn,
                            target_name: None,
                            original_path: None,
                            needs_admin: false,
                        },
                    ],
                    ..Default::default()
                },
                size_bytes: 100,
                encrypted: false,
                incomplete: false,
                winget_packages: Vec::new(),
                scoop_packages: Vec::new(),
                choco_packages: Vec::new(),
            }],
            checked: vec![false, false],
            ..Default::default()
        };

        apply_restore_select_mode(&mut data, RestoreSelectMode::Restorable);
        assert_eq!(data.checked, vec![true, false]);
        assert_eq!(
            detect_restore_select_mode(&data),
            Some(RestoreSelectMode::Restorable)
        );

        apply_restore_select_mode(&mut data, RestoreSelectMode::All);
        assert_eq!(data.checked, vec![true, true]);
        assert_eq!(
            detect_restore_select_mode(&data),
            Some(RestoreSelectMode::All)
        );

        apply_restore_select_mode(&mut data, RestoreSelectMode::None);
        assert_eq!(data.checked, vec![false, false]);
        assert_eq!(
            detect_restore_select_mode(&data),
            Some(RestoreSelectMode::None)
        );
    }
}
