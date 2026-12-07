//! Shared UI state, control IDs, selection types, and UiPrefs persistence.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::UI::Controls::HIMAGELIST;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed, HICON, WNDPROC};

use crate::cng::zeroize_string;
use crate::discovery::{clean_root_input, SnapshotInfo};
use crate::i18n::{
    push_recent_root, save_ui_prefs, BackupProfile, Lang, SavedAppDataPref, UiPrefs,
};
use crate::runner::{AppDataChoice, CustomChoice, WorkerEvent};
use crate::targets::{ProbedItem, TreeNode};
use crate::theme::{CellTone, Theme};
use crate::win::CancelToken;

use super::controls::InputFrame;
use super::modal::DialogChrome;
use super::win32::get_window_text;

pub const ID_ROOT_EDIT: i32 = 101;
pub const ID_ROOT_BROWSE: i32 = 102;
pub const ID_ROOT_OPEN: i32 = 103;
pub const ID_TAB_MODE: i32 = 104;
pub const ID_THEME_TOGGLE: i32 = 105;
pub const ID_LANG_COMBO: i32 = 106;
pub const ID_UPDATE_CHECK: i32 = 107;
pub const ID_HELP_BTN: i32 = 108;
pub const ID_ROOT_HISTORY: i32 = 109;
pub const ID_PRIV_BTN: i32 = 110;

pub const ID_BK_REC: i32 = 201;
pub const ID_BK_ALL: i32 = 202;
pub const ID_BK_NONE: i32 = 203;
pub const ID_BK_RESCAN: i32 = 204;
pub const ID_BK_EXPAND: i32 = 205;
pub const ID_BK_APPDATA: i32 = 206;
pub const ID_BK_CUSTOM: i32 = 207;
pub const ID_BK_LIST: i32 = 208;
pub const ID_BK_SUMMARY: i32 = 209;
pub const ID_BK_RUN: i32 = 210;
pub const ID_BK_SEARCH: i32 = 211;
pub const ID_BK_DRY_RUN: i32 = 212;
pub const ID_BK_SEARCH_CLR: i32 = 213;
pub const ID_BK_FLT_ALL: i32 = 214;
pub const ID_BK_FLT_FOUND: i32 = 215;
pub const ID_BK_FLT_SELECTED: i32 = 216;
pub const ID_BK_FLT_BROWSERS: i32 = 217;
pub const ID_BK_FLT_DEV: i32 = 218;
pub const ID_BK_FLT_SYSTEM: i32 = 219;
pub const ID_BK_FLT_EXTRA: i32 = 220;
pub const ID_BK_HIDE_MISSING: i32 = 221;
pub const ID_BK_PROFILES: i32 = 222;

pub const ID_RS_COMBO: i32 = 301;
pub const ID_RS_REFRESH: i32 = 302;
pub const ID_RS_RESTORABLE: i32 = 303;
pub const ID_RS_ALL: i32 = 304;
pub const ID_RS_NONE: i32 = 305;
pub const ID_RS_EXPAND: i32 = 306;
pub const ID_RS_WINGET: i32 = 307;
pub const ID_RS_LIST: i32 = 308;
pub const ID_RS_SUMMARY: i32 = 309;
pub const ID_RS_RUN: i32 = 310;
pub const ID_RS_SEARCH: i32 = 311;
pub const ID_RS_VERIFY: i32 = 312;
pub const ID_RS_COMPARE: i32 = 313;
pub const ID_RS_SEARCH_CLR: i32 = 314;
pub const ID_RS_OPEN_SNAP: i32 = 315;
pub const ID_RS_ENC_DEC: i32 = 316;
pub const ID_RS_PRE_BACKUP: i32 = 317;

pub const ID_ADV_MODE: i32 = 411;
pub const ID_ADV_ENC_CHK: i32 = 412;
pub const ID_ADV_SET_PW: i32 = 413;
pub const ID_ADV_ENC_SNAP: i32 = 414;
pub const ID_ADV_DEC_SNAP: i32 = 415;
pub const ID_ADV_DEL_SNAP: i32 = 416;
pub const ID_ADV_FREQ: i32 = 417;
pub const ID_ADV_TIME: i32 = 418;
pub const ID_ADV_AUTO_MODE: i32 = 419;
pub const ID_ADV_KEEP: i32 = 420;
pub const ID_ADV_SCHED_SAVE: i32 = 421;
pub const ID_ADV_SCHED_RUN: i32 = 422;
pub const ID_ADV_SCHED_DEL: i32 = 423;
pub const ID_ADV_TOOLS_REF: i32 = 424;
pub const ID_ADV_OPEN_LOG: i32 = 425;
pub const ID_ADV_MIRROR_CHK: i32 = 426;
pub const ID_ADV_SYNC_SEL: i32 = 427;

pub const ID_PROGRESS: i32 = 401;
pub const ID_STATUS: i32 = 402;
pub const ID_LOG: i32 = 403;
pub const ID_CANCEL: i32 = 404;
pub const ID_LOG_COPY: i32 = 405;
pub const ID_LOG_CLEAR: i32 = 406;
pub const ID_LOG_SAVE: i32 = 407;
pub const ID_LOG_TOGGLE: i32 = 408;

pub const CTX_BK_TOGGLE: usize = 1001;
pub const CTX_BK_EXPAND: usize = 1002;
pub const CTX_BK_RUN_ONE: usize = 1003;
pub const CTX_BK_OPEN_SRC: usize = 1004;

pub const CTX_RS_TOGGLE: usize = 2001;
pub const CTX_RS_EXPAND: usize = 2002;
pub const CTX_RS_RUN_ONE: usize = 2003;
pub const CTX_RS_OPEN_BAK: usize = 2004;
pub const CTX_RS_OPEN_DST: usize = 2005;
pub const CTX_RS_EDIT_PATH: usize = 2006;
pub const CTX_RS_DELETE_ITEM: usize = 2007;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowKind {
    BuiltIn(usize),
    AppData(usize),
    Custom(usize),
}

impl RowKind {
    pub fn same_source(self, other: Self) -> bool {
        self == other
    }
}

#[derive(Clone)]
pub struct VisibleRow {
    pub kind: RowKind,
    pub path: Vec<usize>,
    pub col2_tone: CellTone,
    pub col3_tone: CellTone,
}

#[derive(Default)]
pub struct Controls {
    pub btn_priv: HWND,
    pub btn_help: HWND,
    pub btn_update: HWND,
    pub btn_theme: HWND,
    pub combo_lang: HWND,
    pub lbl_root: HWND,
    pub edit_root: HWND,
    pub btn_history: HWND,
    pub btn_browse: HWND,
    pub btn_open: HWND,
    pub tab: HWND,
    pub page_bk: HWND,
    pub page_rs: HWND,
    pub page_adv: HWND,

    pub btn_bk_rec: HWND,
    pub btn_bk_all: HWND,
    pub btn_bk_none: HWND,
    pub btn_bk_rescan: HWND,
    pub btn_bk_expand: HWND,
    pub edit_bk_search: HWND,
    pub btn_bk_search_clr: HWND,
    pub btn_bk_flt_all: HWND,
    pub btn_bk_flt_found: HWND,
    pub btn_bk_flt_selected: HWND,
    pub btn_bk_flt_browsers: HWND,
    pub btn_bk_flt_dev: HWND,
    pub btn_bk_flt_system: HWND,
    pub btn_bk_flt_extra: HWND,
    pub btn_bk_hide_missing: HWND,
    pub btn_bk_profiles: HWND,
    pub btn_bk_appdata: HWND,
    pub btn_bk_custom: HWND,
    pub lv_backup: HWND,
    pub lbl_bk_summary: HWND,
    pub btn_bk_dry_run: HWND,
    pub btn_bk_run: HWND,

    pub lbl_rs_snap: HWND,
    pub combo_rs_snap: HWND,
    pub edit_rs_search: HWND,
    pub btn_rs_search_clr: HWND,
    pub btn_rs_refresh: HWND,
    pub lbl_rs_snap_meta: HWND,
    pub btn_rs_open_snap: HWND,
    pub btn_rs_enc_dec: HWND,
    pub btn_rs_pre_backup: HWND,
    pub btn_rs_restorable: HWND,
    pub btn_rs_all: HWND,
    pub btn_rs_none: HWND,
    pub btn_rs_expand: HWND,
    pub btn_rs_verify: HWND,
    pub btn_rs_compare: HWND,
    pub btn_rs_winget: HWND,
    pub lv_restore: HWND,
    pub lbl_rs_summary: HWND,
    pub btn_rs_run: HWND,

    pub lbl_adv_hdr_sec: HWND,
    pub lbl_adv_mode: HWND,
    pub combo_adv_mode: HWND,
    pub chk_adv_mirror: HWND,
    pub chk_adv_enc: HWND,
    pub btn_adv_set_pw: HWND,
    pub lbl_adv_pw_stat: HWND,
    pub btn_adv_enc_snap: HWND,
    pub btn_adv_dec_snap: HWND,
    pub btn_adv_del_snap: HWND,
    pub lbl_adv_hdr_sched: HWND,
    pub lbl_adv_freq: HWND,
    pub combo_adv_freq: HWND,
    pub lbl_adv_time: HWND,
    pub edit_adv_time: HWND,
    pub lbl_adv_amode: HWND,
    pub combo_adv_amode: HWND,
    pub lbl_adv_keep: HWND,
    pub combo_adv_keep: HWND,
    pub btn_adv_sched_save: HWND,
    pub btn_adv_sched_run: HWND,
    pub btn_adv_sched_del: HWND,
    pub lbl_adv_sched_stat: HWND,
    pub lbl_adv_sync_info: HWND,
    pub btn_adv_sync_sel: HWND,
    pub lbl_adv_hdr_tools: HWND,
    pub lbl_adv_tools: HWND,
    pub btn_adv_tools_ref: HWND,
    pub btn_adv_open_log: HWND,

    pub progress: HWND,
    pub btn_cancel: HWND,
    pub lbl_status: HWND,
    pub btn_log_toggle: HWND,
    pub btn_log_copy: HWND,
    pub btn_log_clear: HWND,
    pub btn_log_save: HWND,
    pub edit_log: HWND,
}

impl Controls {
    pub fn bk_buttons(&self) -> [HWND; 10] {
        [
            self.btn_bk_rec,
            self.btn_bk_all,
            self.btn_bk_none,
            self.btn_bk_rescan,
            self.btn_bk_expand,
            self.edit_bk_search,
            self.btn_bk_appdata,
            self.btn_bk_custom,
            self.btn_bk_dry_run,
            self.btn_bk_run,
        ]
    }

    pub fn bk_filter_controls(&self) -> [HWND; 8] {
        [
            self.btn_bk_flt_all,
            self.btn_bk_flt_found,
            self.btn_bk_flt_selected,
            self.btn_bk_flt_browsers,
            self.btn_bk_flt_dev,
            self.btn_bk_flt_system,
            self.btn_bk_flt_extra,
            self.btn_bk_hide_missing,
        ]
    }

    pub fn rs_buttons(&self) -> [HWND; 10] {
        [
            self.btn_rs_refresh,
            self.edit_rs_search,
            self.btn_rs_restorable,
            self.btn_rs_all,
            self.btn_rs_none,
            self.btn_rs_expand,
            self.btn_rs_verify,
            self.btn_rs_compare,
            self.btn_rs_winget,
            self.btn_rs_run,
        ]
    }

    pub fn adv_controls(&self) -> [HWND; 24] {
        [
            self.lbl_adv_hdr_sec,
            self.lbl_adv_mode,
            self.combo_adv_mode,
            self.chk_adv_mirror,
            self.chk_adv_enc,
            self.btn_adv_set_pw,
            self.lbl_adv_pw_stat,
            self.btn_adv_enc_snap,
            self.btn_adv_dec_snap,
            self.btn_adv_del_snap,
            self.lbl_adv_hdr_sched,
            self.lbl_adv_freq,
            self.combo_adv_freq,
            self.lbl_adv_time,
            self.edit_adv_time,
            self.lbl_adv_amode,
            self.combo_adv_amode,
            self.lbl_adv_keep,
            self.combo_adv_keep,
            self.btn_adv_sched_save,
            self.btn_adv_sched_run,
            self.btn_adv_sched_del,
            self.lbl_adv_sched_stat,
            self.lbl_adv_hdr_tools,
        ]
    }

    pub fn adv_footer_controls(&self) -> [HWND; 3] {
        [
            self.lbl_adv_tools,
            self.btn_adv_tools_ref,
            self.btn_adv_open_log,
        ]
    }

    pub fn adv_headers(&self) -> [HWND; 3] {
        [
            self.lbl_adv_hdr_sec,
            self.lbl_adv_hdr_sched,
            self.lbl_adv_hdr_tools,
        ]
    }

    pub fn push_buttons(&self) -> [HWND; 28] {
        [
            self.btn_priv,
            self.btn_help,
            self.btn_update,
            self.btn_theme,
            self.btn_history,
            self.btn_browse,
            self.btn_open,
            self.btn_bk_rec,
            self.btn_bk_all,
            self.btn_bk_none,
            self.btn_bk_rescan,
            self.btn_bk_expand,
            self.btn_bk_search_clr,
            self.btn_bk_appdata,
            self.btn_bk_custom,
            self.btn_bk_dry_run,
            self.btn_bk_run,
            self.btn_rs_refresh,
            self.btn_rs_search_clr,
            self.btn_rs_restorable,
            self.btn_rs_all,
            self.btn_rs_none,
            self.btn_rs_expand,
            self.btn_rs_verify,
            self.btn_rs_compare,
            self.btn_rs_winget,
            self.btn_rs_run,
            self.btn_cancel,
        ]
    }

    pub fn extra_push_buttons(&self) -> [HWND; 12] {
        [
            self.btn_log_toggle,
            self.btn_log_copy,
            self.btn_log_clear,
            self.btn_log_save,
            self.btn_adv_set_pw,
            self.btn_adv_enc_snap,
            self.btn_adv_dec_snap,
            self.btn_adv_del_snap,
            self.btn_adv_sched_save,
            self.btn_adv_sched_run,
            self.btn_adv_sched_del,
            self.btn_adv_tools_ref,
        ]
    }

    pub fn phase3_buttons(&self) -> [HWND; 5] {
        [
            self.btn_bk_profiles,
            self.btn_rs_open_snap,
            self.btn_rs_enc_dec,
            self.btn_rs_pre_backup,
            self.btn_adv_sync_sel,
        ]
    }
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
}

#[derive(Default)]
pub struct AdvancedData {
    pub incremental: bool,
    pub mirror: bool,
    pub encrypt_enabled: bool,
    pub password: Option<String>,
    pub tools_checked: bool,
    pub tools_status: Option<(bool, bool, bool)>,
}

pub struct AppState {
    pub hwnd: HWND,
    pub hinst: HINSTANCE,
    pub icon_big: HICON,
    pub icon_small: HICON,
    pub font_ui: HFONT,
    pub font_bold: HFONT,
    pub font_mono: HFONT,
    pub theme: Theme,
    pub lang: Lang,
    pub chk_imls: [HIMAGELIST; 2],
    pub row_imls: [HIMAGELIST; 2],
    pub adv_cards: [RECT; 3],
    pub main_input_frames: Vec<InputFrame>,
    pub bk_input_frames: Vec<InputFrame>,
    pub rs_input_frames: Vec<InputFrame>,
    pub adv_input_frames: Vec<InputFrame>,
    pub log_card_rect: RECT,
    pub orig_tab_proc: WNDPROC,
    pub orig_lv_procs: [WNDPROC; 2],
    pub hover_tab: Option<i32>,
    pub hover_bk_row: Option<i32>,
    pub hover_rs_row: Option<i32>,
    pub cached_root_free: Option<u64>,
    pub dpi: u32,
    pub is_admin: bool,
    pub active_tab: i32,
    pub log_drawer_open: bool,
    pub has_unread_log_alert: bool,
    pub busy: bool,
    pub suppress_lv_events: bool,
    pub active_cancel: Option<CancelToken>,
    pub ctrl: Controls,
    pub backup: BackupData,
    pub restore: RestoreData,
    pub adv: AdvancedData,
    pub recent_roots: Vec<String>,
    pub tx: Sender<WorkerEvent>,
    pub rx: Receiver<WorkerEvent>,
    pub log_text: String,
}

impl AppState {
    pub fn chrome(&self) -> DialogChrome {
        DialogChrome {
            parent: self.hwnd,
            hinst: self.hinst,
            icon_big: self.icon_big,
            icon_small: self.icon_small,
            dpi: self.dpi,
            dark: self.theme.dark,
            lang: self.lang,
        }
    }

    pub fn record_recent_root(&mut self, root_str: &str) {
        push_recent_root(&mut self.recent_roots, root_str);
    }

    pub unsafe fn persist_ui_prefs(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: Reads current window bounds, zoomed state, and control text on the live GUI thread.
        unsafe {
            let maximized = IsZoomed(self.hwnd) != 0;
            let mut rc: RECT = std::mem::zeroed();
            let has_rect = !maximized && GetWindowRect(self.hwnd, &mut rc) != 0;
            let root_txt = clean_root_input(&get_window_text(self.ctrl.edit_root))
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
                dark_theme: self.theme.dark,
                window_x: if has_rect { Some(rc.left) } else { None },
                window_y: if has_rect { Some(rc.top) } else { None },
                window_w: if has_rect {
                    Some((rc.right - rc.left).max(480))
                } else {
                    None
                },
                window_h: if has_rect {
                    Some((rc.bottom - rc.top).max(360))
                } else {
                    None
                },
                maximized,
                active_tab: self.active_tab,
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
    }

    pub fn wipe_secrets(&mut self) {
        if let Some(ref mut pw) = self.adv.password {
            zeroize_string(pw);
        }
        self.adv.password = None;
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
