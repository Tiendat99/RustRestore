//! Shared GPUI application state, table row models, selection types, and UiPrefs persistence.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{SearchableVec, SelectItem, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::component::VirtualListScrollHandle;
use gpui_kit::gpui::{
    App, Context, Entity, FocusHandle, Image, SharedString, Window, WindowBounds,
};

use crate::cng::zeroize_string;
use crate::discovery::{clean_root_input, SnapshotInfo};
use crate::i18n::{
    push_recent_root, save_ui_prefs, tr, BackupProfile, Lang, SavedAppDataPref, UiPrefs, K,
};
use crate::runner::{AppDataChoice, CustomChoice, WorkerEvent};
use crate::targets::{ProbedItem, TreeNode};
use crate::theme::CellTone;
use crate::win::CancelToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub label: SharedString,
    pub value: usize,
}

impl SelectOption {
    pub fn new(label: impl Into<SharedString>, value: usize) -> Self {
        Self {
            label: label.into(),
            value,
        }
    }
}

impl SelectItem for SelectOption {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    BuiltIn(usize),
    AppData(usize),
    Custom(usize),
}

#[derive(Clone, Debug)]
pub struct VisibleRow {
    pub kind: RowKind,
    pub path: Vec<usize>,
    pub depth: u8,
    pub expandable: bool,
    pub expanded: bool,
    pub checked: bool,
    pub indeterminate: bool,
    pub label: SharedString,
    pub category: SharedString,
    pub category_id: SharedString,
    pub status: SharedString,
    pub status_tone: CellTone,
    pub details: SharedString,
    pub details_tone: CellTone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupSelectMode {
    Recommended,
    All,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreSelectMode {
    Restorable,
    All,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BackupFilter {
    #[default]
    All,
    Found,
    Selected,
    Browsers,
    Dev,
    System,
    Extra,
}

impl BackupFilter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Found,
        Self::Selected,
        Self::Browsers,
        Self::Dev,
        Self::System,
        Self::Extra,
    ];

    pub const fn label_key(self) -> K {
        match self {
            Self::All => K::FilterAll,
            Self::Found => K::FilterFound,
            Self::Selected => K::FilterSelected,
            Self::Browsers => K::FilterBrowsers,
            Self::Dev => K::FilterDev,
            Self::System => K::FilterSystem,
            Self::Extra => K::FilterExtra,
        }
    }
}

#[derive(Default)]
pub struct BackupData {
    pub probed: Vec<ProbedItem>,
    pub expandable: Vec<bool>,
    pub checked: Vec<bool>,
    pub expanded: HashSet<String>,
    pub tree: HashMap<String, Vec<TreeNode>>,
    pub rows: Vec<VisibleRow>,
    pub filter: BackupFilter,
    pub hide_missing: bool,
    pub appdata: Vec<AppDataChoice>,
    pub appdata_tree: HashMap<String, Vec<TreeNode>>,
    pub appdata_expanded: HashSet<String>,
    pub custom: Vec<CustomChoice>,
    pub custom_tree: HashMap<String, Vec<TreeNode>>,
    pub custom_expanded: HashSet<String>,
    pub pending_builtin_ids: Option<Vec<String>>,
    pub pending_appdata: Vec<SavedAppDataPref>,
    pub pending_excluded_subkeys: HashMap<String, Vec<String>>,
    pub profiles: Vec<BackupProfile>,
}

#[derive(Default)]
pub struct RestoreData {
    pub snapshots: Vec<SnapshotInfo>,
    pub active: usize,
    pub expandable: Vec<bool>,
    pub checked: Vec<bool>,
    pub expanded: HashSet<String>,
    pub tree: HashMap<String, Vec<TreeNode>>,
    pub rows: Vec<VisibleRow>,
    pub package_keys: Vec<String>,
    pub last_root: String,
    pub snap_meta: String,
    pub summary_text: String,
}

pub struct AdvancedData {
    pub incremental: bool,
    pub mirror: bool,
    pub encrypt_enabled: bool,
    pub password: Option<String>,
    pub dpapi_saved: bool,
    pub freq_idx: usize,
    pub weekly_day: u8,
    pub amode_idx: usize,
    pub keep_idx: usize,
    pub sched_status: String,
    pub tools_checked: bool,
    pub tools_status: Option<(bool, bool, bool)>,
}

impl Default for AdvancedData {
    fn default() -> Self {
        Self {
            incremental: true,
            mirror: false,
            encrypt_enabled: false,
            password: None,
            dpapi_saved: false,
            freq_idx: 0,
            weekly_day: 0,
            amode_idx: 0,
            keep_idx: 2,
            sched_status: String::new(),
            tools_checked: false,
            tools_status: None,
        }
    }
}

pub struct RustRestoreApp {
    pub focus_handle: FocusHandle,
    pub brand_icon: Arc<Image>,
    pub theme_dark: bool,
    pub lang: Lang,
    pub is_admin: bool,
    pub active_tab: usize,
    pub log_drawer_open: bool,
    pub has_unread_log_alert: bool,
    pub busy: bool,
    pub active_cancel: Option<CancelToken>,
    pub progress_pct: f32,
    pub progress_indeterminate: bool,
    pub status_text: String,

    pub cached_root_free: Option<u64>,
    pub bk_summary_text: String,
    pub bk_sync_summary: String,
    pub bk_selected_count: usize,
    pub drag_over_backup: bool,
    pub drag_over_root: bool,

    pub edit_root: Entity<InputState>,
    pub edit_bk_search: Entity<InputState>,
    pub edit_rs_search: Entity<InputState>,
    pub edit_adv_time: Entity<InputState>,

    pub select_rs_snap: Entity<SelectState<SearchableVec<SelectOption>>>,
    pub select_adv_freq: Entity<SelectState<SearchableVec<SelectOption>>>,
    pub select_adv_day: Entity<SelectState<SearchableVec<SelectOption>>>,
    pub select_adv_amode: Entity<SelectState<SearchableVec<SelectOption>>>,
    pub select_adv_keep: Entity<SelectState<SearchableVec<SelectOption>>>,

    pub bk_scroll: VirtualListScrollHandle,
    pub rs_scroll: VirtualListScrollHandle,
    pub log_scroll: VirtualListScrollHandle,

    pub bk_selected_row: Option<usize>,
    pub rs_selected_row: Option<usize>,

    pub backup: BackupData,
    pub restore: RestoreData,
    pub adv: AdvancedData,
    pub recent_roots: Vec<String>,
    pub tx: Sender<WorkerEvent>,
    pub log_lines: Vec<String>,
}

impl RustRestoreApp {
    pub fn record_recent_root(&mut self, root_str: &str) {
        push_recent_root(&mut self.recent_roots, root_str);
    }

    pub fn wipe_secrets(&mut self) {
        if let Some(ref mut pw) = self.adv.password {
            zeroize_string(pw);
        }
        self.adv.password = None;
    }

    pub fn log_text_joined(&self) -> String {
        self.log_lines.join("\n")
    }

    pub fn append_log(&mut self, line: impl AsRef<str>) {
        let s = line.as_ref();
        for part in s.lines() {
            if !self.log_drawer_open
                && (part.contains("ERROR") || part.contains("WARN") || part.contains("FAILED"))
            {
                self.has_unread_log_alert = true;
            }
            self.log_lines.push(part.to_string());
        }
        if self.log_lines.len() > 2_000 {
            let drain = self.log_lines.len() - 2_000;
            self.log_lines.drain(..drain);
        }
        self.log_scroll.scroll_to_bottom();
    }

    pub fn clear_log(&mut self) {
        self.log_lines.clear();
        self.has_unread_log_alert = false;
        if !self.busy {
            self.status_text = tr(self.lang, K::Ready).to_string();
        }
    }

    pub fn root_input_text(&self, cx: &App) -> String {
        self.edit_root.read(cx).value().to_string()
    }

    pub fn bk_search_query(&self, cx: &App) -> String {
        self.edit_bk_search
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase()
    }

    pub fn rs_search_query(&self, cx: &App) -> String {
        self.edit_rs_search
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase()
    }

    pub fn persist_ui_prefs(&mut self, window: Option<&Window>, cx: &App) {
        let (window_x, window_y, window_w, window_h, maximized) = match window {
            Some(win) => {
                let wb = win.window_bounds();
                match wb {
                    WindowBounds::Windowed(b) => (
                        Some(f32::from(b.origin.x).round() as i32),
                        Some(f32::from(b.origin.y).round() as i32),
                        Some((f32::from(b.size.width).round() as i32).max(480)),
                        Some((f32::from(b.size.height).round() as i32).max(360)),
                        false,
                    ),
                    WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (
                        Some(f32::from(b.origin.x).round() as i32),
                        Some(f32::from(b.origin.y).round() as i32),
                        Some((f32::from(b.size.width).round() as i32).max(480)),
                        Some((f32::from(b.size.height).round() as i32).max(360)),
                        true,
                    ),
                }
            }
            None => (None, None, None, None, false),
        };

        let root_txt = clean_root_input(&self.root_input_text(cx))
            .to_string_lossy()
            .to_string();
        if !root_txt.is_empty() {
            push_recent_root(&mut self.recent_roots, &root_txt);
        }

        let selected_builtin_ids = if !self.backup.probed.is_empty() {
            Some(
                self.backup
                    .probed
                    .iter()
                    .zip(self.backup.checked.iter().copied())
                    .filter(|&(_, chk)| chk)
                    .map(|(p, _)| p.item.id.clone())
                    .collect(),
            )
        } else {
            self.backup.pending_builtin_ids.clone()
        };

        let saved_appdata = if !self.backup.appdata.is_empty() {
            self.backup
                .appdata
                .iter()
                .filter(|a| a.checked)
                .map(|a| SavedAppDataPref {
                    scope_roaming: a.scope_roaming,
                    folder: a.folder.clone(),
                })
                .collect()
        } else {
            self.backup.pending_appdata.clone()
        };

        let saved_custom_paths: Vec<String> = self
            .backup
            .custom
            .iter()
            .map(|c| c.path.to_string_lossy().to_string())
            .collect();

        let mut excluded_subkeys = self.backup.pending_excluded_subkeys.clone();
        for (k, roots) in self
            .backup
            .tree
            .iter()
            .chain(self.backup.appdata_tree.iter())
            .chain(self.backup.custom_tree.iter())
        {
            let mut unchecked = Vec::new();
            collect_unchecked_keys(roots, &mut unchecked);
            if unchecked.is_empty() {
                excluded_subkeys.remove(k);
            } else {
                excluded_subkeys.insert(k.clone(), unchecked);
            }
        }

        let prefs = UiPrefs {
            language: self.lang.code().to_string(),
            dark_theme: self.theme_dark,
            window_x,
            window_y,
            window_w,
            window_h,
            maximized,
            active_tab: self.active_tab as i32,
            last_root: root_txt,
            recent_roots: self.recent_roots.clone(),
            incremental: self.adv.incremental,
            mirror: self.adv.mirror,
            encrypt_enabled: self.adv.encrypt_enabled,
            log_drawer_open: self.log_drawer_open,
            hide_missing: self.backup.hide_missing,
            selected_builtin_ids,
            saved_appdata,
            saved_custom_paths,
            excluded_subkeys,
            profiles: self.backup.profiles.clone(),
        };
        save_ui_prefs(&prefs);
    }

    pub fn sync_select_items(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let freq_items = vec![
            SelectOption::new(tr(lang, K::FreqDaily), 0),
            SelectOption::new(tr(lang, K::FreqWeekly), 1),
            SelectOption::new(tr(lang, K::FreqOnLogon), 2),
        ];
        self.select_adv_freq.update(cx, |sel, cx| {
            sel.set_items(SearchableVec::new(freq_items), window, cx);
            sel.set_selected_index(Some(IndexPath::new(self.adv.freq_idx.min(2))), window, cx);
        });

        let day_items: Vec<SelectOption> = (0..7u8)
            .map(|d| SelectOption::new(crate::i18n::weekday_label(lang, d), d as usize))
            .collect();
        self.select_adv_day.update(cx, |sel, cx| {
            sel.set_items(SearchableVec::new(day_items), window, cx);
            sel.set_selected_index(
                Some(IndexPath::new(self.adv.weekly_day.min(6) as usize)),
                window,
                cx,
            );
        });

        let amode_items = vec![
            SelectOption::new(tr(lang, K::AutoIncRec), 0),
            SelectOption::new(tr(lang, K::AutoSnapshot), 1),
        ];
        self.select_adv_amode.update(cx, |sel, cx| {
            sel.set_items(SearchableVec::new(amode_items), window, cx);
            sel.set_selected_index(Some(IndexPath::new(self.adv.amode_idx.min(1))), window, cx);
        });

        let keep_items = vec![
            SelectOption::new(tr(lang, K::KeepAll), 0),
            SelectOption::new(tr(lang, K::Keep3), 1),
            SelectOption::new(tr(lang, K::Keep5), 2),
            SelectOption::new(tr(lang, K::Keep10), 3),
        ];
        self.select_adv_keep.update(cx, |sel, cx| {
            sel.set_items(SearchableVec::new(keep_items), window, cx);
            sel.set_selected_index(Some(IndexPath::new(self.adv.keep_idx.min(3))), window, cx);
        });

        self.edit_root.update(cx, |inp, cx| {
            inp.set_placeholder(tr(lang, K::RootCue), window, cx);
        });
        self.edit_bk_search.update(cx, |inp, cx| {
            inp.set_placeholder(tr(lang, K::SearchCue), window, cx);
        });
        self.edit_rs_search.update(cx, |inp, cx| {
            inp.set_placeholder(tr(lang, K::SearchCue), window, cx);
        });
    }
}

fn collect_unchecked_keys(nodes: &[TreeNode], out: &mut Vec<String>) {
    for n in nodes {
        if !n.checked {
            out.push(n.key.clone());
        } else if !n.children.is_empty() {
            collect_unchecked_keys(&n.children, out);
        }
    }
}
