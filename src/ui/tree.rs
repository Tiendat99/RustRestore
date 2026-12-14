//! Tree state helpers, tri-state checkboxes, search filtering, and Backup/Restore ListView rebuilding.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Controls::{
    LVIR_LABEL, LVM_DELETEALLITEMS, LVM_DELETEITEM, LVM_GETITEMRECT, LVM_GETSTRINGWIDTHW,
    LVM_GETSUBITEMRECT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageW, ShowWindow, MB_ICONINFORMATION, SW_HIDE, SW_SHOW,
};

use crate::discovery::{clean_root_input, SnapshotInfo};
use crate::i18n::{
    builtin_item_texts, fmt_adv_sync_summary, fmt_backup_summary_with_size, fmt_reinstall_btn,
    fmt_restore_summary, fmt_scope_level, fmt_scope_partial, fmt_scope_partial_subitems,
    fmt_scope_selected, fmt_scope_subitems, fmt_snapshot_meta, tr, Lang, K,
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
use crate::win::{appdata_local, appdata_roaming, to_wide};

use super::state::{AppState, BackupFilter, RowKind, VisibleRow};
use super::win32::{
    get_window_text, lv_add_row, lv_select_row, lv_set_cell_text, lv_set_check_state,
    lv_set_checked, sc, set_enabled, set_window_text, show_msg, with_listview_redraw_paused,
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

pub fn format_parent_label(expandable: bool, expanded: bool, short_name: &str) -> String {
    let prefix = if !expandable {
        "    "
    } else if expanded {
        "▾  "
    } else {
        "▸  "
    };
    format!("{prefix}{short_name}")
}

pub fn format_tree_node_label(node: &TreeNode, is_last: bool) -> String {
    let extra = "   ".repeat(node.depth.saturating_sub(1) as usize);
    let branch = if is_last { "└─" } else { "├─" };
    let chev = if !node.expandable {
        ""
    } else if node.expanded {
        "▾ "
    } else {
        "▸ "
    };
    format!("    {extra}{branch} {chev}{}", node.label)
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

/// Compute Win32 1-based checkbox state: `1` = unchecked, `2` = checked, `3` = partial `[-]`.
pub fn compute_node_check_state(node: &TreeNode) -> u32 {
    if !node.checked {
        return 1;
    }
    if node.children_loaded && !node.children.is_empty() && has_unchecked_descendant(node) {
        return 3;
    }
    2
}

/// Compute root row 1-based checkbox state: `1` = unchecked, `2` = checked, `3` = partial `[-]`.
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

pub fn collect_node_states(nodes: &[TreeNode], out: &mut HashMap<String, (bool, bool)>) {
    for n in nodes {
        out.insert(n.key.clone(), (n.checked, n.expanded));
        collect_node_states(&n.children, out);
    }
}

pub fn restore_node_states(
    nodes: &mut [TreeNode],
    states: &HashMap<String, (bool, bool)>,
    lang: Lang,
) {
    for n in nodes {
        if let Some(&(chk, exp)) = states.get(&n.key) {
            n.checked = chk;
            if exp && n.expandable && expand_tree_node_children_lang(n, lang) {
                n.expanded = true;
            }
        }
        restore_node_states(&mut n.children, states, lang);
    }
}

pub fn count_descendant_rows(rows: &[VisibleRow], lv_row: usize) -> usize {
    let Some(target) = rows.get(lv_row) else {
        return 0;
    };
    let mut count = 0;
    for r in rows.iter().skip(lv_row + 1) {
        if !r.kind.same_source(target.kind) || r.path.len() <= target.path.len() {
            break;
        }
        count += 1;
    }
    count
}

pub fn find_row_pos(rows: &[VisibleRow], kind: RowKind, path: &[usize]) -> Option<usize> {
    rows.iter()
        .position(|r| r.kind == kind && r.path.as_slice() == path)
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

pub fn pick_row_after_rebuild(rows: &[VisibleRow], prev: Option<&VisibleRow>) -> Option<usize> {
    let prev = prev?;
    find_row_pos(rows, prev.kind, &prev.path).or_else(|| find_row_pos(rows, prev.kind, &[]))
}

pub unsafe fn is_chevron_click(
    lv: HWND,
    row: i32,
    sub_item: i32,
    pt_action: POINT,
    dpi: u32,
) -> bool {
    if row < 0 || sub_item != 0 {
        return false;
    }
    let pos = row as usize;
    // SAFETY: Queries cell bounding box and text width inside live `SysListView32`.
    unsafe {
        let mut rc = windows_sys::Win32::Foundation::RECT {
            left: LVIR_LABEL as i32,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if SendMessageW(
            lv,
            if sub_item == 0 {
                LVM_GETITEMRECT
            } else {
                LVM_GETSUBITEMRECT
            },
            pos as WPARAM,
            &mut rc as *mut _ as LPARAM,
        ) == 0
        {
            return false;
        }
        let text = super::win32::lv_get_cell_text(lv, row, 0);
        let Some(chev_byte) = text.find('▸').or_else(|| text.find('▾')) else {
            return false;
        };
        let prefix = &text[..chev_byte];
        let prefix_w = if prefix.is_empty() {
            0
        } else {
            let pw = to_wide(prefix);
            SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, pw.as_ptr() as LPARAM) as i32
        };
        let chev_x = rc.left + prefix_w;
        let left_pad = if pos == 0 { 0 } else { sc(6, dpi) };
        pt_action.x >= chev_x - left_pad && pt_action.x <= chev_x + sc(24, dpi)
    }
}

pub unsafe fn insert_subtree_rows(
    lv: HWND,
    rows: &mut Vec<VisibleRow>,
    mut insert_pos: usize,
    kind: RowKind,
    path_prefix: &mut Vec<usize>,
    nodes: &[TreeNode],
    lang: Lang,
) -> usize {
    let total = nodes.len();
    // SAFETY: Caller ensures `lv` is live and `insert_pos <= rows.len()`.
    unsafe {
        for (idx, node) in nodes.iter().enumerate() {
            path_prefix.push(idx);
            let c0 = format_tree_node_label(node, idx + 1 == total);
            let (scope, col3_tone) = node_scope_note_lang(node, lang);
            rows.insert(
                insert_pos,
                VisibleRow {
                    kind,
                    path: path_prefix.clone(),
                    col2_tone: node.detail_tone,
                    col3_tone,
                },
            );
            lv_add_row(
                lv,
                insert_pos,
                &[c0.as_str(), "", &node.detail, &scope],
                node.checked,
            );
            let st = compute_node_check_state(node);
            if st == 3 {
                lv_set_check_state(lv, insert_pos, 3);
            }
            insert_pos += 1;
            if node.expanded && !node.children.is_empty() {
                insert_pos = insert_subtree_rows(
                    lv,
                    rows,
                    insert_pos,
                    kind,
                    path_prefix,
                    &node.children,
                    lang,
                );
            }
            path_prefix.pop();
        }
    }
    insert_pos
}

pub unsafe fn collapse_visible_branch(lv: HWND, rows: &mut Vec<VisibleRow>, lv_row: usize) {
    let remove_count = count_descendant_rows(rows, lv_row);
    // SAFETY: Deletes `remove_count` consecutive rows starting right after `lv_row`.
    unsafe {
        for _ in 0..remove_count {
            SendMessageW(lv, LVM_DELETEITEM, (lv_row + 1) as WPARAM, 0);
            rows.remove(lv_row + 1);
        }
    }
}

unsafe fn sync_visible_subtree_checks(
    lv: HWND,
    rows: &mut [VisibleRow],
    roots: &[TreeNode],
    lv_row: usize,
    checked: bool,
    lang: Lang,
) {
    let desc = count_descendant_rows(rows, lv_row);
    // SAFETY: Iterates only within computed descendant slice of `rows`.
    unsafe {
        for offset in 1..=desc {
            let r_idx = lv_row + offset;
            lv_set_checked(lv, r_idx, checked);
            if let Some(node) = node_at(roots, &rows[r_idx].path) {
                let (note, tone) = node_scope_note_lang(node, lang);
                rows[r_idx].col3_tone = tone;
                lv_set_cell_text(lv, r_idx, 3, &note);
            }
        }
    }
}

struct AncestorSyncCtx<'a> {
    lv: HWND,
    rows: &'a mut [VisibleRow],
    roots: &'a mut [TreeNode],
    root_checked: &'a mut bool,
    kind: RowKind,
    child_path: &'a [usize],
    base_note: &'a str,
    base_tone: CellTone,
    lang: Lang,
}

unsafe fn sync_ancestor_checks(ctx: AncestorSyncCtx<'_>) {
    // SAFETY: Updates tri-state / checked states and scope text on ancestor rows in `ctx.lv`.
    unsafe {
        for len in (1..ctx.child_path.len()).rev() {
            let anc_path = &ctx.child_path[..len];
            let Some(anc) = node_at_mut(ctx.roots, anc_path) else {
                continue;
            };
            anc.checked = anc.children.iter().any(|c| c.checked);
            let st = compute_node_check_state(anc);
            let (note, tone) = node_scope_note_lang(anc, ctx.lang);
            if let Some(ar) = find_row_pos(ctx.rows, ctx.kind, anc_path) {
                ctx.rows[ar].col3_tone = tone;
                lv_set_check_state(ctx.lv, ar, st);
                lv_set_cell_text(ctx.lv, ar, 3, &note);
            }
        }
        let root_chk = ctx.roots.iter().any(|n| n.checked);
        *ctx.root_checked = root_chk;
        if let Some(pr) = find_row_pos(ctx.rows, ctx.kind, &[]) {
            let root_st = compute_parent_check_state(root_chk, Some(ctx.roots));
            lv_set_check_state(ctx.lv, pr, root_st);
            let (note, tone) =
                summarize_tree_scope_lang(ctx.base_note, ctx.base_tone, ctx.roots, ctx.lang);
            ctx.rows[pr].col3_tone = tone;
            lv_set_cell_text(ctx.lv, pr, 3, &note);
        }
    }
}

fn matches_search(query: &str, haystacks: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    haystacks
        .iter()
        .any(|h| h.to_ascii_lowercase().contains(query))
}

fn node_matches_search(nodes: &[TreeNode], query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    nodes.iter().any(|n| {
        n.label.to_ascii_lowercase().contains(query)
            || n.key.to_ascii_lowercase().contains(query)
            || node_matches_search(&n.children, query)
    })
}

fn appdata_source_dir(ap: &crate::runner::AppDataChoice) -> PathBuf {
    if ap.scope_roaming {
        appdata_roaming().join(&ap.folder)
    } else {
        appdata_local().join(&ap.folder)
    }
}

pub fn appdata_tree_key(ap: &crate::runner::AppDataChoice) -> String {
    format!("ap::{}", ap.label())
}

pub fn custom_tree_key(p: &std::path::Path) -> String {
    format!("cu::{}", p.to_string_lossy().to_ascii_lowercase())
}

impl AppState {
    pub unsafe fn trigger_backup_scan(&self) {
        if !self.busy {
            // SAFETY: Updates status label and spawns background probe worker.
            unsafe {
                set_window_text(
                    self.ctrl.lbl_status,
                    tr(self.lang, K::StatusScanningTargets),
                );
            }
        }
        spawn_backup_scan_worker(self.hwnd as isize, self.tx.clone(), self.lang);
    }

    pub unsafe fn apply_backup_scan_ready(
        &mut self,
        probed: Vec<ProbedItem>,
        expandable: Vec<bool>,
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
        self.backup.checked = probed
            .iter()
            .map(|p| {
                old_checks
                    .get(&p.item.id)
                    .copied()
                    .or_else(|| {
                        initial_saved
                            .as_ref()
                            .map(|ids| ids.iter().any(|id| id == &p.item.id))
                    })
                    .unwrap_or(p.item.default_on)
            })
            .collect();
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
        // SAFETY: Rebuilds Backup SysListView32 rows and status label on GUI thread.
        unsafe {
            self.rebuild_backup_tree();
            self.update_advanced_buttons();
            if !self.busy {
                set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
            }
        }
    }

    pub unsafe fn rebuild_backup_tree(&mut self) {
        let lv = self.ctrl.lv_backup;
        let lang = self.lang;
        // SAFETY: Mutates owned Backup ListView rows cleanly with redraw paused.
        unsafe {
            let query = get_window_text(self.ctrl.edit_bk_search)
                .trim()
                .to_ascii_lowercase();
            self.suppress_lv_events = true;
            with_listview_redraw_paused(lv, || {
                SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
                self.backup.rows.clear();

                // 1. Built-in items
                for (item_idx, p) in self.backup.probed.iter().enumerate() {
                    let (short, cat, base_note) =
                        if let Some(t) = builtin_item_texts(lang, &p.item.id) {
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
                    let col0 = format_parent_label(expandable, is_exp, &short);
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

                    let row_pos = self.backup.rows.len();
                    self.backup.rows.push(VisibleRow {
                        kind: RowKind::BuiltIn(item_idx),
                        path: Vec::new(),
                        col2_tone: p.badge_tone,
                        col3_tone,
                    });
                    let row = [col0.as_str(), cat.as_str(), &p.status_badge, scope.as_str()];
                    lv_add_row(lv, row_pos, &row, self.backup.checked[item_idx]);
                    let st = compute_parent_check_state(
                        self.backup.checked[item_idx],
                        self.backup.tree.get(&p.item.id).map(|v| v.as_slice()),
                    );
                    if st == 3 {
                        lv_set_check_state(lv, row_pos, 3);
                    }

                    if is_exp {
                        if let Some(roots) = self.backup.tree.get(&p.item.id) {
                            let mut prefix = Vec::new();
                            insert_subtree_rows(
                                lv,
                                &mut self.backup.rows,
                                row_pos + 1,
                                RowKind::BuiltIn(item_idx),
                                &mut prefix,
                                roots,
                                lang,
                            );
                        }
                    }
                }

                let show_extra_buckets = matches!(
                    self.backup.filter,
                    BackupFilter::All
                        | BackupFilter::Found
                        | BackupFilter::Selected
                        | BackupFilter::Extra
                );
                // 2. Checked AppData choices (shown directly in Backup Tree with folder drill-down)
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
                    let col0 = format_parent_label(expandable, is_exp, &label);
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
                        .unwrap_or((base_note.to_string(), CellTone::Muted));

                    let row_pos = self.backup.rows.len();
                    self.backup.rows.push(VisibleRow {
                        kind: RowKind::AppData(ap_idx),
                        path: Vec::new(),
                        col2_tone: CellTone::Text,
                        col3_tone,
                    });
                    lv_add_row(
                        lv,
                        row_pos,
                        &[&col0, "AppData", &ap.badge, &scope],
                        ap.checked,
                    );
                    let st = compute_parent_check_state(
                        ap.checked,
                        self.backup.appdata_tree.get(&key).map(|v| v.as_slice()),
                    );
                    if st == 3 {
                        lv_set_check_state(lv, row_pos, 3);
                    }
                    if is_exp {
                        if let Some(roots) = self.backup.appdata_tree.get(&key) {
                            let mut prefix = Vec::new();
                            insert_subtree_rows(
                                lv,
                                &mut self.backup.rows,
                                row_pos + 1,
                                RowKind::AppData(ap_idx),
                                &mut prefix,
                                roots,
                                lang,
                            );
                        }
                    }
                }

                // 3. Custom paths (shown directly in Backup Tree with folder drill-down)
                for (cu_idx, cu) in self.backup.custom.iter().enumerate() {
                    if !show_extra_buckets {
                        continue;
                    }
                    let cu_exists = cu.path.exists();
                    if (self.backup.hide_missing
                        || matches!(self.backup.filter, BackupFilter::Found))
                        && !cu_exists
                    {
                        continue;
                    }
                    if matches!(self.backup.filter, BackupFilter::Selected) && !cu.checked {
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
                    let col0 = format_parent_label(expandable, is_exp, &disp);
                    let base_note = tr(lang, K::ActionRestoreOrigPath);
                    let (scope, col3_tone) = self
                        .backup
                        .custom_tree
                        .get(&key)
                        .map(|s| summarize_tree_scope_lang(base_note, CellTone::Muted, s, lang))
                        .unwrap_or((base_note.to_string(), CellTone::Muted));

                    let row_pos = self.backup.rows.len();
                    self.backup.rows.push(VisibleRow {
                        kind: RowKind::Custom(cu_idx),
                        path: Vec::new(),
                        col2_tone: CellTone::Text,
                        col3_tone,
                    });
                    lv_add_row(
                        lv,
                        row_pos,
                        &[&col0, "Custom", &cu.badge, &scope],
                        cu.checked,
                    );
                    let st = compute_parent_check_state(
                        cu.checked,
                        self.backup.custom_tree.get(&key).map(|v| v.as_slice()),
                    );
                    if st == 3 {
                        lv_set_check_state(lv, row_pos, 3);
                    }
                    if is_exp {
                        if let Some(roots) = self.backup.custom_tree.get(&key) {
                            let mut prefix = Vec::new();
                            insert_subtree_rows(
                                lv,
                                &mut self.backup.rows,
                                row_pos + 1,
                                RowKind::Custom(cu_idx),
                                &mut prefix,
                                roots,
                                lang,
                            );
                        }
                    }
                }
            });
            self.suppress_lv_events = false;
            self.update_backup_summary();
        }
    }

    pub unsafe fn ensure_backup_subitems(&mut self, kind: RowKind) -> bool {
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

    pub unsafe fn toggle_backup_expand(&mut self, lv_row: usize) -> bool {
        let Some(target) = self.backup.rows.get(lv_row).cloned() else {
            return false;
        };
        let lang = self.lang;
        // SAFETY: Modifies Backup tree rows inside owned `SysListView32`.
        unsafe {
            if target.path.is_empty() {
                if !self.ensure_backup_subitems(target.kind) {
                    return false;
                }
                let (key, short, roots_opt) = match target.kind {
                    RowKind::BuiltIn(item_idx) => {
                        let p = &self.backup.probed[item_idx];
                        let id = p.item.id.clone();
                        let short = builtin_item_texts(lang, &id).map_or_else(
                            || {
                                let d = &p.item.display;
                                d.split_once('|')
                                    .map_or(d.as_str(), |(_, r)| r.trim())
                                    .to_string()
                            },
                            |t| t.short_name.to_string(),
                        );
                        (id.clone(), short, self.backup.tree.get(&id).cloned())
                    }
                    RowKind::AppData(ap_idx) => {
                        let ap = &self.backup.appdata[ap_idx];
                        let k = appdata_tree_key(ap);
                        (
                            k.clone(),
                            ap.label(),
                            self.backup.appdata_tree.get(&k).cloned(),
                        )
                    }
                    RowKind::Custom(cu_idx) => {
                        let cu = &self.backup.custom[cu_idx];
                        let k = custom_tree_key(&cu.path);
                        (
                            k.clone(),
                            cu.path.to_string_lossy().to_string(),
                            self.backup.custom_tree.get(&k).cloned(),
                        )
                    }
                };
                let roots = roots_opt.unwrap_or_default();
                if roots.is_empty() {
                    return false;
                }

                let lv = self.ctrl.lv_backup;
                let expanded_set = match target.kind {
                    RowKind::BuiltIn(_) => &mut self.backup.expanded,
                    RowKind::AppData(_) => &mut self.backup.appdata_expanded,
                    RowKind::Custom(_) => &mut self.backup.custom_expanded,
                };
                self.suppress_lv_events = true;
                if expanded_set.remove(&key) {
                    collapse_visible_branch(lv, &mut self.backup.rows, lv_row);
                    lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, false, &short));
                } else {
                    expanded_set.insert(key);
                    lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, true, &short));
                    let mut prefix = Vec::new();
                    insert_subtree_rows(
                        lv,
                        &mut self.backup.rows,
                        lv_row + 1,
                        target.kind,
                        &mut prefix,
                        &roots,
                        lang,
                    );
                }
                self.suppress_lv_events = false;
                lv_select_row(lv, lv_row);
                return true;
            }

            let roots = match target.kind {
                RowKind::BuiltIn(idx) => {
                    let id = self.backup.probed[idx].item.id.clone();
                    self.backup.tree.get_mut(&id)
                }
                RowKind::AppData(idx) => {
                    let k = appdata_tree_key(&self.backup.appdata[idx]);
                    self.backup.appdata_tree.get_mut(&k)
                }
                RowKind::Custom(idx) => {
                    let k = custom_tree_key(&self.backup.custom[idx].path);
                    self.backup.custom_tree.get_mut(&k)
                }
            };
            let Some(roots) = roots else {
                return false;
            };
            let is_last = {
                let parent_len = if target.path.len() == 1 {
                    roots.len()
                } else {
                    node_at(roots, &target.path[..target.path.len() - 1])
                        .map_or(1, |p| p.children.len())
                };
                target.path.last().copied().unwrap_or(0) + 1 == parent_len
            };
            let Some(node) = node_at_mut(roots, &target.path) else {
                return false;
            };
            if !node.expandable {
                return false;
            }
            let lv = self.ctrl.lv_backup;
            if node.expanded {
                node.expanded = false;
                let new_lbl = format_tree_node_label(node, is_last);
                self.suppress_lv_events = true;
                collapse_visible_branch(lv, &mut self.backup.rows, lv_row);
                lv_set_cell_text(lv, lv_row, 0, &new_lbl);
                self.suppress_lv_events = false;
                lv_select_row(lv, lv_row);
                return true;
            }

            if expand_tree_node_children_lang(node, lang) {
                let chk = node.checked;
                set_subtree_checked(node, chk);
            }
            if node.children.is_empty() {
                node.expandable = false;
                let new_lbl = format_tree_node_label(node, is_last);
                self.suppress_lv_events = true;
                lv_set_cell_text(lv, lv_row, 0, &new_lbl);
                self.suppress_lv_events = false;
                return false;
            }
            node.expanded = true;
            let new_lbl = format_tree_node_label(node, is_last);
            let (scope, scope_tone) = node_scope_note_lang(node, lang);
            let children = node.children.clone();
            self.suppress_lv_events = true;
            if let Some(r) = self.backup.rows.get_mut(lv_row) {
                r.col3_tone = scope_tone;
            }
            lv_set_cell_text(lv, lv_row, 0, &new_lbl);
            lv_set_cell_text(lv, lv_row, 3, &scope);
            let mut prefix = target.path.clone();
            insert_subtree_rows(
                lv,
                &mut self.backup.rows,
                lv_row + 1,
                target.kind,
                &mut prefix,
                &children,
                lang,
            );
            self.suppress_lv_events = false;
            lv_select_row(lv, lv_row);
            true
        }
    }

    pub unsafe fn toggle_all_backup_expand(&mut self) {
        // SAFETY: Queries current ListView selection cleanly on GUI thread.
        let prev = unsafe {
            super::win32::lv_selected_row(self.ctrl.lv_backup)
                .and_then(|r| self.backup.rows.get(r).cloned())
        };
        let any_collapsed = has_collapsed_expandable(
            &self.backup.expandable,
            self.backup.probed.iter().map(|p| p.item.id.as_str()),
            &self.backup.expanded,
        );
        if any_collapsed {
            let count = self.backup.probed.len();
            for idx in 0..count {
                // SAFETY: Iterates built-in items only.
                unsafe {
                    if self.ensure_backup_subitems(RowKind::BuiltIn(idx)) {
                        self.backup
                            .expanded
                            .insert(self.backup.probed[idx].item.id.clone());
                    }
                }
            }
        } else {
            self.backup.expanded.clear();
            self.backup.appdata_expanded.clear();
            self.backup.custom_expanded.clear();
            for list in self.backup.tree.values_mut() {
                collapse_tree_nodes(list);
            }
            for list in self.backup.appdata_tree.values_mut() {
                collapse_tree_nodes(list);
            }
            for list in self.backup.custom_tree.values_mut() {
                collapse_tree_nodes(list);
            }
        }
        // SAFETY: Rebuilds ListView and preserves focused selection.
        unsafe {
            self.rebuild_backup_tree();
            if let Some(row_to_sel) = pick_row_after_rebuild(&self.backup.rows, prev.as_ref()) {
                lv_select_row(self.ctrl.lv_backup, row_to_sel);
            }
        }
    }

    pub unsafe fn set_all_backup_checks(&mut self, mode: i32) {
        for (i, p) in self.backup.probed.iter().enumerate() {
            let chk = match mode {
                0 => false,
                1 => true,
                _ => p.item.default_on,
            };
            self.backup.checked[i] = chk;
            if let Some(roots) = self.backup.tree.get_mut(&p.item.id) {
                for r in roots.iter_mut() {
                    set_subtree_checked(r, chk);
                }
            }
        }
        // SAFETY: Rebuilds Backup ListView rows cleanly.
        unsafe {
            self.rebuild_backup_tree();
        }
    }

    pub unsafe fn on_backup_row_checked(&mut self, lv_row: usize, checked: bool) {
        let Some(row) = self.backup.rows.get(lv_row).cloned() else {
            return;
        };
        let lang = self.lang;
        let lv = self.ctrl.lv_backup;
        // SAFETY: Synchronizes checkbox checks & tri-state ancestors on GUI thread.
        unsafe {
            self.suppress_lv_events = true;
            lv_set_checked(lv, lv_row, checked);
            match row.kind {
                RowKind::BuiltIn(idx) => {
                    let Some(p) = self.backup.probed.get(idx) else {
                        self.suppress_lv_events = false;
                        return;
                    };
                    let id = p.item.id.clone();
                    let base_note = builtin_item_texts(lang, &id).map_or_else(
                        || p.item.restore_note.clone(),
                        |t| t.restore_note.to_string(),
                    );
                    let base_tone = if p.item.needs_admin_restore {
                        CellTone::Amber
                    } else {
                        CellTone::Muted
                    };
                    if row.path.is_empty() {
                        self.backup.checked[idx] = checked;
                        if let Some(roots) = self.backup.tree.get_mut(&id) {
                            for r in roots.iter_mut() {
                                set_subtree_checked(r, checked);
                            }
                            sync_visible_subtree_checks(
                                lv,
                                &mut self.backup.rows,
                                roots,
                                lv_row,
                                checked,
                                lang,
                            );
                        }
                        if let Some(r) = self.backup.rows.get_mut(lv_row) {
                            r.col3_tone = base_tone;
                        }
                        lv_set_cell_text(lv, lv_row, 3, &base_note);
                    } else if let Some(roots) = self.backup.tree.get_mut(&id) {
                        if let Some(target) = node_at_mut(roots, &row.path) {
                            set_subtree_checked(target, checked);
                            let (scope, tone) = node_scope_note_lang(target, lang);
                            if let Some(r) = self.backup.rows.get_mut(lv_row) {
                                r.col3_tone = tone;
                            }
                            lv_set_cell_text(lv, lv_row, 3, &scope);
                        }
                        sync_visible_subtree_checks(
                            lv,
                            &mut self.backup.rows,
                            roots,
                            lv_row,
                            checked,
                            lang,
                        );
                        sync_ancestor_checks(AncestorSyncCtx {
                            lv,
                            rows: &mut self.backup.rows,
                            roots,
                            root_checked: &mut self.backup.checked[idx],
                            kind: row.kind,
                            child_path: &row.path,
                            base_note: &base_note,
                            base_tone,
                            lang,
                        });
                    }
                }
                RowKind::AppData(ap_idx) => {
                    let Some(ap) = self.backup.appdata.get_mut(ap_idx) else {
                        self.suppress_lv_events = false;
                        return;
                    };
                    let key = appdata_tree_key(ap);
                    let base_note = tr(
                        lang,
                        if ap.scope_roaming {
                            K::ActionCopyAppDataRoaming
                        } else {
                            K::ActionCopyAppDataLocal
                        },
                    )
                    .to_string();
                    if row.path.is_empty() {
                        ap.checked = checked;
                        if let Some(roots) = self.backup.appdata_tree.get_mut(&key) {
                            for r in roots.iter_mut() {
                                set_subtree_checked(r, checked);
                            }
                            sync_visible_subtree_checks(
                                lv,
                                &mut self.backup.rows,
                                roots,
                                lv_row,
                                checked,
                                lang,
                            );
                        }
                        lv_set_cell_text(lv, lv_row, 3, &base_note);
                    } else if let Some(roots) = self.backup.appdata_tree.get_mut(&key) {
                        if let Some(target) = node_at_mut(roots, &row.path) {
                            set_subtree_checked(target, checked);
                            let (scope, tone) = node_scope_note_lang(target, lang);
                            if let Some(r) = self.backup.rows.get_mut(lv_row) {
                                r.col3_tone = tone;
                            }
                            lv_set_cell_text(lv, lv_row, 3, &scope);
                        }
                        sync_visible_subtree_checks(
                            lv,
                            &mut self.backup.rows,
                            roots,
                            lv_row,
                            checked,
                            lang,
                        );
                        sync_ancestor_checks(AncestorSyncCtx {
                            lv,
                            rows: &mut self.backup.rows,
                            roots,
                            root_checked: &mut ap.checked,
                            kind: row.kind,
                            child_path: &row.path,
                            base_note: &base_note,
                            base_tone: CellTone::Muted,
                            lang,
                        });
                    }
                }
                RowKind::Custom(cu_idx) => {
                    let Some(cu) = self.backup.custom.get_mut(cu_idx) else {
                        self.suppress_lv_events = false;
                        return;
                    };
                    let key = custom_tree_key(&cu.path);
                    let base_note = tr(lang, K::ActionRestoreOrigPath).to_string();
                    if row.path.is_empty() {
                        cu.checked = checked;
                        if let Some(roots) = self.backup.custom_tree.get_mut(&key) {
                            for r in roots.iter_mut() {
                                set_subtree_checked(r, checked);
                            }
                            sync_visible_subtree_checks(
                                lv,
                                &mut self.backup.rows,
                                roots,
                                lv_row,
                                checked,
                                lang,
                            );
                        }
                        lv_set_cell_text(lv, lv_row, 3, &base_note);
                    } else if let Some(roots) = self.backup.custom_tree.get_mut(&key) {
                        if let Some(target) = node_at_mut(roots, &row.path) {
                            set_subtree_checked(target, checked);
                            let (scope, tone) = node_scope_note_lang(target, lang);
                            if let Some(r) = self.backup.rows.get_mut(lv_row) {
                                r.col3_tone = tone;
                            }
                            lv_set_cell_text(lv, lv_row, 3, &scope);
                        }
                        sync_visible_subtree_checks(
                            lv,
                            &mut self.backup.rows,
                            roots,
                            lv_row,
                            checked,
                            lang,
                        );
                        sync_ancestor_checks(AncestorSyncCtx {
                            lv,
                            rows: &mut self.backup.rows,
                            roots,
                            root_checked: &mut cu.checked,
                            kind: row.kind,
                            child_path: &row.path,
                            base_note: &base_note,
                            base_tone: CellTone::Muted,
                            lang,
                        });
                    }
                }
            }
            self.suppress_lv_events = false;
            self.update_backup_summary();
        }
    }

    pub unsafe fn update_backup_summary(&self) {
        let builtin_count = self.backup.checked.iter().filter(|&&b| b).count();
        let appdata_count = self.backup.appdata.iter().filter(|c| c.checked).count();
        let custom_count = self.backup.custom.iter().filter(|c| c.checked).count();
        let total = builtin_count + appdata_count + custom_count;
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

        let sum =
            fmt_backup_summary_with_size(lang, total, est_bytes, self.cached_root_free, mode_lbl);
        let adv_sync = fmt_adv_sync_summary(lang, builtin_count, appdata_count, custom_count);
        let flt_lbl = if self.backup.filter == BackupFilter::All && !self.backup.hide_missing {
            tr(lang, K::BtnFilterMenu).to_string()
        } else {
            format!("{} ▾", tr(lang, self.backup.filter.label_key()))
        };
        let mode_btn_lbl = format!(
            "{} ▾",
            tr(
                lang,
                if self.adv.incremental {
                    K::SummaryModeInc
                } else {
                    K::SummaryModeSnap
                }
            )
        );
        let pw_btn_lbl = tr(
            lang,
            if self.adv.encrypt_enabled {
                K::BtnPwSet
            } else {
                K::BtnPwOff
            },
        );
        // SAFETY: Updates labels, compact footer pills, and Run/DryRun enablement on GUI thread.
        unsafe {
            set_window_text(self.ctrl.btn_bk_flt, &flt_lbl);
            set_window_text(self.ctrl.btn_bk_mode, &mode_btn_lbl);
            set_window_text(self.ctrl.btn_bk_pw, pw_btn_lbl);
            InvalidateRect(self.ctrl.btn_bk_flt, std::ptr::null(), 0);
            InvalidateRect(self.ctrl.btn_bk_pw, std::ptr::null(), 0);
            set_window_text(self.ctrl.lbl_bk_summary, &sum);
            if !self.ctrl.lbl_adv_sync_info.is_null() {
                set_window_text(self.ctrl.lbl_adv_sync_info, &adv_sync);
            }
            set_enabled(self.ctrl.btn_bk_run, !self.busy && total > 0);
            set_enabled(self.ctrl.btn_bk_dry_run, !self.busy && total > 0);
        }
    }

    pub unsafe fn repopulate_snapshot_combo(&mut self) {
        let lang = self.lang;
        let labels: Vec<String> = if self.restore.snapshots.is_empty() {
            vec![tr(lang, K::NoSnapshotsFound).to_string()]
        } else {
            self.restore
                .snapshots
                .iter()
                .map(|s| s.combo_label_lang(lang))
                .collect()
        };
        let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
        self.restore.active = self
            .restore
            .active
            .min(self.restore.snapshots.len().saturating_sub(1));
        // SAFETY: Updates snapshot dropdown items cleanly on GUI thread.
        unsafe {
            super::win32::add_combo_items(self.ctrl.combo_rs_snap, &refs, self.restore.active);
        }
    }

    pub unsafe fn refresh_snapshots(&mut self) {
        // SAFETY: Reads root folder input and starts snapshot discovery worker.
        unsafe {
            self.trigger_snapshots_refresh();
        }
    }

    pub unsafe fn trigger_snapshots_refresh(&self) {
        // SAFETY: Reads root textbox and launches background snapshot scanner.
        unsafe {
            let raw = clean_root_input(&get_window_text(self.ctrl.edit_root));
            let root = normalize_backup_target_root(raw);
            if !self.busy {
                set_window_text(
                    self.ctrl.lbl_status,
                    tr(self.lang, K::StatusLoadingSnapshots),
                );
            }
            spawn_snapshots_worker(self.hwnd as isize, self.tx.clone(), root);
        }
    }

    pub unsafe fn apply_snapshots_ready(
        &mut self,
        root: PathBuf,
        snaps: Vec<SnapshotInfo>,
        free_bytes: Option<u64>,
    ) {
        // SAFETY: Compares normalized root against live `edit_root` before updating Restore UI.
        unsafe {
            let current = normalize_backup_target_root(clean_root_input(&get_window_text(
                self.ctrl.edit_root,
            )));
            if current != root {
                return;
            }
            self.cached_root_free = free_bytes;
            self.restore.last_root = root.to_string_lossy().to_string();
            self.restore.snapshots = snaps;
            self.repopulate_snapshot_combo();
            self.load_active_snapshot_rows();
            self.update_advanced_buttons();
            self.update_backup_summary();
            if !self.busy {
                set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
            }
        }
    }

    pub unsafe fn load_active_snapshot_rows(&mut self) {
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
        // SAFETY: Populates Restore ListView rows for the active snapshot.
        unsafe {
            self.rebuild_restore_tree();
        }
    }

    pub unsafe fn rebuild_restore_tree(&mut self) {
        let lv = self.ctrl.lv_restore;
        let lang = self.lang;
        // SAFETY: Mutates Restore ListView with redraw paused.
        unsafe {
            let query = get_window_text(self.ctrl.edit_rs_search)
                .trim()
                .to_ascii_lowercase();
            self.suppress_lv_events = true;
            with_listview_redraw_paused(lv, || {
                SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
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
                        let col0 = format_parent_label(expandable, is_exp, &short_name);
                        let (notes, col3_tone) = self
                            .restore
                            .tree
                            .get(&entry.id)
                            .map(|s| {
                                summarize_tree_scope_lang(&base_notes, base_col3_tone, s, lang)
                            })
                            .unwrap_or((base_notes, base_col3_tone));

                        let pos = self.restore.rows.len();
                        self.restore.rows.push(VisibleRow {
                            kind: RowKind::BuiltIn(entry_idx),
                            path: Vec::new(),
                            col2_tone,
                            col3_tone,
                        });
                        lv_add_row(
                            lv,
                            pos,
                            &[col0.as_str(), cat.as_str(), action.as_str(), notes.as_str()],
                            self.restore.checked[entry_idx],
                        );
                        let st = compute_parent_check_state(
                            self.restore.checked[entry_idx],
                            self.restore.tree.get(&entry.id).map(|v| v.as_slice()),
                        );
                        if st == 3 {
                            lv_set_check_state(lv, pos, 3);
                        }

                        if is_exp {
                            if let Some(roots) = self.restore.tree.get(&entry.id) {
                                let mut prefix = Vec::new();
                                insert_subtree_rows(
                                    lv,
                                    &mut self.restore.rows,
                                    pos + 1,
                                    RowKind::BuiltIn(entry_idx),
                                    &mut prefix,
                                    roots,
                                    lang,
                                );
                            }
                        }
                    }
                }
            });
            self.suppress_lv_events = false;
            self.update_restore_summary();
        }
    }

    pub unsafe fn ensure_restore_subitems(&mut self, entry_idx: usize) -> bool {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return false;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return false;
        };
        if !self
            .restore
            .expandable
            .get(entry_idx)
            .copied()
            .unwrap_or(false)
        {
            return false;
        }
        let id = entry.id.clone();
        if !self.restore.tree.contains_key(&id) {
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
                return false;
            }
            self.restore.tree.insert(id, list);
        }
        true
    }

    pub unsafe fn toggle_restore_expand(&mut self, lv_row: usize) -> bool {
        let Some(target) = self.restore.rows.get(lv_row).cloned() else {
            return false;
        };
        let RowKind::BuiltIn(entry_idx) = target.kind else {
            return false;
        };
        let lang = self.lang;
        // SAFETY: Mutates Restore ListView rows cleanly on GUI thread.
        unsafe {
            if target.path.is_empty() {
                if !self.ensure_restore_subitems(entry_idx) {
                    return false;
                }
                let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                    return false;
                };
                let entry = &snap.manifest.items[entry_idx];
                let id = entry.id.clone();
                let (short_name, _, _, _, _, _) = snap.format_restore_row_lang(entry, lang);
                if self.restore.tree.get(&id).is_none_or(Vec::is_empty) {
                    return false;
                }
                let lv = self.ctrl.lv_restore;
                self.suppress_lv_events = true;
                if self.restore.expanded.remove(&id) {
                    collapse_visible_branch(lv, &mut self.restore.rows, lv_row);
                    lv_set_cell_text(
                        lv,
                        lv_row,
                        0,
                        &format_parent_label(true, false, &short_name),
                    );
                } else {
                    self.restore.expanded.insert(id.clone());
                    lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, true, &short_name));
                    let roots = self.restore.tree.get(&id).cloned().unwrap_or_default();
                    let mut prefix = Vec::new();
                    insert_subtree_rows(
                        lv,
                        &mut self.restore.rows,
                        lv_row + 1,
                        RowKind::BuiltIn(entry_idx),
                        &mut prefix,
                        &roots,
                        lang,
                    );
                }
                self.suppress_lv_events = false;
                lv_select_row(lv, lv_row);
                return true;
            }

            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return false;
            };
            let id = snap.manifest.items[entry_idx].id.clone();
            let Some(roots) = self.restore.tree.get_mut(&id) else {
                return false;
            };
            let is_last = {
                let parent_len = if target.path.len() == 1 {
                    roots.len()
                } else {
                    node_at(roots, &target.path[..target.path.len() - 1])
                        .map_or(1, |p| p.children.len())
                };
                target.path.last().copied().unwrap_or(0) + 1 == parent_len
            };
            let Some(node) = node_at_mut(roots, &target.path) else {
                return false;
            };
            if !node.expandable {
                return false;
            }
            let lv = self.ctrl.lv_restore;
            if node.expanded {
                node.expanded = false;
                let new_lbl = format_tree_node_label(node, is_last);
                self.suppress_lv_events = true;
                collapse_visible_branch(lv, &mut self.restore.rows, lv_row);
                lv_set_cell_text(lv, lv_row, 0, &new_lbl);
                self.suppress_lv_events = false;
                lv_select_row(lv, lv_row);
                return true;
            }
            if expand_tree_node_children_lang(node, lang) {
                let chk = node.checked;
                set_subtree_checked(node, chk);
            }
            if node.children.is_empty() {
                node.expandable = false;
                let new_lbl = format_tree_node_label(node, is_last);
                self.suppress_lv_events = true;
                lv_set_cell_text(lv, lv_row, 0, &new_lbl);
                self.suppress_lv_events = false;
                return false;
            }
            node.expanded = true;
            let new_lbl = format_tree_node_label(node, is_last);
            let (scope, scope_tone) = node_scope_note_lang(node, lang);
            let children = node.children.clone();
            self.suppress_lv_events = true;
            if let Some(r) = self.restore.rows.get_mut(lv_row) {
                r.col3_tone = scope_tone;
            }
            lv_set_cell_text(lv, lv_row, 0, &new_lbl);
            lv_set_cell_text(lv, lv_row, 3, &scope);
            let mut prefix = target.path.clone();
            insert_subtree_rows(
                lv,
                &mut self.restore.rows,
                lv_row + 1,
                RowKind::BuiltIn(entry_idx),
                &mut prefix,
                &children,
                lang,
            );
            self.suppress_lv_events = false;
            lv_select_row(lv, lv_row);
            true
        }
    }

    pub unsafe fn toggle_all_restore_expand(&mut self) {
        let lang = self.lang;
        let has_expandable = self.restore.expandable.iter().any(|&b| b);
        if !has_expandable {
            // SAFETY: Shows informational dialog owned by main window when no items are expandable.
            unsafe {
                show_msg(
                    self.chrome(),
                    tr(lang, K::TitleTreeView),
                    tr(lang, K::MsgRestoreTreeNoExpand),
                    MB_ICONINFORMATION,
                );
            }
            return;
        }
        // SAFETY: Queries current ListView selection cleanly on GUI thread.
        let prev = unsafe {
            super::win32::lv_selected_row(self.ctrl.lv_restore)
                .and_then(|r| self.restore.rows.get(r).cloned())
        };
        let ids: Vec<String> = self
            .restore
            .snapshots
            .get(self.restore.active)
            .map(|s| s.manifest.items.iter().map(|e| e.id.clone()).collect())
            .unwrap_or_default();
        let any_collapsed = has_collapsed_expandable(
            &self.restore.expandable,
            ids.iter().map(|s| s.as_str()),
            &self.restore.expanded,
        );
        if any_collapsed {
            for (idx, id) in ids.iter().enumerate() {
                // SAFETY: Expands all non-encrypted restorable items.
                unsafe {
                    if self.ensure_restore_subitems(idx) {
                        self.restore.expanded.insert(id.clone());
                    }
                }
            }
        } else {
            self.restore.expanded.clear();
            for list in self.restore.tree.values_mut() {
                collapse_tree_nodes(list);
            }
        }
        // SAFETY: Rebuilds Restore ListView cleanly.
        unsafe {
            self.rebuild_restore_tree();
            if let Some(row_to_sel) = pick_row_after_rebuild(&self.restore.rows, prev.as_ref()) {
                lv_select_row(self.ctrl.lv_restore, row_to_sel);
            }
        }
    }

    pub unsafe fn set_all_restore_checks(&mut self, mode: i32) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let items: Vec<(String, bool)> = snap
            .manifest
            .items
            .iter()
            .map(|e| (e.id.clone(), e.restorable))
            .collect();
        for (i, (id, restorable)) in items.iter().enumerate() {
            let chk = match mode {
                0 => false,
                1 => true,
                _ => *restorable,
            };
            if let Some(slot) = self.restore.checked.get_mut(i) {
                *slot = chk;
            }
            if let Some(roots) = self.restore.tree.get_mut(id) {
                for r in roots.iter_mut() {
                    set_subtree_checked(r, chk);
                }
            }
        }
        // SAFETY: Rebuilds Restore ListView cleanly.
        unsafe {
            self.rebuild_restore_tree();
        }
    }

    pub unsafe fn on_restore_row_checked(&mut self, lv_row: usize, checked: bool) {
        let Some(row) = self.restore.rows.get(lv_row).cloned() else {
            return;
        };
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return;
        };
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let id = entry.id.clone();
        let (_, _, _, base_notes, _, base_tone) = snap.format_restore_row_lang(entry, lang);
        let lv = self.ctrl.lv_restore;
        // SAFETY: Synchronizes Restore checkbox hierarchy and tri-state visuals cleanly.
        unsafe {
            self.suppress_lv_events = true;
            lv_set_checked(lv, lv_row, checked);
            if row.path.is_empty() {
                if let Some(slot) = self.restore.checked.get_mut(entry_idx) {
                    *slot = checked;
                }
                if let Some(roots) = self.restore.tree.get_mut(&id) {
                    for r in roots.iter_mut() {
                        set_subtree_checked(r, checked);
                    }
                    sync_visible_subtree_checks(
                        lv,
                        &mut self.restore.rows,
                        roots,
                        lv_row,
                        checked,
                        lang,
                    );
                }
                if let Some(r) = self.restore.rows.get_mut(lv_row) {
                    r.col3_tone = base_tone;
                }
                lv_set_cell_text(lv, lv_row, 3, &base_notes);
            } else if let Some(roots) = self.restore.tree.get_mut(&id) {
                if let Some(target) = node_at_mut(roots, &row.path) {
                    set_subtree_checked(target, checked);
                    let (scope, tone) = node_scope_note_lang(target, lang);
                    if let Some(r) = self.restore.rows.get_mut(lv_row) {
                        r.col3_tone = tone;
                    }
                    lv_set_cell_text(lv, lv_row, 3, &scope);
                }
                sync_visible_subtree_checks(
                    lv,
                    &mut self.restore.rows,
                    roots,
                    lv_row,
                    checked,
                    lang,
                );
                if let Some(slot) = self.restore.checked.get_mut(entry_idx) {
                    sync_ancestor_checks(AncestorSyncCtx {
                        lv,
                        rows: &mut self.restore.rows,
                        roots,
                        root_checked: slot,
                        kind: row.kind,
                        child_path: &row.path,
                        base_note: &base_notes,
                        base_tone,
                        lang,
                    });
                }
            }
            self.suppress_lv_events = false;
            self.update_restore_summary();
        }
    }

    pub unsafe fn update_restore_summary(&self) {
        let lang = self.lang;
        // SAFETY: Updates Restore tab summary, snapshot info bar, empty-state visibility, and package picker text.
        unsafe {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                ShowWindow(self.ctrl.lv_restore, SW_HIDE);
                ShowWindow(self.ctrl.lbl_rs_empty_title, SW_SHOW);
                ShowWindow(self.ctrl.lbl_rs_empty_hint, SW_SHOW);
                ShowWindow(self.ctrl.btn_rs_winget, SW_HIDE);
                set_window_text(self.ctrl.lbl_rs_snap_meta, "");
                set_window_text(self.ctrl.lbl_rs_summary, tr(lang, K::NoSnapshotSelected));
                set_enabled(self.ctrl.btn_rs_snap_menu, false);
                set_enabled(self.ctrl.btn_rs_select, false);
                set_enabled(self.ctrl.btn_rs_winget, false);
                set_enabled(self.ctrl.btn_rs_run, false);
                return;
            };
            ShowWindow(self.ctrl.lv_restore, SW_SHOW);
            ShowWindow(self.ctrl.lbl_rs_empty_title, SW_HIDE);
            ShowWindow(self.ctrl.lbl_rs_empty_hint, SW_HIDE);
            let restorable_cnt = snap
                .manifest
                .items
                .iter()
                .enumerate()
                .filter(|(i, e)| {
                    e.restorable && self.restore.checked.get(*i).copied().unwrap_or(false)
                })
                .count();
            let total_pkg = snap.all_packages().len();
            let wg_sel = self.restore.package_keys.len();

            let meta = fmt_snapshot_meta(
                lang,
                &snap.manifest.created_at,
                &snap.manifest.hostname,
                &snap.manifest.username,
                snap.manifest.items.len(),
                snap.size_bytes,
                snap.encrypted,
            );
            set_window_text(self.ctrl.lbl_rs_snap_meta, &meta);
            set_window_text(
                self.ctrl.btn_rs_winget,
                &fmt_reinstall_btn(lang, wg_sel, total_pkg),
            );
            ShowWindow(
                self.ctrl.btn_rs_winget,
                if total_pkg > 0 { SW_SHOW } else { SW_HIDE },
            );
            set_enabled(self.ctrl.btn_rs_winget, !self.busy && total_pkg > 0);
            set_enabled(self.ctrl.btn_rs_snap_menu, !self.busy);
            set_enabled(self.ctrl.btn_rs_select, !self.busy);
            set_enabled(self.ctrl.btn_rs_run, !self.busy && restorable_cnt > 0);
            let txt = fmt_restore_summary(lang, restorable_cnt, &snap.display_name, snap.encrypted);
            set_window_text(self.ctrl.lbl_rs_summary, &txt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn matches_search_and_node_search_are_case_insensitive_and_recursive() {
        assert!(matches_search("", &["Anything"]));
        assert!(matches_search("ssh", &["OpenSSH Keys", "Dev"]));
        assert!(!matches_search("docker", &["OpenSSH Keys", "Dev"]));

        let mut parent = TreeNode::leaf("browsers", "Brave Browser", "2 profiles", 1);
        let child = TreeNode::leaf("prof2", "Profile 2 (Work)", "1 MB", 2);
        parent.children.push(child);
        let list = [parent];

        assert!(node_matches_search(&list, ""));
        assert!(node_matches_search(&list, "work"));
        assert!(node_matches_search(&list, "prof2"));
        assert!(!node_matches_search(&list, "firefox"));
    }

    #[test]
    fn parent_labels_and_tree_keys_format_consistently() {
        assert_eq!(format_parent_label(false, false, "Leaf"), "    Leaf");
        assert_eq!(format_parent_label(true, false, "Fold"), "▸  Fold");
        assert_eq!(format_parent_label(true, true, "Fold"), "▾  Fold");

        let ap = crate::runner::AppDataChoice {
            scope_roaming: true,
            folder: "Code".into(),
            badge: String::new(),
            checked: true,
            bytes: 0,
        };
        assert_eq!(appdata_tree_key(&ap), "ap::Roaming\\Code");
        assert_eq!(
            custom_tree_key(Path::new(r"D:\MyFolder")),
            "cu::d:\\myfolder"
        );
    }

    #[test]
    fn backup_filter_chips_match_categories_and_hide_missing() {
        assert!(backup_item_matches_filter(
            BackupFilter::All,
            false,
            false,
            false,
            "Browsers"
        ));
        assert!(!backup_item_matches_filter(
            BackupFilter::All,
            true,
            false,
            true,
            "Browsers"
        ));
        assert!(backup_item_matches_filter(
            BackupFilter::Found,
            false,
            true,
            false,
            "Dev"
        ));
        assert!(!backup_item_matches_filter(
            BackupFilter::Selected,
            false,
            true,
            false,
            "Dev"
        ));
        assert!(backup_item_matches_filter(
            BackupFilter::Browsers,
            false,
            true,
            true,
            "Browsers"
        ));
        assert!(backup_item_matches_filter(
            BackupFilter::System,
            false,
            true,
            false,
            "Network"
        ));
        assert!(backup_item_matches_filter(
            BackupFilter::Extra,
            false,
            true,
            false,
            "Gaming"
        ));
        assert!(!backup_item_matches_filter(
            BackupFilter::Extra,
            false,
            true,
            true,
            "Dev"
        ));
    }
}
