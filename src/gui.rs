use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use anyhow::Result;
use windows_sys::Win32::Foundation::{
    GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, InvalidateRect,
    ScreenToClient, SetBkColor, SetBkMode, SetTextColor, FW_BOLD, FW_NORMAL, HDC, HFONT,
    PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX, SS_RIGHT};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, VK_LEFT, VK_RIGHT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::discovery::{
    clean_root_input, delete_entry_from_snapshot_lang, delete_snapshot_dir_lang,
    discover_snapshots, resolve_default_backup_root, update_custom_entry_target_lang, SnapshotInfo,
};
use crate::i18n::{
    builtin_item_texts, fmt_appdata_btn, fmt_auto_scheduled_msg, fmt_backup_summary,
    fmt_cli_tools_status, fmt_confirm_backup, fmt_confirm_delete_item, fmt_confirm_delete_snap,
    fmt_custom_btn, fmt_decrypt_snap_prompt, fmt_edit_target_prompt, fmt_encrypt_snap_prompt,
    fmt_log_deleted_item, fmt_log_deleted_snap, fmt_log_starting_backup, fmt_log_starting_restore,
    fmt_log_updated_target, fmt_reinstall_btn, fmt_restore_summary, fmt_sched_ok_log,
    fmt_scope_level, fmt_scope_partial, fmt_scope_partial_subitems, fmt_scope_selected,
    fmt_scope_subitems, fmt_unlock_snap_prompt, fmt_update_available_prompt,
    fmt_update_check_failed, fmt_update_failed_msg, fmt_update_no_releases,
    fmt_update_restarting_log, fmt_update_up_to_date, load_or_detect_lang, save_ui_lang, tr, Lang,
    K,
};
use crate::items::{
    build_builtin_items, collect_tree_selection, expand_tree_node_children_lang,
    has_expandable_subitems, has_restore_subitems, probe_all_lang, probe_item_children_lang,
    probe_restore_children_lang, EntryKind, ManifestEntry, ProbedItem, TreeNode,
};
use crate::modal::{
    ask_yes_no, create_ctrl, get_window_text, init_listview_columns, lv_add_row, lv_is_checked,
    lv_set_checked, make_font, measure_text_width, prompt_password_dialog, prompt_text_dialog,
    register_modal_class, sc, set_window_text, show_checklist_dialog, show_msg, ChecklistRow,
};
use crate::runner::{
    build_restore_warning_lang, collect_backup_selection, collect_restore_entries,
    normalize_backup_target_root, scan_appdata_choices, spawn_backup_worker, spawn_restore_worker,
    spawn_snapshot_crypto_worker, AppDataChoice, BackupOptions, BackupSelection, CustomChoice,
    RestoreOptions, WorkerEvent, WM_APP_WORKER,
};
use crate::schedule::{
    default_config_path, execute_auto_backup_with_config_lang, load_auto_config,
    query_scheduled_task_status_lang, register_scheduled_task_lang, save_auto_config,
    unregister_scheduled_task, validate_hhmm_lang, AutoBackupConfig, SavedAppData,
    ScheduleFrequency, AUTO_LOG_FILENAME,
};
use crate::theme::{
    apply_listview_theme, apply_progress_theme, apply_window_dark_mode, draw_owner_button_with_bg,
    draw_owner_checkbox, force_redraw_tree, handle_header_customdraw, handle_listview_customdraw,
    paint_tab_control, set_window_theme, CellTone, Theme,
};
use crate::updater::{
    spawn_apply_update_worker, spawn_check_update_worker, verify_dir_writable, CheckOutcome,
    CURRENT_VERSION,
};
use crate::win::{
    appdata_local, appdata_roaming, browse_folder, from_wide_buf, has_choco, has_scoop, has_winget,
    is_admin, local_timestamps, open_in_explorer, remap_user_path, to_wide, user_profile,
};

const ID_ROOT_EDIT: i32 = 101;
const ID_ROOT_BROWSE: i32 = 102;
const ID_ROOT_OPEN: i32 = 103;
const ID_TAB_MODE: i32 = 104;
const ID_THEME_TOGGLE: i32 = 105;
const ID_LANG_COMBO: i32 = 106;
const ID_UPDATE_CHECK: i32 = 107;

const ID_BK_REC: i32 = 201;
const ID_BK_ALL: i32 = 202;
const ID_BK_NONE: i32 = 203;
const ID_BK_RESCAN: i32 = 204;
const ID_BK_EXPAND: i32 = 205;
const ID_BK_APPDATA: i32 = 206;
const ID_BK_CUSTOM: i32 = 207;
const ID_BK_LIST: i32 = 208;
const ID_BK_SUMMARY: i32 = 209;
const ID_BK_RUN: i32 = 210;

const ID_RS_COMBO: i32 = 301;
const ID_RS_REFRESH: i32 = 302;
const ID_RS_RESTORABLE: i32 = 303;
const ID_RS_ALL: i32 = 304;
const ID_RS_NONE: i32 = 305;
const ID_RS_EXPAND: i32 = 306;
const ID_RS_WINGET: i32 = 307;
const ID_RS_LIST: i32 = 308;
const ID_RS_SUMMARY: i32 = 309;
const ID_RS_RUN: i32 = 310;

const ID_ADV_MODE: i32 = 411;
const ID_ADV_ENC_CHK: i32 = 412;
const ID_ADV_SET_PW: i32 = 413;
const ID_ADV_ENC_SNAP: i32 = 414;
const ID_ADV_DEC_SNAP: i32 = 415;
const ID_ADV_DEL_SNAP: i32 = 416;
const ID_ADV_FREQ: i32 = 417;
const ID_ADV_TIME: i32 = 418;
const ID_ADV_AUTO_MODE: i32 = 419;
const ID_ADV_KEEP: i32 = 420;
const ID_ADV_SCHED_SAVE: i32 = 421;
const ID_ADV_SCHED_RUN: i32 = 422;
const ID_ADV_SCHED_DEL: i32 = 423;
const ID_ADV_TOOLS_REF: i32 = 424;
const ID_ADV_OPEN_LOG: i32 = 425;

const ID_PROGRESS: i32 = 401;
const ID_STATUS: i32 = 402;
const ID_LOG: i32 = 403;

const CTX_BK_TOGGLE: usize = 1001;
const CTX_BK_EXPAND: usize = 1002;
const CTX_BK_RUN_ONE: usize = 1003;
const CTX_BK_OPEN_SRC: usize = 1004;

const CTX_RS_TOGGLE: usize = 2001;
const CTX_RS_EXPAND: usize = 2002;
const CTX_RS_RUN_ONE: usize = 2003;
const CTX_RS_OPEN_BAK: usize = 2004;
const CTX_RS_OPEN_DST: usize = 2005;
const CTX_RS_EDIT_PATH: usize = 2006;
const CTX_RS_DELETE_ITEM: usize = 2007;

#[derive(Clone, Debug, PartialEq, Eq)]
struct VisibleRow {
    root_idx: usize,
    path: Vec<usize>,
    col2_tone: CellTone,
    col3_tone: CellTone,
}

struct Controls {
    lbl_priv: HWND,
    btn_update: HWND,
    btn_theme: HWND,
    combo_lang: HWND,
    lbl_root: HWND,
    edit_root: HWND,
    btn_browse: HWND,
    btn_open: HWND,
    tab: HWND,

    page_bk: HWND,
    page_rs: HWND,
    page_adv: HWND,

    // Tab 0: Backup (children of page_bk)
    btn_bk_rec: HWND,
    btn_bk_all: HWND,
    btn_bk_none: HWND,
    btn_bk_rescan: HWND,
    btn_bk_expand: HWND,
    btn_bk_appdata: HWND,
    btn_bk_custom: HWND,
    lv_backup: HWND,
    lbl_bk_summary: HWND,
    btn_bk_run: HWND,

    // Tab 1: Restore (children of page_rs)
    lbl_rs_snap: HWND,
    combo_rs_snap: HWND,
    btn_rs_refresh: HWND,
    btn_rs_restorable: HWND,
    btn_rs_all: HWND,
    btn_rs_none: HWND,
    btn_rs_expand: HWND,
    btn_rs_winget: HWND,
    lv_restore: HWND,
    lbl_rs_summary: HWND,
    btn_rs_run: HWND,

    // Tab 2: Advanced (children of page_adv)
    lbl_adv_hdr_sec: HWND,
    lbl_adv_mode: HWND,
    combo_adv_mode: HWND,
    chk_adv_enc: HWND,
    btn_adv_set_pw: HWND,
    lbl_adv_pw_stat: HWND,
    btn_adv_enc_snap: HWND,
    btn_adv_dec_snap: HWND,
    btn_adv_del_snap: HWND,

    lbl_adv_hdr_sched: HWND,
    lbl_adv_freq: HWND,
    combo_adv_freq: HWND,
    lbl_adv_time: HWND,
    edit_adv_time: HWND,
    lbl_adv_amode: HWND,
    combo_adv_amode: HWND,
    lbl_adv_keep: HWND,
    combo_adv_keep: HWND,
    btn_adv_sched_save: HWND,
    btn_adv_sched_run: HWND,
    btn_adv_sched_del: HWND,
    lbl_adv_sched_stat: HWND,

    lbl_adv_hdr_tools: HWND,
    lbl_adv_tools: HWND,
    btn_adv_tools_ref: HWND,
    btn_adv_open_log: HWND,

    progress: HWND,
    lbl_status: HWND,
    edit_log: HWND,
}

impl Controls {
    fn bk_buttons(&self) -> [HWND; 8] {
        [
            self.btn_bk_rec,
            self.btn_bk_all,
            self.btn_bk_none,
            self.btn_bk_rescan,
            self.btn_bk_expand,
            self.btn_bk_appdata,
            self.btn_bk_custom,
            self.btn_bk_run,
        ]
    }

    fn rs_buttons(&self) -> [HWND; 7] {
        [
            self.btn_rs_refresh,
            self.btn_rs_restorable,
            self.btn_rs_all,
            self.btn_rs_none,
            self.btn_rs_expand,
            self.btn_rs_winget,
            self.btn_rs_run,
        ]
    }

    fn adv_controls(&self) -> [HWND; 23] {
        [
            self.lbl_adv_mode,
            self.combo_adv_mode,
            self.chk_adv_enc,
            self.btn_adv_set_pw,
            self.lbl_adv_pw_stat,
            self.btn_adv_enc_snap,
            self.btn_adv_dec_snap,
            self.btn_adv_del_snap,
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
            self.lbl_adv_tools,
            self.btn_adv_tools_ref,
            self.btn_adv_open_log,
        ]
    }

    fn adv_headers(&self) -> [HWND; 3] {
        [
            self.lbl_adv_hdr_sec,
            self.lbl_adv_hdr_sched,
            self.lbl_adv_hdr_tools,
        ]
    }
}

#[derive(Default)]
struct BackupData {
    probed: Vec<ProbedItem>,
    expandable: Vec<bool>,
    checked: Vec<bool>,
    expanded: HashSet<String>,
    tree: HashMap<String, Vec<TreeNode>>,
    rows: Vec<VisibleRow>,
    appdata: Vec<AppDataChoice>,
    custom: Vec<CustomChoice>,
}

#[derive(Default)]
struct RestoreData {
    snapshots: Vec<SnapshotInfo>,
    active: usize,
    expandable: Vec<bool>,
    checked: Vec<bool>,
    expanded: HashSet<String>,
    tree: HashMap<String, Vec<TreeNode>>,
    rows: Vec<VisibleRow>,
    package_keys: Vec<String>,
    last_root: String,
}

#[derive(Default)]
struct AdvancedData {
    incremental: bool,
    encrypt_enabled: bool,
    password: Option<String>,
    tools_checked: bool,
    tools_status: Option<(bool, bool, bool)>,
}

struct AppState {
    hwnd: HWND,
    hinst: HINSTANCE,
    icon_big: HICON,
    icon_small: HICON,
    font_ui: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
    theme: Theme,
    lang: Lang,
    chk_imls: [HIMAGELIST; 2],
    adv_cards: [RECT; 3],
    orig_tab_proc: WNDPROC,
    orig_lv_procs: [WNDPROC; 2],
    dpi: u32,
    is_admin: bool,
    active_tab: i32,
    busy: bool,
    suppress_lv_events: bool,
    ctrl: Controls,
    backup: BackupData,
    restore: RestoreData,
    adv: AdvancedData,
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    log_text: String,
}

pub fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES
                | ICC_PROGRESS_CLASS
                | ICC_TAB_CLASSES
                | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(std::ptr::null());
        let big_sz = GetSystemMetrics(SM_CXICON).max(32);
        let small_sz = GetSystemMetrics(SM_CXSMICON).max(16);
        let (icon_big, icon_small) = (load_app_icon(hinst, big_sz), load_app_icon(hinst, small_sz));

        let class_name = to_wide("RustRestoreMainWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(main_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon_big,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: icon_small,
        };
        if RegisterClassExW(&wc) == 0 {
            anyhow::bail!("RegisterClassExW failed: {}", GetLastError());
        }

        let page_cls = to_wide("RustRestoreTabPage");
        let pwc = WNDCLASSEXW {
            lpfnWndProc: Some(tab_page_wnd_proc),
            hbrBackground: std::ptr::null_mut(),
            lpszClassName: page_cls.as_ptr(),
            ..wc
        };
        if RegisterClassExW(&pwc) == 0 {
            anyhow::bail!("RegisterClassExW(TabPage) failed: {}", GetLastError());
        }

        register_modal_class(hinst, icon_big, icon_small);

        let (tx, rx) = mpsc::channel();
        let zero_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let initial_lang = load_or_detect_lang();
        let mut state = Box::new(AppState {
            hwnd: std::ptr::null_mut(),
            hinst,
            icon_big,
            icon_small,
            font_ui: std::ptr::null_mut(),
            font_bold: std::ptr::null_mut(),
            font_mono: std::ptr::null_mut(),
            theme: Theme::new(true),
            lang: initial_lang,
            chk_imls: [0; 2],
            adv_cards: [zero_rect; 3],
            orig_tab_proc: None,
            orig_lv_procs: [None; 2],
            dpi: 96,
            is_admin: is_admin(),
            active_tab: 0,
            busy: false,
            suppress_lv_events: false,
            ctrl: std::mem::zeroed(),
            backup: BackupData::default(),
            restore: RestoreData::default(),
            adv: AdvancedData::default(),
            tx,
            rx,
            log_text: String::new(),
        });

        let (scr_w, scr_h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let (init_w, init_h) = (1120.min(scr_w - 20), 740.min(scr_h - 40));
        let (x, y) = (
            ((scr_w - init_w) / 2).max(20),
            ((scr_h - init_h) / 2).max(20),
        );
        let title = to_wide(tr(initial_lang, K::MainWindowTitle));
        let state_ptr = (&mut *state as *mut AppState) as *const _;
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            init_w,
            init_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            state_ptr,
        );
        if hwnd.is_null() {
            anyhow::bail!("CreateWindowExW failed: {}", GetLastError());
        }

        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 && dpi != 96 {
            state.dpi = dpi;
            let (sw, sh) = (
                sc(init_w, dpi).min(scr_w - 20),
                sc(init_h, dpi).min(scr_h - 40),
            );
            let (sx, sy) = (((scr_w - sw) / 2).max(10), ((scr_h - sh) / 2).max(10));
            MoveWindow(hwnd, sx, sy, sw, sh, 1);
            rebuild_fonts(&mut state);
            state.layout();
            state.apply_theme();
        }

        SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_big as LPARAM);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_small as LPARAM);
        ShowWindow(hwnd, SW_SHOW);

        state.populate_backup_scan();
        state.refresh_snapshots();
        state.load_advanced_defaults();
        state.update_tab_visibility();
        state.append_log(tr(state.lang, K::StartupLogTip));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for iml in state.chk_imls {
            if iml != 0 {
                ImageList_Destroy(iml);
            }
        }
        delete_fonts(&state);
    }
    Ok(())
}

unsafe fn load_app_icon(hinst: HINSTANCE, size: i32) -> HICON {
    let id = std::ptr::without_provenance::<u16>(1);
    LoadImageW(hinst, id, IMAGE_ICON, size, size, 0) as HICON
}

unsafe fn set_enabled(h: HWND, en: bool) {
    EnableWindow(h, i32::from(en));
}

unsafe fn add_combo_items(cb: HWND, items: &[&str], selected: usize) {
    SendMessageW(cb, CB_RESETCONTENT, 0, 0);
    for item in items {
        let w = to_wide(item);
        SendMessageW(cb, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
    }
    SendMessageW(cb, CB_SETCURSEL, selected as WPARAM, 0);
}

unsafe fn create_tab_page(parent: HWND, hinst: HINSTANCE, visible: bool) -> HWND {
    let cls = to_wide("RustRestoreTabPage");
    let vis = if visible { WS_VISIBLE } else { 0 };
    CreateWindowExW(
        WS_EX_CONTROLPARENT,
        cls.as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | vis,
        0,
        0,
        100,
        100,
        parent,
        std::ptr::null_mut(),
        hinst,
        std::ptr::null(),
    )
}

unsafe fn lv_selected_row(lv: HWND) -> Option<usize> {
    let idx = SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM);
    if idx >= 0 {
        Some(idx as usize)
    } else {
        None
    }
}

unsafe fn lv_hit_row(lv: HWND, screen_pt: POINT) -> Option<usize> {
    let mut pt = screen_pt;
    ScreenToClient(lv, &mut pt);
    let mut hti: LVHITTESTINFO = std::mem::zeroed();
    hti.pt = pt;
    let idx = SendMessageW(lv, LVM_HITTEST, 0, &mut hti as *mut _ as LPARAM);
    if idx >= 0 {
        Some(idx as usize)
    } else {
        lv_selected_row(lv)
    }
}

unsafe fn lv_set_cell_text(lv: HWND, row: usize, sub: i32, text: &str) {
    let tw = to_wide(text);
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: row as i32,
        iSubItem: sub,
        state: 0,
        stateMask: 0,
        pszText: tw.as_ptr() as *mut u16,
        cchTextMax: 0,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: std::ptr::null_mut(),
        piColFmt: std::ptr::null_mut(),
        iGroup: 0,
    };
    SendMessageW(
        lv,
        LVM_SETITEMTEXTW,
        row as WPARAM,
        &item as *const _ as LPARAM,
    );
}

unsafe fn lv_select_row(lv: HWND, row: usize) {
    let item = LVITEMW {
        mask: LVIF_STATE,
        iItem: row as i32,
        iSubItem: 0,
        state: LVIS_SELECTED | LVIS_FOCUSED,
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        pszText: std::ptr::null_mut(),
        cchTextMax: 0,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: std::ptr::null_mut(),
        piColFmt: std::ptr::null_mut(),
        iGroup: 0,
    };
    SendMessageW(
        lv,
        LVM_SETITEMSTATE,
        row as WPARAM,
        &item as *const _ as LPARAM,
    );
    SendMessageW(lv, LVM_ENSUREVISIBLE, row as WPARAM, 0);
}

unsafe fn lv_get_cell_text(lv: HWND, row: i32, sub_item: i32) -> String {
    let mut buf = [0u16; 512];
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: row,
        iSubItem: sub_item,
        state: 0,
        stateMask: 0,
        pszText: buf.as_mut_ptr(),
        cchTextMax: buf.len() as i32,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: std::ptr::null_mut(),
        piColFmt: std::ptr::null_mut(),
        iGroup: 0,
    };
    SendMessageW(
        lv,
        LVM_GETITEMTEXTW,
        row as WPARAM,
        &item as *const _ as LPARAM,
    );
    from_wide_buf(&buf)
}

unsafe fn is_chevron_click(lv: HWND, row: i32, sub_item: i32, pt_action: POINT, dpi: u32) -> bool {
    if row < 0 || sub_item != 0 {
        return false;
    }
    let text = lv_get_cell_text(lv, row, 0);
    let Some(pos) = text.find('▸').or_else(|| text.find('▾')) else {
        return false;
    };
    let mut rc: RECT = std::mem::zeroed();
    rc.left = LVIR_LABEL as i32;
    if SendMessageW(
        lv,
        LVM_GETITEMRECT,
        row as WPARAM,
        &mut rc as *mut _ as LPARAM,
    ) == 0
    {
        return false;
    }
    let prefix_w = if pos == 0 {
        0
    } else {
        let pw = to_wide(&text[..pos]);
        SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, pw.as_ptr() as LPARAM) as i32
    };
    let chev_x = rc.left + prefix_w;
    let left_pad = if pos == 0 { 0 } else { sc(6, dpi) };
    pt_action.x >= chev_x - left_pad && pt_action.x <= chev_x + sc(24, dpi)
}

unsafe fn delete_fonts(state: &AppState) {
    for font in [state.font_ui, state.font_bold, state.font_mono] {
        if !font.is_null() {
            DeleteObject(font);
        }
    }
}

unsafe fn rebuild_fonts(state: &mut AppState) {
    delete_fonts(state);
    state.font_ui = make_font("Segoe UI", 9, FW_NORMAL, state.dpi);
    state.font_bold = make_font("Segoe UI", 10, FW_BOLD, state.dpi);
    state.font_mono = make_font("Segoe UI", 9, FW_NORMAL, state.dpi);

    let c = &state.ctrl;
    let extra = [
        c.lbl_priv,
        c.btn_update,
        c.btn_theme,
        c.combo_lang,
        c.lbl_root,
        c.edit_root,
        c.btn_browse,
        c.btn_open,
        c.tab,
        c.lbl_status,
        c.lv_backup,
        c.lbl_bk_summary,
        c.lbl_rs_snap,
        c.combo_rs_snap,
        c.lv_restore,
        c.lbl_rs_summary,
    ];
    for h in extra
        .into_iter()
        .chain(c.bk_buttons())
        .chain(c.rs_buttons())
        .chain(c.adv_controls())
    {
        if !h.is_null() {
            SendMessageW(h, WM_SETFONT, state.font_ui as WPARAM, 1);
        }
    }
    for h in [c.btn_bk_run, c.btn_rs_run]
        .into_iter()
        .chain(c.adv_headers())
    {
        if !h.is_null() {
            SendMessageW(h, WM_SETFONT, state.font_bold as WPARAM, 1);
        }
    }
    SendMessageW(c.edit_log, WM_SETFONT, state.font_mono as WPARAM, 1);
    for ed in [c.edit_root, c.edit_adv_time, c.edit_log] {
        set_edit_margins(ed, state.dpi);
    }
    InvalidateRect(c.tab, std::ptr::null(), 1);
}

unsafe fn set_edit_margins(ed: HWND, dpi: u32) {
    let px = sc(6, dpi) as usize;
    SendMessageW(
        ed,
        EM_SETMARGINS,
        (EC_LEFTMARGIN | EC_RIGHTMARGIN) as WPARAM,
        ((px << 16) | px) as LPARAM,
    );
}

unsafe fn place_row(items: &[(HWND, i32)], mut x: i32, y: i32, h: i32, gap: i32) {
    for &(ctl, w) in items {
        MoveWindow(ctl, x, y, w, h, 1);
        x += w + gap;
    }
}

fn format_parent_label(expandable: bool, expanded: bool, short_name: &str) -> String {
    let prefix = if !expandable {
        "    "
    } else if expanded {
        "▾  "
    } else {
        "▸  "
    };
    format!("{prefix}{short_name}")
}

fn format_tree_node_label(node: &TreeNode, is_last: bool) -> String {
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

fn node_at<'a>(nodes: &'a [TreeNode], path: &[usize]) -> Option<&'a TreeNode> {
    let (&first, rest) = path.split_first()?;
    let mut cur = nodes.get(first)?;
    for &idx in rest {
        cur = cur.children.get(idx)?;
    }
    Some(cur)
}

fn node_at_mut<'a>(nodes: &'a mut [TreeNode], path: &[usize]) -> Option<&'a mut TreeNode> {
    let (&first, rest) = path.split_first()?;
    let mut cur = nodes.get_mut(first)?;
    for &idx in rest {
        cur = cur.children.get_mut(idx)?;
    }
    Some(cur)
}

fn set_subtree_checked(node: &mut TreeNode, checked: bool) {
    node.checked = checked;
    for ch in &mut node.children {
        set_subtree_checked(ch, checked);
    }
}

fn has_unchecked_descendant(node: &TreeNode) -> bool {
    !node.checked || node.children.iter().any(has_unchecked_descendant)
}

fn node_scope_note_lang(node: &TreeNode, lang: Lang) -> (String, CellTone) {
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

fn summarize_tree_scope_lang(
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

fn collect_node_states(nodes: &[TreeNode], out: &mut HashMap<String, (bool, bool)>) {
    for n in nodes {
        out.insert(n.key.clone(), (n.checked, n.expanded));
        collect_node_states(&n.children, out);
    }
}

fn restore_node_states(nodes: &mut [TreeNode], states: &HashMap<String, (bool, bool)>, lang: Lang) {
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

fn count_descendant_rows(rows: &[VisibleRow], lv_row: usize) -> usize {
    let Some(target) = rows.get(lv_row) else {
        return 0;
    };
    let mut count = 0;
    for r in rows.iter().skip(lv_row + 1) {
        if r.root_idx != target.root_idx || r.path.len() <= target.path.len() {
            break;
        }
        count += 1;
    }
    count
}

fn find_row_pos(rows: &[VisibleRow], root_idx: usize, path: &[usize]) -> Option<usize> {
    rows.iter()
        .position(|r| r.root_idx == root_idx && r.path.as_slice() == path)
}

unsafe fn insert_subtree_rows(
    lv: HWND,
    rows: &mut Vec<VisibleRow>,
    mut insert_pos: usize,
    root_idx: usize,
    path_prefix: &mut Vec<usize>,
    nodes: &[TreeNode],
    lang: Lang,
) -> usize {
    let total = nodes.len();
    for (idx, node) in nodes.iter().enumerate() {
        path_prefix.push(idx);
        let c0 = format_tree_node_label(node, idx + 1 == total);
        let (scope, col3_tone) = node_scope_note_lang(node, lang);
        rows.insert(
            insert_pos,
            VisibleRow {
                root_idx,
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
        insert_pos += 1;
        if node.expanded && !node.children.is_empty() {
            insert_pos = insert_subtree_rows(
                lv,
                rows,
                insert_pos,
                root_idx,
                path_prefix,
                &node.children,
                lang,
            );
        }
        path_prefix.pop();
    }
    insert_pos
}

unsafe fn collapse_visible_branch(lv: HWND, rows: &mut Vec<VisibleRow>, lv_row: usize) {
    let remove_count = count_descendant_rows(rows, lv_row);
    for _ in 0..remove_count {
        SendMessageW(lv, LVM_DELETEITEM, (lv_row + 1) as WPARAM, 0);
        rows.remove(lv_row + 1);
    }
}

fn collapse_tree_nodes(nodes: &mut [TreeNode]) {
    for n in nodes {
        n.expanded = false;
        collapse_tree_nodes(&mut n.children);
    }
}

fn has_collapsed_expandable<'a>(
    expandable: &[bool],
    ids: impl Iterator<Item = &'a str>,
    expanded: &HashSet<String>,
) -> bool {
    expandable
        .iter()
        .zip(ids)
        .any(|(&can_exp, id)| can_exp && !expanded.contains(id))
}

fn pick_row_after_rebuild(rows: &[VisibleRow], prev: Option<&VisibleRow>) -> Option<usize> {
    let prev = prev?;
    find_row_pos(rows, prev.root_idx, &prev.path).or_else(|| find_row_pos(rows, prev.root_idx, &[]))
}

unsafe fn with_listview_redraw_paused(lv: HWND, f: impl FnOnce()) {
    SendMessageW(lv, WM_SETREDRAW, 0, 0);
    f();
    SendMessageW(lv, WM_SETREDRAW, 1, 0);
    InvalidateRect(lv, std::ptr::null(), 1);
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

#[allow(clippy::too_many_arguments)]
unsafe fn sync_ancestor_checks(
    lv: HWND,
    rows: &mut [VisibleRow],
    roots: &mut [TreeNode],
    root_checked_slot: &mut bool,
    root_idx: usize,
    child_path: &[usize],
    base_note: &str,
    base_tone: CellTone,
    lang: Lang,
) {
    for len in (1..child_path.len()).rev() {
        let anc_path = &child_path[..len];
        let Some(anc) = node_at_mut(roots, anc_path) else {
            continue;
        };
        anc.checked = anc.children.iter().any(|c| c.checked);
        let chk = anc.checked;
        let (note, tone) = node_scope_note_lang(anc, lang);
        if let Some(ar) = find_row_pos(rows, root_idx, anc_path) {
            rows[ar].col3_tone = tone;
            lv_set_checked(lv, ar, chk);
            lv_set_cell_text(lv, ar, 3, &note);
        }
    }
    let root_chk = roots.iter().any(|n| n.checked);
    *root_checked_slot = root_chk;
    if let Some(pr) = find_row_pos(rows, root_idx, &[]) {
        lv_set_checked(lv, pr, root_chk);
        let (note, tone) = summarize_tree_scope_lang(base_note, base_tone, roots, lang);
        rows[pr].col3_tone = tone;
        lv_set_cell_text(lv, pr, 3, &note);
    }
}

unsafe fn lv_set_column_titles(lv: HWND, titles: &[&str]) {
    for (idx, title) in titles.iter().enumerate() {
        let tw = to_wide(title);
        let col = LVCOLUMNW {
            mask: LVCF_TEXT,
            fmt: 0,
            cx: 0,
            pszText: tw.as_ptr() as *mut u16,
            cchTextMax: 0,
            iSubItem: idx as i32,
            iImage: 0,
            iOrder: 0,
            cxMin: 0,
            cxDefault: 0,
            cxIdeal: 0,
        };
        SendMessageW(
            lv,
            LVM_SETCOLUMNW,
            idx as WPARAM,
            &col as *const _ as LPARAM,
        );
    }
}

unsafe fn tab_set_titles(tab: HWND, titles: &[&str]) {
    for (idx, title) in titles.iter().enumerate() {
        let lw = to_wide(title);
        let mut tci: TCITEMW = std::mem::zeroed();
        tci.mask = TCIF_TEXT;
        tci.pszText = lw.as_ptr() as *mut u16;
        SendMessageW(tab, TCM_SETITEMW, idx as WPARAM, &tci as *const _ as LPARAM);
    }
}

impl AppState {
    unsafe fn create_controls(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            self.dpi = dpi;
        }
        self.font_ui = make_font("Segoe UI", 9, FW_NORMAL, self.dpi);
        self.font_bold = make_font("Segoe UI", 10, FW_BOLD, self.dpi);
        self.font_mono = make_font("Segoe UI", 9, FW_NORMAL, self.dpi);

        let lang = self.lang;
        let self_ptr = (self as *mut AppState) as isize;
        let default_root = resolve_default_backup_root();
        let default_root_str = default_root.to_string_lossy();
        let (hinst, fui, fbold) = (self.hinst, self.font_ui, self.font_bold);
        let mk =
            |parent, cls, txt, st, id, font| create_ctrl(parent, hinst, cls, txt, st, id, font);
        let btn = |p, txt, id| mk(p, "BUTTON", txt, WS_TABSTOP | BS_OWNERDRAW as u32, id, fui);
        let lbl = |p, txt, id| {
            mk(
                p,
                "STATIC",
                txt,
                SS_LEFT | SS_CENTERIMAGE | SS_NOPREFIX,
                id,
                fui,
            )
        };
        let hdr_lbl = |p, txt| {
            mk(
                p,
                "STATIC",
                txt,
                SS_LEFT | SS_CENTERIMAGE | SS_NOPREFIX,
                0,
                fbold,
            )
        };
        let lv_st = WS_BORDER
            | WS_TABSTOP
            | LVS_REPORT
            | LVS_SHOWSELALWAYS
            | LVS_SINGLESEL
            | LVS_SHAREIMAGELISTS;
        let edit_st = WS_BORDER | WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32;
        let cb_st = WS_TABSTOP | (CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32 | WS_VSCROLL;
        let log_st =
            WS_BORDER | WS_VSCROLL | (ES_LEFT | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32;
        let priv_text = tr(
            lang,
            if self.is_admin {
                K::PrivAdmin
            } else {
                K::PrivStd
            },
        );

        let c = &mut self.ctrl;
        c.lbl_priv = mk(
            hwnd,
            "STATIC",
            priv_text,
            SS_RIGHT | SS_CENTERIMAGE | SS_NOPREFIX,
            0,
            fui,
        );
        c.btn_update = btn(hwnd, tr(lang, K::BtnCheckUpdate), ID_UPDATE_CHECK);
        c.btn_theme = btn(hwnd, tr(lang, K::ThemeDark), ID_THEME_TOGGLE);
        c.combo_lang = mk(hwnd, "COMBOBOX", "", cb_st, ID_LANG_COMBO, fui);
        let lang_names: Vec<&str> = Lang::ALL.iter().map(|l| l.native_name()).collect();
        add_combo_items(c.combo_lang, &lang_names, lang.index());

        c.lbl_root = lbl(hwnd, tr(lang, K::BackupFolderLabel), 0);
        c.edit_root = mk(hwnd, "EDIT", &default_root_str, edit_st, ID_ROOT_EDIT, fui);
        c.btn_browse = btn(hwnd, tr(lang, K::BrowseBtn), ID_ROOT_BROWSE);
        c.btn_open = btn(hwnd, tr(lang, K::OpenBtn), ID_ROOT_OPEN);
        c.tab = mk(hwnd, "SysTabControl32", "", WS_TABSTOP, ID_TAB_MODE, fui);

        let tabs = [
            tr(lang, K::TabBackup),
            tr(lang, K::TabRestore),
            tr(lang, K::TabAdvanced),
        ];
        for (idx, label) in tabs.iter().enumerate() {
            let lw = to_wide(label);
            let mut tci: TCITEMW = std::mem::zeroed();
            (tci.mask, tci.iImage, tci.pszText) = (TCIF_TEXT, -1, lw.as_ptr() as *mut u16);
            SendMessageW(
                c.tab,
                TCM_INSERTITEMW,
                idx as WPARAM,
                &tci as *const _ as LPARAM,
            );
        }

        // Opaque container pages inside the tab pane (zero bleed-through across tabs)
        c.page_bk = create_tab_page(hwnd, hinst, true);
        c.page_rs = create_tab_page(hwnd, hinst, false);
        c.page_adv = create_tab_page(hwnd, hinst, false);
        SetWindowLongPtrW(c.page_bk, GWLP_USERDATA, self_ptr);
        SetWindowLongPtrW(c.page_rs, GWLP_USERDATA, self_ptr);
        SetWindowLongPtrW(c.page_adv, GWLP_USERDATA, self_ptr);
        SetWindowLongPtrW(c.tab, GWLP_USERDATA, self_ptr);
        let orig = SetWindowLongPtrW(
            c.tab,
            GWLP_WNDPROC,
            tab_subclass_proc as *const () as usize as isize,
        );
        self.orig_tab_proc = std::mem::transmute::<isize, WNDPROC>(orig);
        let c = &mut self.ctrl;

        // Tab 0: Backup (inside page_bk)
        let pb = c.page_bk;
        c.btn_bk_rec = btn(pb, tr(lang, K::BtnRecommended), ID_BK_REC);
        c.btn_bk_all = btn(pb, tr(lang, K::BtnAll), ID_BK_ALL);
        c.btn_bk_none = btn(pb, tr(lang, K::BtnNone), ID_BK_NONE);
        c.btn_bk_rescan = btn(pb, tr(lang, K::BtnRescan), ID_BK_RESCAN);
        c.btn_bk_expand = btn(pb, tr(lang, K::BtnExpandCollapseAll), ID_BK_EXPAND);
        let app_txt = fmt_appdata_btn(lang, 0);
        let cus_txt = fmt_custom_btn(lang, 0);
        c.btn_bk_appdata = btn(pb, &app_txt, ID_BK_APPDATA);
        c.btn_bk_custom = btn(pb, &cus_txt, ID_BK_CUSTOM);
        c.lv_backup = mk(pb, "SysListView32", "", lv_st, ID_BK_LIST, fui);
        let bk_cols = [
            (tr(lang, K::ColBackupItem), 370),
            (tr(lang, K::ColCategory), 110),
            (tr(lang, K::ColDetectedOnC), 165),
            (tr(lang, K::ColRestoreInfoScope), 215),
        ];
        init_listview_columns(c.lv_backup, &bk_cols, self.dpi);
        c.lbl_bk_summary = lbl(pb, "", ID_BK_SUMMARY);
        c.btn_bk_run = mk(
            pb,
            "BUTTON",
            tr(lang, K::BtnStartBackup),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            ID_BK_RUN,
            fbold,
        );

        // Tab 1: Restore (inside page_rs)
        let pr = c.page_rs;
        c.lbl_rs_snap = lbl(pr, tr(lang, K::SnapshotLabel), 0);
        c.combo_rs_snap = mk(pr, "COMBOBOX", "", cb_st, ID_RS_COMBO, fui);
        c.btn_rs_refresh = btn(pr, tr(lang, K::BtnRefresh), ID_RS_REFRESH);
        c.btn_rs_restorable = btn(pr, tr(lang, K::BtnRestorable), ID_RS_RESTORABLE);
        c.btn_rs_all = btn(pr, tr(lang, K::BtnAll), ID_RS_ALL);
        c.btn_rs_none = btn(pr, tr(lang, K::BtnNone), ID_RS_NONE);
        c.btn_rs_expand = btn(pr, tr(lang, K::BtnExpandCollapseAll), ID_RS_EXPAND);
        let wg_txt = fmt_reinstall_btn(lang, 0, 0);
        c.btn_rs_winget = btn(pr, &wg_txt, ID_RS_WINGET);
        c.lv_restore = mk(pr, "SysListView32", "", lv_st, ID_RS_LIST, fui);
        let rs_cols = [
            (tr(lang, K::ColRestoreItem), 370),
            (tr(lang, K::ColCategory), 110),
            (tr(lang, K::ColActionOnApply), 175),
            (tr(lang, K::ColTargetScope), 215),
        ];
        init_listview_columns(c.lv_restore, &rs_cols, self.dpi);
        c.lbl_rs_summary = lbl(pr, "", ID_RS_SUMMARY);
        c.btn_rs_run = mk(
            pr,
            "BUTTON",
            tr(lang, K::BtnRestoreSelected),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            ID_RS_RUN,
            fbold,
        );

        // Tab 2: Advanced (inside page_adv — 3 owner-drawn cards, zero BS_GROUPBOX occlusion)
        let pa = c.page_adv;
        c.lbl_adv_hdr_sec = hdr_lbl(pa, tr(lang, K::AdvHdrSecurity));
        c.lbl_adv_mode = lbl(pa, tr(lang, K::BackupModeLabel), 0);
        c.combo_adv_mode = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_MODE, fui);
        add_combo_items(
            c.combo_adv_mode,
            &[tr(lang, K::ModeTimestamped), tr(lang, K::ModeIncremental)],
            0,
        );
        c.chk_adv_enc = mk(
            pa,
            "BUTTON",
            tr(lang, K::ChkEncryptBackups),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            ID_ADV_ENC_CHK,
            fui,
        );
        c.btn_adv_set_pw = btn(pa, tr(lang, K::BtnSetPassword), ID_ADV_SET_PW);
        c.lbl_adv_pw_stat = lbl(pa, tr(lang, K::PwStatOff), 0);
        c.btn_adv_enc_snap = btn(pa, tr(lang, K::BtnEncryptSnap), ID_ADV_ENC_SNAP);
        c.btn_adv_dec_snap = btn(pa, tr(lang, K::BtnDecryptSnap), ID_ADV_DEC_SNAP);
        c.btn_adv_del_snap = btn(pa, tr(lang, K::BtnDeleteSnap), ID_ADV_DEL_SNAP);

        c.lbl_adv_hdr_sched = hdr_lbl(pa, tr(lang, K::AdvHdrSchedule));
        c.lbl_adv_freq = lbl(pa, tr(lang, K::FreqLabel), 0);
        c.combo_adv_freq = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_FREQ, fui);
        add_combo_items(
            c.combo_adv_freq,
            &[
                tr(lang, K::FreqDaily),
                tr(lang, K::FreqWeekly),
                tr(lang, K::FreqOnLogon),
            ],
            0,
        );
        c.lbl_adv_time = lbl(pa, tr(lang, K::TimeLabel), 0);
        c.edit_adv_time = mk(pa, "EDIT", "22:00", edit_st, ID_ADV_TIME, fui);
        c.lbl_adv_amode = lbl(pa, tr(lang, K::AutoModeLabel), 0);
        c.combo_adv_amode = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_AUTO_MODE, fui);
        add_combo_items(
            c.combo_adv_amode,
            &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
            0,
        );
        c.lbl_adv_keep = lbl(pa, tr(lang, K::KeepLastLabel), 0);
        c.combo_adv_keep = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_KEEP, fui);
        add_combo_items(
            c.combo_adv_keep,
            &[
                tr(lang, K::KeepAll),
                tr(lang, K::Keep3),
                tr(lang, K::Keep5),
                tr(lang, K::Keep10),
            ],
            2,
        );
        c.btn_adv_sched_save = btn(pa, tr(lang, K::BtnSaveEnable), ID_ADV_SCHED_SAVE);
        c.btn_adv_sched_run = btn(pa, tr(lang, K::BtnRunNow), ID_ADV_SCHED_RUN);
        c.btn_adv_sched_del = btn(pa, tr(lang, K::BtnDisable), ID_ADV_SCHED_DEL);
        c.lbl_adv_sched_stat = lbl(pa, tr(lang, K::SchedChecking), 0);

        c.lbl_adv_hdr_tools = hdr_lbl(pa, tr(lang, K::AdvHdrTools));
        c.lbl_adv_tools = lbl(pa, tr(lang, K::ToolsChecking), 0);
        c.btn_adv_tools_ref = btn(pa, tr(lang, K::BtnRefreshTools), ID_ADV_TOOLS_REF);
        c.btn_adv_open_log = btn(pa, tr(lang, K::BtnOpenAutoLog), ID_ADV_OPEN_LOG);

        c.progress = mk(
            hwnd,
            "msctls_progress32",
            "",
            WS_BORDER | PBS_SMOOTH,
            ID_PROGRESS,
            fui,
        );
        c.lbl_status = lbl(hwnd, tr(lang, K::Ready), ID_STATUS);
        c.edit_log = mk(hwnd, "EDIT", "", log_st, ID_LOG, self.font_mono);
        for ed in [c.edit_root, c.edit_adv_time, c.edit_log] {
            set_edit_margins(ed, self.dpi);
        }
        SetWindowLongPtrW(c.lv_backup, GWLP_USERDATA, self_ptr);
        let obk = SetWindowLongPtrW(
            c.lv_backup,
            GWLP_WNDPROC,
            lv_subclass_proc as *const () as usize as isize,
        );
        SetWindowLongPtrW(c.lv_restore, GWLP_USERDATA, self_ptr);
        let ors = SetWindowLongPtrW(
            c.lv_restore,
            GWLP_WNDPROC,
            lv_subclass_proc as *const () as usize as isize,
        );
        self.orig_lv_procs = [
            std::mem::transmute::<isize, WNDPROC>(obk),
            std::mem::transmute::<isize, WNDPROC>(ors),
        ];
        self.layout();
        self.apply_theme();
    }

    unsafe fn apply_theme(&mut self) {
        let c = &self.ctrl;
        apply_window_dark_mode(self.hwnd, &self.theme);
        set_window_text(
            c.btn_theme,
            tr(
                self.lang,
                if self.theme.dark {
                    K::ThemeDark
                } else {
                    K::ThemeLight
                },
            ),
        );
        let (lv_bk, lv_rs, pb) = (c.lv_backup, c.lv_restore, c.progress);
        let cbs = [
            c.combo_lang,
            c.combo_rs_snap,
            c.combo_adv_mode,
            c.combo_adv_freq,
            c.combo_adv_amode,
            c.combo_adv_keep,
        ];
        let eds = [c.edit_root, c.edit_adv_time, c.edit_log];

        let mut iml0 = self.chk_imls[0];
        apply_listview_theme(lv_bk, &self.theme, self.dpi, &mut iml0);
        self.chk_imls[0] = iml0;
        let mut iml1 = self.chk_imls[1];
        apply_listview_theme(lv_rs, &self.theme, self.dpi, &mut iml1);
        self.chk_imls[1] = iml1;

        apply_progress_theme(pb, &self.theme);

        let cb_theme = if self.theme.dark {
            "DarkMode_CFD"
        } else {
            "CFD"
        };
        for cb in cbs {
            set_window_theme(cb, Some(cb_theme));
        }
        let ed_theme = if self.theme.dark {
            "DarkMode_Explorer"
        } else {
            "Explorer"
        };
        for ed in eds {
            set_window_theme(ed, Some(ed_theme));
        }
        force_redraw_tree(self.hwnd);
    }

    unsafe fn switch_language(&mut self, new_lang: Lang) {
        self.lang = new_lang;
        save_ui_lang(new_lang);

        let lang = new_lang;
        let c = &self.ctrl;
        set_window_text(self.hwnd, tr(lang, K::MainWindowTitle));
        set_window_text(
            c.lbl_priv,
            tr(
                lang,
                if self.is_admin {
                    K::PrivAdmin
                } else {
                    K::PrivStd
                },
            ),
        );
        set_window_text(c.btn_update, tr(lang, K::BtnCheckUpdate));
        set_window_text(
            c.btn_theme,
            tr(
                lang,
                if self.theme.dark {
                    K::ThemeDark
                } else {
                    K::ThemeLight
                },
            ),
        );
        set_window_text(c.lbl_root, tr(lang, K::BackupFolderLabel));
        set_window_text(c.btn_browse, tr(lang, K::BrowseBtn));
        set_window_text(c.btn_open, tr(lang, K::OpenBtn));
        tab_set_titles(
            c.tab,
            &[
                tr(lang, K::TabBackup),
                tr(lang, K::TabRestore),
                tr(lang, K::TabAdvanced),
            ],
        );

        // Tab 0 static controls & headers
        set_window_text(c.btn_bk_rec, tr(lang, K::BtnRecommended));
        set_window_text(c.btn_bk_all, tr(lang, K::BtnAll));
        set_window_text(c.btn_bk_none, tr(lang, K::BtnNone));
        set_window_text(c.btn_bk_rescan, tr(lang, K::BtnRescan));
        set_window_text(c.btn_bk_expand, tr(lang, K::BtnExpandCollapseAll));
        set_window_text(c.btn_bk_run, tr(lang, K::BtnStartBackup));
        lv_set_column_titles(
            c.lv_backup,
            &[
                tr(lang, K::ColBackupItem),
                tr(lang, K::ColCategory),
                tr(lang, K::ColDetectedOnC),
                tr(lang, K::ColRestoreInfoScope),
            ],
        );

        // Tab 1 static controls & headers
        set_window_text(c.lbl_rs_snap, tr(lang, K::SnapshotLabel));
        set_window_text(c.btn_rs_refresh, tr(lang, K::BtnRefresh));
        set_window_text(c.btn_rs_restorable, tr(lang, K::BtnRestorable));
        set_window_text(c.btn_rs_all, tr(lang, K::BtnAll));
        set_window_text(c.btn_rs_none, tr(lang, K::BtnNone));
        set_window_text(c.btn_rs_expand, tr(lang, K::BtnExpandCollapseAll));
        set_window_text(c.btn_rs_run, tr(lang, K::BtnRestoreSelected));
        lv_set_column_titles(
            c.lv_restore,
            &[
                tr(lang, K::ColRestoreItem),
                tr(lang, K::ColCategory),
                tr(lang, K::ColActionOnApply),
                tr(lang, K::ColTargetScope),
            ],
        );

        // Tab 2 controls & combo boxes
        set_window_text(c.lbl_adv_hdr_sec, tr(lang, K::AdvHdrSecurity));
        set_window_text(c.lbl_adv_mode, tr(lang, K::BackupModeLabel));
        let adv_mode_idx = SendMessageW(c.combo_adv_mode, CB_GETCURSEL, 0, 0).max(0) as usize;
        add_combo_items(
            c.combo_adv_mode,
            &[tr(lang, K::ModeTimestamped), tr(lang, K::ModeIncremental)],
            adv_mode_idx,
        );
        set_window_text(c.chk_adv_enc, tr(lang, K::ChkEncryptBackups));
        set_window_text(c.btn_adv_set_pw, tr(lang, K::BtnSetPassword));
        set_window_text(c.btn_adv_enc_snap, tr(lang, K::BtnEncryptSnap));
        set_window_text(c.btn_adv_dec_snap, tr(lang, K::BtnDecryptSnap));
        set_window_text(c.btn_adv_del_snap, tr(lang, K::BtnDeleteSnap));

        set_window_text(c.lbl_adv_hdr_sched, tr(lang, K::AdvHdrSchedule));
        set_window_text(c.lbl_adv_freq, tr(lang, K::FreqLabel));
        let freq_idx = SendMessageW(c.combo_adv_freq, CB_GETCURSEL, 0, 0).max(0) as usize;
        add_combo_items(
            c.combo_adv_freq,
            &[
                tr(lang, K::FreqDaily),
                tr(lang, K::FreqWeekly),
                tr(lang, K::FreqOnLogon),
            ],
            freq_idx,
        );
        set_window_text(c.lbl_adv_time, tr(lang, K::TimeLabel));
        set_window_text(c.lbl_adv_amode, tr(lang, K::AutoModeLabel));
        let amode_idx = SendMessageW(c.combo_adv_amode, CB_GETCURSEL, 0, 0).max(0) as usize;
        add_combo_items(
            c.combo_adv_amode,
            &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
            amode_idx,
        );
        set_window_text(c.lbl_adv_keep, tr(lang, K::KeepLastLabel));
        let keep_idx = SendMessageW(c.combo_adv_keep, CB_GETCURSEL, 0, 0).max(0) as usize;
        add_combo_items(
            c.combo_adv_keep,
            &[
                tr(lang, K::KeepAll),
                tr(lang, K::Keep3),
                tr(lang, K::Keep5),
                tr(lang, K::Keep10),
            ],
            keep_idx,
        );
        set_window_text(c.btn_adv_sched_save, tr(lang, K::BtnSaveEnable));
        set_window_text(c.btn_adv_sched_run, tr(lang, K::BtnRunNow));
        set_window_text(c.btn_adv_sched_del, tr(lang, K::BtnDisable));
        set_window_text(c.lbl_adv_hdr_tools, tr(lang, K::AdvHdrTools));
        set_window_text(c.btn_adv_tools_ref, tr(lang, K::BtnRefreshTools));
        set_window_text(c.btn_adv_open_log, tr(lang, K::BtnOpenAutoLog));

        if let Some((wg, sc_ok, ch)) = self.adv.tools_status {
            self.set_tools_status_label(wg, sc_ok, ch);
        } else {
            set_window_text(c.lbl_adv_tools, tr(lang, K::ToolsChecking));
        }
        self.refresh_schedule_status();
        if !self.busy {
            set_window_text(self.ctrl.lbl_status, tr(lang, K::Ready));
        }

        // Re-translate backup probed badges & cached tree nodes while preserving user selections
        let updated_probed = probe_all_lang(build_builtin_items(), lang);
        if updated_probed.len() == self.backup.probed.len() {
            self.backup.probed = updated_probed;
        }
        let mut bk_new_tree = HashMap::new();
        for p in &self.backup.probed {
            if let Some(old_roots) = self.backup.tree.get(&p.item.id) {
                let mut states = HashMap::new();
                collect_node_states(old_roots, &mut states);
                let mut new_roots = probe_item_children_lang(&p.item, lang);
                restore_node_states(&mut new_roots, &states, lang);
                bk_new_tree.insert(p.item.id.clone(), new_roots);
            }
        }
        if !bk_new_tree.is_empty() {
            self.backup.tree = bk_new_tree;
        }
        self.rebuild_backup_tree();

        // Re-translate snapshot combo & restore tree while preserving user selections
        self.repopulate_snapshot_combo();
        if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
            let mut rs_new_tree = HashMap::new();
            for entry in &snap.manifest.items {
                if let Some(old_roots) = self.restore.tree.get(&entry.id) {
                    let mut states = HashMap::new();
                    collect_node_states(old_roots, &mut states);
                    let mut new_roots = probe_restore_children_lang(
                        entry,
                        &snap.snapshot_dir.join(&entry.subdir),
                        lang,
                    );
                    restore_node_states(&mut new_roots, &states, lang);
                    rs_new_tree.insert(entry.id.clone(), new_roots);
                }
            }
            if !rs_new_tree.is_empty() {
                self.restore.tree = rs_new_tree;
            }
        }
        self.rebuild_restore_tree();

        self.layout();
        force_redraw_tree(self.hwnd);
        InvalidateRect(self.ctrl.tab, std::ptr::null(), 1);
    }

    unsafe fn set_tools_status_label(&self, wg: bool, sc_ok: bool, ch: bool) {
        let lang = self.lang;
        let lbl = |ok: bool| {
            tr(
                lang,
                if ok {
                    K::ToolAvailable
                } else {
                    K::ToolNotFound
                },
            )
        };
        let txt = fmt_cli_tools_status(lang, lbl(wg), lbl(sc_ok), lbl(ch));
        set_window_text(self.ctrl.lbl_adv_tools, &txt);
    }

    unsafe fn layout(&mut self) {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let (w, h, d) = (
            (rc.right - rc.left).max(640),
            (rc.bottom - rc.top).max(520),
            self.dpi,
        );
        let c = &self.ctrl;
        let mv = |ctl, x, y, cw, ch| MoveWindow(ctl, x, y, cw, ch, 1);
        let fit_w = |ctl: HWND, font: HFONT, min_px: i32, pad_px: i32| -> i32 {
            let txt = get_window_text(ctl);
            (measure_text_width(ctl, font, &txt) + sc(pad_px, d)).max(sc(min_px, d))
        };

        let (pad, row_h, btn_h, gap) = (sc(12, d), sc(26, d), sc(28, d), sc(8, d));
        let lbl_rw = fit_w(c.lbl_root, self.font_ui, 88, 8);
        let browse_w = fit_w(c.btn_browse, self.font_ui, 76, 20);
        let open_w = fit_w(c.btn_open, self.font_ui, 52, 20);
        let priv_w = fit_w(c.lbl_priv, self.font_ui, 112, 8);
        let update_w = fit_w(c.btn_update, self.font_ui, 92, 20);
        let theme_w = fit_w(c.btn_theme, self.font_ui, 102, 20);
        let lang_w = sc(116, d);
        let edit_rw = (w
            - pad * 2
            - lbl_rw
            - browse_w
            - open_w
            - priv_w
            - update_w
            - theme_w
            - lang_w
            - gap * 7)
            .max(sc(130, d));
        let x_er = pad + lbl_rw + gap;
        let x_br = x_er + edit_rw + gap;
        let x_op = x_br + browse_w + gap;
        let x_pr = x_op + open_w + gap;
        let x_up = x_pr + priv_w + gap;
        let x_th = x_up + update_w + gap;
        let x_lg = x_th + theme_w + gap;
        mv(c.lbl_root, pad, pad, lbl_rw, row_h);
        mv(c.edit_root, x_er, pad + sc(2, d), edit_rw, sc(22, d));
        mv(c.btn_browse, x_br, pad, browse_w, row_h);
        mv(c.btn_open, x_op, pad, open_w, row_h);
        mv(c.lbl_priv, x_pr, pad, priv_w, row_h);
        mv(c.btn_update, x_up, pad, update_w, row_h);
        mv(c.btn_theme, x_th, pad, theme_w, row_h);
        mv(c.combo_lang, x_lg, pad + sc(1, d), lang_w, sc(240, d));

        let y_tab = pad + row_h + sc(8, d);
        let (log_h, prog_h) = (sc(76, d), sc(18, d));
        let tab_h = (h - y_tab - (log_h + prog_h + sc(24, d)) - pad).max(sc(380, d));
        mv(c.tab, pad, y_tab, w - pad * 2, tab_h);
        SetWindowPos(
            c.tab,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        let mut page_rc = RECT {
            left: pad,
            top: y_tab,
            right: pad + (w - pad * 2),
            bottom: y_tab + tab_h,
        };
        SendMessageW(c.tab, TCM_ADJUSTRECT, 0, &mut page_rc as *mut _ as LPARAM);
        let px = page_rc.left + sc(4, d);
        let py = page_rc.top + sc(4, d);
        let pw = (page_rc.right - page_rc.left - sc(8, d)).max(560);
        let ph = (page_rc.bottom - page_rc.top - sc(8, d)).max(240);
        for pg in [c.page_bk, c.page_rs, c.page_adv] {
            mv(pg, px, py, pw, ph);
        }

        // Inside page_bk (coordinates 0..pw, 0..ph)
        let m = sc(8, d);
        let iw = pw - m * 2;
        let right = m + iw;
        let act_h = sc(34, d);
        let b_gap = sc(6, d);

        let bk_bar = [
            (c.btn_bk_rec, fit_w(c.btn_bk_rec, self.font_ui, 86, 20)),
            (c.btn_bk_all, fit_w(c.btn_bk_all, self.font_ui, 46, 20)),
            (c.btn_bk_none, fit_w(c.btn_bk_none, self.font_ui, 54, 20)),
            (
                c.btn_bk_rescan,
                fit_w(c.btn_bk_rescan, self.font_ui, 86, 20),
            ),
            (
                c.btn_bk_expand,
                fit_w(c.btn_bk_expand, self.font_ui, 138, 20),
            ),
        ];
        place_row(&bk_bar, m, m, btn_h, b_gap);
        let custom_w = fit_w(c.btn_bk_custom, self.font_ui, 150, 22);
        let appdata_w = fit_w(c.btn_bk_appdata, self.font_ui, 132, 22);
        mv(c.btn_bk_custom, right - custom_w, m, custom_w, btn_h);
        mv(
            c.btn_bk_appdata,
            right - custom_w - b_gap - appdata_w,
            m,
            appdata_w,
            btn_h,
        );

        let y_lv_bk = m + btn_h + sc(8, d);
        let lv_bk_h = (ph - m - act_h - sc(8, d) - y_lv_bk).max(120);
        let y_act_bk = y_lv_bk + lv_bk_h + sc(8, d);
        let run_w = fit_w(c.btn_bk_run, self.font_bold, 162, 28);
        mv(c.lv_backup, m, y_lv_bk, iw, lv_bk_h);
        mv(
            c.lbl_bk_summary,
            m,
            y_act_bk,
            (iw - run_w - gap).max(160),
            act_h,
        );
        mv(c.btn_bk_run, right - run_w, y_act_bk, run_w, act_h);

        // Inside page_rs
        let snap_lbl_w = fit_w(c.lbl_rs_snap, self.font_ui, 76, 8);
        let ref_w = fit_w(c.btn_rs_refresh, self.font_ui, 78, 20);
        let combo_w = (iw - snap_lbl_w - ref_w - gap * 2).max(200);
        mv(c.lbl_rs_snap, m, m, snap_lbl_w, row_h);
        mv(
            c.combo_rs_snap,
            m + snap_lbl_w + gap,
            m,
            combo_w,
            sc(220, d),
        );
        mv(c.btn_rs_refresh, right - ref_w, m, ref_w, row_h);

        let y_rs_bar = m + row_h + sc(8, d);
        let rs_bar = [
            (
                c.btn_rs_restorable,
                fit_w(c.btn_rs_restorable, self.font_ui, 92, 20),
            ),
            (c.btn_rs_all, fit_w(c.btn_rs_all, self.font_ui, 46, 20)),
            (c.btn_rs_none, fit_w(c.btn_rs_none, self.font_ui, 54, 20)),
            (
                c.btn_rs_expand,
                fit_w(c.btn_rs_expand, self.font_ui, 138, 20),
            ),
        ];
        place_row(&rs_bar, m, y_rs_bar, btn_h, b_gap);
        let winget_w = fit_w(c.btn_rs_winget, self.font_ui, 196, 24);
        mv(c.btn_rs_winget, right - winget_w, y_rs_bar, winget_w, btn_h);

        let y_lv_rs = y_rs_bar + btn_h + sc(8, d);
        let lv_rs_h = (ph - m - act_h - sc(8, d) - y_lv_rs).max(100);
        let y_act_rs = y_lv_rs + lv_rs_h + sc(8, d);
        let apply_w = fit_w(c.btn_rs_run, self.font_bold, 174, 28);
        mv(c.lv_restore, m, y_lv_rs, iw, lv_rs_h);
        mv(
            c.lbl_rs_summary,
            m,
            y_act_rs,
            (iw - apply_w - gap).max(160),
            act_h,
        );
        mv(c.btn_rs_run, right - apply_w, y_act_rs, apply_w, act_h);

        // Inside page_adv (3 painted cards)
        let gpad = sc(12, d);
        let gx = m + gpad;
        let gw = iw - gpad * 2;
        let card_gap = sc(8, d);

        let g1_y = m;
        let g1_h = sc(138, d);
        let r_hdr = g1_y + sc(8, d);
        mv(c.lbl_adv_hdr_sec, gx, r_hdr, gw, sc(20, d));
        let r1 = r_hdr + sc(22, d);
        let adv_mode_lw = fit_w(c.lbl_adv_mode, self.font_ui, 96, 8);
        mv(c.lbl_adv_mode, gx, r1, adv_mode_lw, row_h);
        mv(
            c.combo_adv_mode,
            gx + adv_mode_lw + gap,
            r1,
            (gw - adv_mode_lw - gap).max(200),
            sc(140, d),
        );
        let r2 = r1 + row_h + sc(8, d);
        let pw_btn_w = fit_w(c.btn_adv_set_pw, self.font_ui, 128, 22);
        let chk_w = fit_w(c.chk_adv_enc, self.font_ui, 340, 30)
            .min((gw - pw_btn_w - sc(180, d)).max(sc(340, d)));
        mv(c.chk_adv_enc, gx, r2, chk_w, btn_h);
        mv(c.btn_adv_set_pw, gx + chk_w + gap, r2, pw_btn_w, btn_h);
        mv(
            c.lbl_adv_pw_stat,
            gx + chk_w + pw_btn_w + gap * 2,
            r2,
            (gw - chk_w - pw_btn_w - gap * 2).max(110),
            btn_h,
        );
        let r3 = r2 + btn_h + sc(8, d);
        let snap_bw = ((gw - gap * 2) / 3).min(sc(280, d));
        place_row(
            &[
                (c.btn_adv_enc_snap, snap_bw),
                (c.btn_adv_dec_snap, snap_bw),
                (c.btn_adv_del_snap, snap_bw),
            ],
            gx,
            r3,
            btn_h,
            gap,
        );

        let g2_y = g1_y + g1_h + card_gap;
        let g2_h = sc(132, d);
        let s_hdr = g2_y + sc(8, d);
        mv(c.lbl_adv_hdr_sched, gx, s_hdr, gw, sc(20, d));
        let s1 = s_hdr + sc(22, d);
        let freq_lw = fit_w(c.lbl_adv_freq, self.font_ui, 76, 8);
        let time_lw = fit_w(c.lbl_adv_time, self.font_ui, 82, 8);
        let keep_lw = fit_w(c.lbl_adv_keep, self.font_ui, 76, 8);
        let freq_cb_w = sc(192, d);
        let time_ed_w = sc(62, d);
        let mut sx = gx;
        mv(c.lbl_adv_freq, sx, s1, freq_lw, row_h);
        sx += freq_lw + b_gap;
        mv(c.combo_adv_freq, sx, s1, freq_cb_w, sc(140, d));
        sx += freq_cb_w + gap * 2;
        mv(c.lbl_adv_time, sx, s1, time_lw, row_h);
        sx += time_lw + b_gap;
        mv(c.edit_adv_time, sx, s1 + sc(2, d), time_ed_w, sc(22, d));
        sx += time_ed_w + gap * 2;
        mv(c.lbl_adv_keep, sx, s1, keep_lw, row_h);
        sx += keep_lw + b_gap;
        mv(
            c.combo_adv_keep,
            sx,
            s1,
            (gx + gw - sx).clamp(sc(110, d), sc(184, d)),
            sc(140, d),
        );

        let s2 = s1 + row_h + sc(8, d);
        let amode_lw = fit_w(c.lbl_adv_amode, self.font_ui, 76, 8);
        let save_w = fit_w(c.btn_adv_sched_save, self.font_ui, 126, 22);
        let run_sched_w = fit_w(c.btn_adv_sched_run, self.font_ui, 92, 20);
        let del_sched_w = fit_w(c.btn_adv_sched_del, self.font_ui, 92, 20);
        let amode_cb_w = (gw - amode_lw - save_w - run_sched_w - del_sched_w - gap * 5)
            .clamp(sc(200, d), sc(280, d));
        mv(c.lbl_adv_amode, gx, s2, amode_lw, row_h);
        mv(
            c.combo_adv_amode,
            gx + amode_lw + b_gap,
            s2,
            amode_cb_w,
            sc(140, d),
        );
        let bx = gx + amode_lw + b_gap + amode_cb_w + gap * 2;
        place_row(
            &[
                (c.btn_adv_sched_save, save_w),
                (c.btn_adv_sched_run, run_sched_w),
                (c.btn_adv_sched_del, del_sched_w),
            ],
            bx,
            s2,
            btn_h,
            b_gap,
        );
        let s3 = s2 + btn_h + sc(6, d);
        mv(c.lbl_adv_sched_stat, gx, s3, gw, sc(20, d));

        let g3_y = g2_y + g2_h + card_gap;
        let g3_h = (ph - m - g3_y).max(sc(96, d));
        let t_hdr = g3_y + sc(8, d);
        mv(c.lbl_adv_hdr_tools, gx, t_hdr, gw, sc(20, d));
        let t1 = t_hdr + sc(22, d);
        mv(c.lbl_adv_tools, gx, t1, gw, sc(20, d));
        let t2 = t1 + sc(24, d);
        place_row(
            &[
                (
                    c.btn_adv_tools_ref,
                    fit_w(c.btn_adv_tools_ref, self.font_ui, 148, 22),
                ),
                (
                    c.btn_adv_open_log,
                    fit_w(c.btn_adv_open_log, self.font_ui, 168, 22),
                ),
            ],
            gx,
            t2,
            btn_h,
            gap,
        );

        // Proportional ListView columns (flush up to scrollbar, zero truncation)
        let sb_w = GetSystemMetrics(SM_CXVSCROLL) + sc(2, d);
        let (bk_c1, bk_c2, bk_c3) = (sc(112, d), sc(270, d), sc(215, d));
        let bk_c0 = (iw - bk_c1 - bk_c2 - bk_c3 - sb_w).max(sc(220, d));
        for (idx, cw) in [bk_c0, bk_c1, bk_c2, bk_c3].into_iter().enumerate() {
            SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, idx, cw as LPARAM);
        }

        let (rs_c1, rs_c2, rs_c3) = (sc(112, d), sc(270, d), sc(215, d));
        let rs_c0 = (iw - rs_c1 - rs_c2 - rs_c3 - sb_w).max(sc(220, d));
        for (idx, cw) in [rs_c0, rs_c1, rs_c2, rs_c3].into_iter().enumerate() {
            SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, idx, cw as LPARAM);
        }

        let (y_prog, prog_w) = (y_tab + tab_h + sc(8, d), sc(240, d));
        let y_log = y_prog + prog_h + sc(6, d);
        let (x_stat, stat_w) = (pad + prog_w + gap, (w - pad * 2 - prog_w - gap).max(120));
        let log_hb = (h - y_log - pad).max(52);
        mv(c.progress, pad, y_prog, prog_w, prog_h);
        mv(c.lbl_status, x_stat, y_prog, stat_w, prog_h);
        mv(c.edit_log, pad, y_log, w - pad * 2, log_hb);

        self.adv_cards = [
            RECT {
                left: m,
                top: g1_y,
                right: m + iw,
                bottom: g1_y + g1_h,
            },
            RECT {
                left: m,
                top: g2_y,
                right: m + iw,
                bottom: g2_y + g2_h,
            },
            RECT {
                left: m,
                top: g3_y,
                right: m + iw,
                bottom: g3_y + g3_h,
            },
        ];
    }

    unsafe fn update_tab_visibility(&self) {
        let c = &self.ctrl;
        ShowWindow(
            c.page_bk,
            if self.active_tab == 0 {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        ShowWindow(
            c.page_rs,
            if self.active_tab == 1 {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        ShowWindow(
            c.page_adv,
            if self.active_tab == 2 {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        for pg in [c.page_bk, c.page_rs, c.page_adv] {
            SetWindowPos(
                pg,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        SetWindowPos(
            c.tab,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let active_pg = match self.active_tab {
            1 => c.page_rs,
            2 => c.page_adv,
            _ => c.page_bk,
        };
        force_redraw_tree(active_pg);
        InvalidateRect(c.tab, std::ptr::null(), 0);
    }

    unsafe fn populate_backup_scan(&mut self) {
        self.backup.probed = probe_all_lang(build_builtin_items(), self.lang);
        self.backup.expandable = self
            .backup
            .probed
            .iter()
            .map(has_expandable_subitems)
            .collect();
        self.backup.checked = self.backup.probed.iter().map(|p| p.suggested_on).collect();
        self.backup.expanded.clear();
        self.backup.tree.clear();
        self.rebuild_backup_tree();
    }

    unsafe fn rebuild_backup_tree(&mut self) {
        let lv = self.ctrl.lv_backup;
        let lang = self.lang;
        self.suppress_lv_events = true;
        SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
        self.backup.rows.clear();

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
                root_idx: item_idx,
                path: Vec::new(),
                col2_tone: p.badge_tone,
                col3_tone,
            });
            let row = [col0.as_str(), cat.as_str(), &p.status_badge, scope.as_str()];
            lv_add_row(lv, row_pos, &row, self.backup.checked[item_idx]);

            if is_exp {
                if let Some(roots) = self.backup.tree.get(&p.item.id) {
                    let mut prefix = Vec::new();
                    insert_subtree_rows(
                        lv,
                        &mut self.backup.rows,
                        row_pos + 1,
                        item_idx,
                        &mut prefix,
                        roots,
                        lang,
                    );
                }
            }
        }
        self.suppress_lv_events = false;
        self.update_backup_summary();
    }

    unsafe fn ensure_backup_subitems(&mut self, item_idx: usize) -> bool {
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
            if list.is_empty() {
                self.backup.expandable[item_idx] = false;
                return false;
            }
            self.backup.tree.insert(id, list);
        }
        true
    }

    unsafe fn toggle_backup_expand(&mut self, lv_row: usize) -> bool {
        let Some(target) = self.backup.rows.get(lv_row).cloned() else {
            return false;
        };
        let lang = self.lang;
        let item_idx = target.root_idx;
        if target.path.is_empty() {
            if !self.ensure_backup_subitems(item_idx) {
                return false;
            }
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
            let roots_empty = self.backup.tree.get(&id).is_none_or(Vec::is_empty);
            if roots_empty {
                return false;
            }

            let lv = self.ctrl.lv_backup;
            self.suppress_lv_events = true;
            if self.backup.expanded.remove(&id) {
                collapse_visible_branch(lv, &mut self.backup.rows, lv_row);
                lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, false, &short));
            } else {
                self.backup.expanded.insert(id.clone());
                lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, true, &short));
                let roots = self.backup.tree.get(&id).cloned().unwrap_or_default();
                let mut prefix = Vec::new();
                insert_subtree_rows(
                    lv,
                    &mut self.backup.rows,
                    lv_row + 1,
                    item_idx,
                    &mut prefix,
                    &roots,
                    lang,
                );
            }
            self.suppress_lv_events = false;
            lv_select_row(lv, lv_row);
            return true;
        }

        let id = self.backup.probed[item_idx].item.id.clone();
        let Some(roots) = self.backup.tree.get_mut(&id) else {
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
        let mut prefix = target.path;
        insert_subtree_rows(
            lv,
            &mut self.backup.rows,
            lv_row + 1,
            item_idx,
            &mut prefix,
            &children,
            lang,
        );
        self.suppress_lv_events = false;
        lv_select_row(lv, lv_row);
        true
    }

    unsafe fn toggle_all_backup_expand(&mut self) {
        let lv = self.ctrl.lv_backup;
        let prev_sel = lv_selected_row(lv).and_then(|r| self.backup.rows.get(r).cloned());
        let expand_mode = has_collapsed_expandable(
            &self.backup.expandable,
            self.backup.probed.iter().map(|p| p.item.id.as_str()),
            &self.backup.expanded,
        );

        let old_cursor = SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_WAIT));
        if expand_mode {
            let mut expanded_any = false;
            let count = self.backup.probed.len();
            for idx in 0..count {
                if !self.backup.expandable.get(idx).copied().unwrap_or(false) {
                    continue;
                }
                let id = self.backup.probed[idx].item.id.clone();
                if self.backup.expanded.contains(&id) {
                    continue;
                }
                if self.ensure_backup_subitems(idx)
                    && self.backup.tree.get(&id).is_some_and(|v| !v.is_empty())
                {
                    self.backup.expanded.insert(id);
                    expanded_any = true;
                }
            }
            if !expanded_any && !self.backup.expanded.is_empty() {
                self.backup.expanded.clear();
                for roots in self.backup.tree.values_mut() {
                    collapse_tree_nodes(roots);
                }
            }
        } else {
            self.backup.expanded.clear();
            for roots in self.backup.tree.values_mut() {
                collapse_tree_nodes(roots);
            }
        }
        SetCursor(old_cursor);

        with_listview_redraw_paused(lv, || {
            self.rebuild_backup_tree();
            if let Some(target_row) = pick_row_after_rebuild(&self.backup.rows, prev_sel.as_ref()) {
                lv_select_row(lv, target_row);
            }
        });
    }

    unsafe fn set_all_backup_checks(&mut self, mode: i32) {
        self.suppress_lv_events = true;
        let lv = self.ctrl.lv_backup;
        let lang = self.lang;
        for (item_idx, p) in self.backup.probed.iter().enumerate() {
            let val = mode == 1 || (mode == 2 && p.suggested_on);
            self.backup.checked[item_idx] = val;
            if let Some(roots) = self.backup.tree.get_mut(&p.item.id) {
                for r in roots {
                    set_subtree_checked(r, val);
                }
            }
        }
        let probed = &self.backup.probed;
        let checked = &self.backup.checked;
        let tree = &self.backup.tree;
        for (lv_row, row) in self.backup.rows.iter_mut().enumerate() {
            let p = &probed[row.root_idx];
            if row.path.is_empty() {
                let base_note = builtin_item_texts(lang, &p.item.id)
                    .map_or(p.item.restore_note.as_str(), |t| t.restore_note);
                row.col3_tone = if p.item.needs_admin_restore {
                    CellTone::Amber
                } else {
                    CellTone::Muted
                };
                lv_set_checked(lv, lv_row, checked[row.root_idx]);
                lv_set_cell_text(lv, lv_row, 3, base_note);
            } else if let Some(node) = tree.get(&p.item.id).and_then(|r| node_at(r, &row.path)) {
                let (scope, tone) = node_scope_note_lang(node, lang);
                row.col3_tone = tone;
                lv_set_checked(lv, lv_row, node.checked);
                lv_set_cell_text(lv, lv_row, 3, &scope);
            }
        }
        self.suppress_lv_events = false;
        self.update_backup_summary();
    }

    unsafe fn on_backup_row_checked(&mut self, lv_row: usize, checked: bool) {
        let Some(row) = self.backup.rows.get(lv_row).cloned() else {
            return;
        };
        let Some(p) = self.backup.probed.get(row.root_idx) else {
            return;
        };
        let lang = self.lang;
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
        let lv = self.ctrl.lv_backup;
        self.suppress_lv_events = true;
        if row.path.is_empty() {
            self.backup.checked[row.root_idx] = checked;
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
            sync_visible_subtree_checks(lv, &mut self.backup.rows, roots, lv_row, checked, lang);
            sync_ancestor_checks(
                lv,
                &mut self.backup.rows,
                roots,
                &mut self.backup.checked[row.root_idx],
                row.root_idx,
                &row.path,
                &base_note,
                base_tone,
                lang,
            );
        }
        self.suppress_lv_events = false;
        self.update_backup_summary();
    }

    unsafe fn update_backup_summary(&self) {
        let builtin_count = self.backup.checked.iter().filter(|&&b| b).count();
        let appdata_count = self.backup.appdata.iter().filter(|c| c.checked).count();
        let custom_count = self.backup.custom.iter().filter(|c| c.checked).count();
        let total = builtin_count + appdata_count + custom_count;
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

        let app_lbl = fmt_appdata_btn(lang, appdata_count);
        let cus_lbl = fmt_custom_btn(lang, custom_count);
        let sum = fmt_backup_summary(
            lang,
            total,
            builtin_count,
            appdata_count,
            custom_count,
            mode_lbl,
        );
        set_window_text(self.ctrl.btn_bk_appdata, &app_lbl);
        set_window_text(self.ctrl.btn_bk_custom, &cus_lbl);
        set_window_text(self.ctrl.lbl_bk_summary, &sum);
        set_enabled(self.ctrl.btn_bk_run, !self.busy && total > 0);
    }

    unsafe fn repopulate_snapshot_combo(&mut self) {
        let cb = self.ctrl.combo_rs_snap;
        SendMessageW(cb, CB_RESETCONTENT, 0, 0);
        let add_cb = |text: &str| {
            let lw = to_wide(text);
            SendMessageW(cb, CB_ADDSTRING, 0, lw.as_ptr() as LPARAM);
        };
        if self.restore.snapshots.is_empty() {
            add_cb(tr(self.lang, K::NoSnapshotsFound));
            SendMessageW(cb, CB_SETCURSEL, 0, 0);
            self.restore.active = 0;
        } else {
            for snap in &self.restore.snapshots {
                add_cb(&snap.combo_label_lang(self.lang));
            }
            if self.restore.active >= self.restore.snapshots.len() {
                self.restore.active = 0;
            }
            SendMessageW(cb, CB_SETCURSEL, self.restore.active as WPARAM, 0);
        }
    }

    unsafe fn refresh_snapshots(&mut self) {
        let root = clean_root_input(&get_window_text(self.ctrl.edit_root));
        self.restore.last_root = root.to_string_lossy().to_string();
        self.restore.snapshots = discover_snapshots(&root);
        self.repopulate_snapshot_combo();
        self.load_active_snapshot_rows();
    }

    unsafe fn load_active_snapshot_rows(&mut self) {
        self.restore.checked.clear();
        self.restore.expandable.clear();
        self.restore.expanded.clear();
        self.restore.tree.clear();
        self.restore.package_keys.clear();

        if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
            self.restore.package_keys = snap.default_package_keys();
            for entry in &snap.manifest.items {
                self.restore.checked.push(entry.restorable);
                self.restore.expandable.push(has_restore_subitems(
                    entry,
                    &snap.snapshot_dir.join(&entry.subdir),
                    snap.encrypted,
                ));
            }
        }
        self.rebuild_restore_tree();
    }

    unsafe fn rebuild_restore_tree(&mut self) {
        let lv = self.ctrl.lv_restore;
        let lang = self.lang;
        self.suppress_lv_events = true;
        SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
        self.restore.rows.clear();

        if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
            for (entry_idx, entry) in snap.manifest.items.iter().enumerate() {
                let (short_name, cat, action, base_notes, col2_tone, base_col3_tone) =
                    snap.format_restore_row_lang(entry, lang);
                let expandable = self.restore.expandable[entry_idx];
                let is_exp = expandable && self.restore.expanded.contains(&entry.id);
                let col0 = format_parent_label(expandable, is_exp, &short_name);
                let (notes, col3_tone) = self
                    .restore
                    .tree
                    .get(&entry.id)
                    .map(|s| summarize_tree_scope_lang(&base_notes, base_col3_tone, s, lang))
                    .unwrap_or((base_notes, base_col3_tone));

                let pos = self.restore.rows.len();
                self.restore.rows.push(VisibleRow {
                    root_idx: entry_idx,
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

                if is_exp {
                    if let Some(roots) = self.restore.tree.get(&entry.id) {
                        let mut prefix = Vec::new();
                        insert_subtree_rows(
                            lv,
                            &mut self.restore.rows,
                            pos + 1,
                            entry_idx,
                            &mut prefix,
                            roots,
                            lang,
                        );
                    }
                }
            }
        }
        self.suppress_lv_events = false;
        self.update_restore_summary();
    }

    unsafe fn ensure_restore_subitems(&mut self, entry_idx: usize) -> bool {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return false;
        };
        if snap.encrypted {
            return false;
        }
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
            let mut list = probe_restore_children_lang(
                entry,
                &snap.snapshot_dir.join(&entry.subdir),
                self.lang,
            );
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

    unsafe fn toggle_restore_expand(&mut self, lv_row: usize) -> bool {
        let Some(target) = self.restore.rows.get(lv_row).cloned() else {
            return false;
        };
        let lang = self.lang;
        let entry_idx = target.root_idx;
        if target.path.is_empty() {
            if !self.ensure_restore_subitems(entry_idx) {
                return false;
            }
            let (id, short) = {
                let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                    return false;
                };
                let entry = &snap.manifest.items[entry_idx];
                let (short_name, _, _, _, _, _) = snap.format_restore_row_lang(entry, lang);
                (entry.id.clone(), short_name)
            };
            if self.restore.tree.get(&id).is_none_or(Vec::is_empty) {
                return false;
            }

            let lv = self.ctrl.lv_restore;
            self.suppress_lv_events = true;
            if self.restore.expanded.remove(&id) {
                collapse_visible_branch(lv, &mut self.restore.rows, lv_row);
                lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, false, &short));
            } else {
                self.restore.expanded.insert(id.clone());
                lv_set_cell_text(lv, lv_row, 0, &format_parent_label(true, true, &short));
                let roots = self.restore.tree.get(&id).cloned().unwrap_or_default();
                let mut prefix = Vec::new();
                insert_subtree_rows(
                    lv,
                    &mut self.restore.rows,
                    lv_row + 1,
                    entry_idx,
                    &mut prefix,
                    &roots,
                    lang,
                );
            }
            self.suppress_lv_events = false;
            lv_select_row(lv, lv_row);
            return true;
        }

        let id = {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return false;
            };
            snap.manifest.items[entry_idx].id.clone()
        };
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
        let mut prefix = target.path;
        insert_subtree_rows(
            lv,
            &mut self.restore.rows,
            lv_row + 1,
            entry_idx,
            &mut prefix,
            &children,
            lang,
        );
        self.suppress_lv_events = false;
        lv_select_row(lv, lv_row);
        true
    }

    unsafe fn toggle_all_restore_expand(&mut self) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let entry_ids: Vec<String> = snap.manifest.items.iter().map(|e| e.id.clone()).collect();
        if entry_ids.is_empty() || !self.restore.expandable.iter().any(|&e| e) {
            show_msg(
                self.hwnd,
                tr(self.lang, K::TitleTreeView),
                tr(self.lang, K::MsgRestoreTreeNoExpand),
                MB_ICONINFORMATION,
            );
            return;
        }

        let lv = self.ctrl.lv_restore;
        let prev_sel = lv_selected_row(lv).and_then(|r| self.restore.rows.get(r).cloned());
        let expand_mode = has_collapsed_expandable(
            &self.restore.expandable,
            entry_ids.iter().map(String::as_str),
            &self.restore.expanded,
        );

        let old_cursor = SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_WAIT));
        if expand_mode {
            let mut expanded_any = false;
            for (idx, id) in entry_ids.iter().enumerate() {
                if !self.restore.expandable.get(idx).copied().unwrap_or(false) {
                    continue;
                }
                if self.restore.expanded.contains(id) {
                    continue;
                }
                if self.ensure_restore_subitems(idx)
                    && self.restore.tree.get(id).is_some_and(|v| !v.is_empty())
                {
                    self.restore.expanded.insert(id.clone());
                    expanded_any = true;
                }
            }
            if !expanded_any {
                if !self.restore.expanded.is_empty() {
                    self.restore.expanded.clear();
                    for roots in self.restore.tree.values_mut() {
                        collapse_tree_nodes(roots);
                    }
                } else {
                    SetCursor(old_cursor);
                    show_msg(
                        self.hwnd,
                        tr(self.lang, K::TitleTreeView),
                        tr(self.lang, K::MsgRestoreTreeNoExpand),
                        MB_ICONINFORMATION,
                    );
                    return;
                }
            }
        } else {
            self.restore.expanded.clear();
            for roots in self.restore.tree.values_mut() {
                collapse_tree_nodes(roots);
            }
        }
        SetCursor(old_cursor);

        with_listview_redraw_paused(lv, || {
            self.rebuild_restore_tree();
            if let Some(target_row) = pick_row_after_rebuild(&self.restore.rows, prev_sel.as_ref())
            {
                lv_select_row(lv, target_row);
            }
        });
    }

    unsafe fn set_all_restore_checks(&mut self, mode: i32) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let lang = self.lang;
        self.suppress_lv_events = true;
        let lv = self.ctrl.lv_restore;
        for (entry_idx, entry) in snap.manifest.items.iter().enumerate() {
            let val = mode == 1 || (mode == 2 && entry.restorable);
            self.restore.checked[entry_idx] = val;
            if let Some(roots) = self.restore.tree.get_mut(&entry.id) {
                for r in roots {
                    set_subtree_checked(r, val);
                }
            }
        }
        let checked = &self.restore.checked;
        let tree = &self.restore.tree;
        for (lv_row, row) in self.restore.rows.iter_mut().enumerate() {
            let entry = &snap.manifest.items[row.root_idx];
            if row.path.is_empty() {
                let (_, _, _, base_notes, _, base_tone) = snap.format_restore_row_lang(entry, lang);
                row.col3_tone = base_tone;
                lv_set_checked(lv, lv_row, checked[row.root_idx]);
                lv_set_cell_text(lv, lv_row, 3, &base_notes);
            } else if let Some(node) = tree.get(&entry.id).and_then(|r| node_at(r, &row.path)) {
                let (scope, tone) = node_scope_note_lang(node, lang);
                row.col3_tone = tone;
                lv_set_checked(lv, lv_row, node.checked);
                lv_set_cell_text(lv, lv_row, 3, &scope);
            }
        }
        self.suppress_lv_events = false;
        self.update_restore_summary();
    }

    unsafe fn on_restore_row_checked(&mut self, lv_row: usize, checked: bool) {
        let Some(row) = self.restore.rows.get(lv_row).cloned() else {
            return;
        };
        let lang = self.lang;
        let (id, base_notes, base_tone) = {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            let entry = &snap.manifest.items[row.root_idx];
            let (_, _, _, base_notes, _, base_tone) = snap.format_restore_row_lang(entry, lang);
            (entry.id.clone(), base_notes, base_tone)
        };
        let lv = self.ctrl.lv_restore;
        self.suppress_lv_events = true;
        if row.path.is_empty() {
            self.restore.checked[row.root_idx] = checked;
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
            sync_visible_subtree_checks(lv, &mut self.restore.rows, roots, lv_row, checked, lang);
            sync_ancestor_checks(
                lv,
                &mut self.restore.rows,
                roots,
                &mut self.restore.checked[row.root_idx],
                row.root_idx,
                &row.path,
                &base_notes,
                base_tone,
                lang,
            );
        }
        self.suppress_lv_events = false;
        self.update_restore_summary();
    }

    unsafe fn update_restore_summary(&self) {
        let count = self.restore.checked.iter().filter(|&&b| b).count();
        let snap = self.restore.snapshots.get(self.restore.active);
        let total_pkgs = snap.map_or(0, |s| s.all_packages().len());
        let has_pkgs = total_pkgs > 0;
        let lang = self.lang;

        let (wg_txt, sum_txt) = match snap {
            Some(s) => (
                fmt_reinstall_btn(lang, self.restore.package_keys.len(), total_pkgs),
                fmt_restore_summary(lang, count, &s.display_name, s.encrypted),
            ),
            None => (
                fmt_reinstall_btn(lang, 0, 0),
                tr(lang, K::NoSnapshotSelected).to_string(),
            ),
        };
        set_window_text(self.ctrl.btn_rs_winget, &wg_txt);
        set_window_text(self.ctrl.lbl_rs_summary, &sum_txt);
        set_enabled(self.ctrl.btn_rs_winget, !self.busy && has_pkgs);
        set_enabled(
            self.ctrl.btn_rs_run,
            !self.busy && snap.is_some() && count > 0,
        );
        self.update_advanced_buttons();
    }

    unsafe fn update_advanced_buttons(&self) {
        let snap = self.restore.snapshots.get(self.restore.active);
        let enc = snap.is_some_and(|s| s.encrypted);
        set_enabled(
            self.ctrl.btn_adv_enc_snap,
            !self.busy && snap.is_some() && !enc,
        );
        set_enabled(self.ctrl.btn_adv_dec_snap, !self.busy && enc);
        set_enabled(self.ctrl.btn_adv_del_snap, !self.busy && snap.is_some());
        set_enabled(
            self.ctrl.btn_adv_set_pw,
            !self.busy && self.adv.encrypt_enabled,
        );

        let pw_stat = tr(
            self.lang,
            if !self.adv.encrypt_enabled {
                K::PwStatOff
            } else if self.adv.password.is_some() {
                K::PwStatSet
            } else {
                K::PwStatPrompt
            },
        );
        set_window_text(self.ctrl.lbl_adv_pw_stat, pw_stat);
    }

    unsafe fn load_advanced_defaults(&mut self) {
        let cfg_path = default_config_path();
        if let Ok(cfg) = load_auto_config(&cfg_path) {
            let freq_idx = match cfg.frequency {
                ScheduleFrequency::Daily => 0,
                ScheduleFrequency::Weekly => 1,
                ScheduleFrequency::OnLogon => 2,
            };
            SendMessageW(self.ctrl.combo_adv_freq, CB_SETCURSEL, freq_idx, 0);
            set_window_text(self.ctrl.edit_adv_time, &cfg.time_hhmm);
            SendMessageW(
                self.ctrl.combo_adv_amode,
                CB_SETCURSEL,
                usize::from(!cfg.incremental),
                0,
            );
            let keep_idx = match cfg.keep_last_n {
                0 => 0,
                3 => 1,
                5 => 2,
                _ => 3,
            };
            SendMessageW(self.ctrl.combo_adv_keep, CB_SETCURSEL, keep_idx, 0);
        }
        self.refresh_schedule_status();
        self.update_advanced_buttons();
    }

    unsafe fn refresh_schedule_status(&self) {
        let stat = query_scheduled_task_status_lang(self.lang);
        set_window_text(self.ctrl.lbl_adv_sched_stat, &stat);
    }

    unsafe fn refresh_tools_status(&mut self) {
        self.adv.tools_checked = true;
        set_window_text(self.ctrl.lbl_adv_tools, tr(self.lang, K::CheckingCliTools));
        let (wg, sc_st, ch_st) = (has_winget(), has_scoop(), has_choco());
        self.adv.tools_status = Some((wg, sc_st, ch_st));
        self.set_tools_status_label(wg, sc_st, ch_st);
    }

    unsafe fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        let c = &self.ctrl;
        let extra = [
            c.edit_root,
            c.btn_browse,
            c.btn_update,
            c.combo_rs_snap,
            c.combo_lang,
            c.tab,
        ];
        for h in extra
            .into_iter()
            .chain(c.bk_buttons())
            .chain(c.rs_buttons())
            .chain(c.adv_controls())
        {
            set_enabled(h, !busy);
        }
        if !busy {
            self.update_backup_summary();
            self.update_restore_summary();
        }
    }

    unsafe fn begin_worker(&mut self, total: usize, header_log: &str) {
        self.set_busy(true);
        self.append_log(header_log);
        SendMessageW(
            self.ctrl.progress,
            PBM_SETRANGE32,
            0,
            total.max(1) as LPARAM,
        );
        SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
    }

    unsafe fn append_log(&mut self, line: &str) {
        if !self.log_text.is_empty() {
            self.log_text.push_str("\r\n");
        }
        self.log_text.push_str(line);
        set_window_text(self.ctrl.edit_log, &self.log_text);
        let len = GetWindowTextLengthW(self.ctrl.edit_log) as WPARAM;
        SendMessageW(self.ctrl.edit_log, EM_SETSEL, len, len as LPARAM);
        SendMessageW(self.ctrl.edit_log, EM_SCROLLCARET, 0, 0);
    }

    unsafe fn show_modal(
        &self,
        title: &str,
        cols: (&str, &str),
        rows: Vec<ChecklistRow>,
        allow_add: bool,
    ) -> Option<Vec<ChecklistRow>> {
        show_checklist_dialog(
            self.hwnd,
            self.hinst,
            self.icon_big,
            self.icon_small,
            self.dpi,
            title,
            cols,
            rows,
            allow_add,
            self.theme.dark,
            self.lang,
        )
    }

    unsafe fn open_appdata_picker(&mut self) {
        let lang = self.lang;
        if self.backup.appdata.is_empty() {
            set_window_text(self.ctrl.lbl_status, tr(lang, K::ScanningAppData));
            self.backup.appdata = scan_appdata_choices();
            set_window_text(self.ctrl.lbl_status, tr(lang, K::Ready));
        }
        let rows: Vec<_> = self
            .backup
            .appdata
            .iter()
            .map(|c| ChecklistRow::new(c.label(), &c.badge, c.checked))
            .collect();
        let title = tr(lang, K::TitleAppDataPicker);
        if let Some(updated) = self.show_modal(
            title,
            (tr(lang, K::ColAppDataFolder), tr(lang, K::ColDetectedSize)),
            rows,
            false,
        ) {
            for (i, r) in updated.into_iter().enumerate() {
                if let Some(c) = self.backup.appdata.get_mut(i) {
                    c.checked = r.checked;
                }
            }
            self.update_backup_summary();
        }
    }

    unsafe fn open_custom_paths_picker(&mut self) {
        let lang = self.lang;
        let rows: Vec<_> = self
            .backup
            .custom
            .iter()
            .map(|c| ChecklistRow::new(c.path.to_string_lossy(), &c.badge, c.checked))
            .collect();
        let title = tr(lang, K::TitleCustomPicker);
        if let Some(updated) = self.show_modal(
            title,
            (tr(lang, K::ColSourcePath), tr(lang, K::ColSize)),
            rows,
            true,
        ) {
            self.backup.custom = updated
                .into_iter()
                .map(|r| CustomChoice {
                    path: PathBuf::from(r.col1),
                    badge: r.col2,
                    checked: r.checked,
                })
                .collect();
            self.update_backup_summary();
        }
    }

    unsafe fn open_packages_picker(&mut self) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let all_pkgs = snap.all_packages();
        if all_pkgs.is_empty() {
            return;
        }
        let latest = tr(lang, K::VerLatest);
        let rows: Vec<_> = all_pkgs
            .iter()
            .map(|p| {
                let k = p.key();
                ChecklistRow::new(
                    p.display_label(),
                    p.version.as_deref().unwrap_or(latest),
                    self.restore.package_keys.iter().any(|x| x == &k),
                )
            })
            .collect();
        let keys_map: Vec<String> = all_pkgs.iter().map(|p| p.key()).collect();
        let title = tr(lang, K::TitlePackagesPicker);
        if let Some(updated) = self.show_modal(
            title,
            (tr(lang, K::ColPackage), tr(lang, K::ColVersion)),
            rows,
            false,
        ) {
            self.restore.package_keys = updated
                .into_iter()
                .enumerate()
                .filter(|(_, r)| r.checked)
                .filter_map(|(i, _)| keys_map.get(i).cloned())
                .collect();
            self.update_restore_summary();
        }
    }

    fn collect_backup_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut out = HashMap::new();
        for (id, roots) in &self.backup.tree {
            if let Some(picked) = collect_tree_selection(roots) {
                out.insert(id.clone(), picked);
            }
        }
        out
    }

    fn collect_restore_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut out = HashMap::new();
        for (id, roots) in &self.restore.tree {
            if let Some(picked) = collect_tree_selection(roots) {
                out.insert(id.clone(), picked);
            }
        }
        out
    }

    unsafe fn start_backup(&mut self, single_item: Option<usize>) {
        let lang = self.lang;
        let raw_root = clean_root_input(&get_window_text(self.ctrl.edit_root));
        if raw_root.as_os_str().is_empty() {
            show_msg(
                self.hwnd,
                tr(lang, K::MainWindowTitle),
                tr(lang, K::MsgChooseValidFolder),
                MB_ICONWARNING,
            );
            return;
        }
        let backup_root = normalize_backup_target_root(raw_root);
        let selection = if let Some(idx) = single_item {
            let Some(p) = self.backup.probed.get(idx) else {
                return;
            };
            BackupSelection {
                builtin: vec![p.item.clone()],
                appdata: Vec::new(),
                custom: Vec::new(),
            }
        } else {
            collect_backup_selection(
                &self.backup.probed,
                &self.backup.checked,
                &self.backup.appdata,
                &self.backup.custom,
            )
        };
        let total = selection.total();
        if total == 0 {
            return;
        }

        let password = if self.adv.encrypt_enabled {
            if let Some(pw) = &self.adv.password {
                Some(pw.clone())
            } else {
                let Some(pw) = prompt_password_dialog(
                    self.hwnd,
                    self.hinst,
                    self.icon_big,
                    self.icon_small,
                    self.dpi,
                    tr(lang, K::TitleSetProtectPw),
                    tr(lang, K::PromptSetProtectPw),
                    true,
                    self.theme.dark,
                    lang,
                ) else {
                    return;
                };
                self.adv.password = Some(pw.clone());
                self.update_advanced_buttons();
                Some(pw)
            }
        } else {
            None
        };

        let (stamp, created_iso) = local_timestamps();
        let backup_dir = if self.adv.incremental && single_item.is_none() {
            backup_root.join("Backup_Latest")
        } else {
            backup_root.join(format!("Backup_{stamp}"))
        };
        let mode_desc = tr(
            lang,
            if self.adv.incremental && single_item.is_none() {
                if password.is_some() {
                    K::ModeDescEncInc
                } else {
                    K::ModeDescInc
                }
            } else if password.is_some() {
                K::ModeDescEncSnap
            } else {
                K::ModeDescSnap
            },
        );

        let dir_disp = backup_dir.display().to_string();
        let confirm = fmt_confirm_backup(lang, total, &dir_disp, mode_desc);
        if !ask_yes_no(self.hwnd, tr(lang, K::TitleConfirmBackup), &confirm) {
            return;
        }

        let opts = BackupOptions {
            incremental: self.adv.incremental && single_item.is_none(),
            password,
            builtin_subkeys: self.collect_backup_subkeys(),
            lang,
            ..Default::default()
        };

        let hdr = fmt_log_starting_backup(lang, total, mode_desc, &dir_disp);
        self.begin_worker(total, &hdr);
        spawn_backup_worker(
            self.hwnd as isize,
            self.tx.clone(),
            backup_dir,
            created_iso,
            selection,
            opts,
        );
    }

    unsafe fn start_restore(&mut self, single_entry: Option<usize>) {
        let lang = self.lang;
        let (snap_dir, snap_name, snap_user, snap_encrypted, all_pkgs) = {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            (
                snap.snapshot_dir.clone(),
                snap.display_name.clone(),
                snap.manifest.username.clone(),
                snap.encrypted,
                snap.all_packages(),
            )
        };
        let entries: Vec<ManifestEntry> = if let Some(idx) = single_entry {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            let Some(e) = snap.manifest.items.get(idx) else {
                return;
            };
            vec![e.clone()]
        } else {
            let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
                return;
            };
            collect_restore_entries(&snap.manifest.items, &self.restore.checked)
        };
        if entries.is_empty() {
            return;
        }

        let password = if snap_encrypted {
            let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
            let Some(pw) = prompt_password_dialog(
                self.hwnd,
                self.hinst,
                self.icon_big,
                self.icon_small,
                self.dpi,
                tr(lang, K::TitleUnlockSnap),
                &prompt,
                false,
                self.theme.dark,
                lang,
            ) else {
                return;
            };
            Some(pw)
        } else {
            None
        };

        let warn = build_restore_warning_lang(&snap_name, &entries, self.is_admin, lang);
        if !ask_yes_no(self.hwnd, tr(lang, K::TitleConfirmRestore), &warn) {
            return;
        }

        let selected_keys: HashSet<String> = self.restore.package_keys.iter().cloned().collect();
        let selected_packages = all_pkgs
            .into_iter()
            .filter(|p| selected_keys.contains(&p.key()))
            .collect();

        let opts = RestoreOptions {
            password,
            selected_packages,
            item_subkeys: self.collect_restore_subkeys(),
            lang,
        };

        let hdr = fmt_log_starting_restore(lang, entries.len(), &snap_dir.display().to_string());
        self.begin_worker(entries.len(), &hdr);
        spawn_restore_worker(
            self.hwnd as isize,
            self.tx.clone(),
            snap_dir,
            snap_user,
            entries,
            opts,
        );
    }

    unsafe fn open_backup_item_source(&self, item_idx: usize) {
        let Some(p) = self.backup.probed.get(item_idx) else {
            return;
        };
        let path: Option<PathBuf> = match &p.item.strategy {
            crate::items::ItemStrategy::FolderPairs { pairs, .. } => pairs
                .iter()
                .find(|(_, d)| d.exists())
                .map(|(_, d)| d.clone()),
            crate::items::ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                Some(user_data_dir.clone())
            }
            crate::items::ItemStrategy::FirefoxBrowser => {
                Some(appdata_roaming().join("Mozilla").join("Firefox"))
            }
            crate::items::ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
            crate::items::ItemStrategy::UserFonts => Some(
                appdata_local()
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            ),
            crate::items::ItemStrategy::HostsFile => {
                Some(PathBuf::from(r"C:\Windows\System32\drivers\etc"))
            }
            _ => None,
        };
        match path {
            Some(dir) if dir.exists() => {
                let target = if dir.is_file() {
                    dir.parent().unwrap_or(&dir)
                } else {
                    dir.as_path()
                };
                open_in_explorer(target);
            }
            _ => show_msg(
                self.hwnd,
                tr(self.lang, K::TitleOpenSource),
                tr(self.lang, K::MsgNoLocalFolder),
                MB_ICONINFORMATION,
            ),
        }
    }

    unsafe fn open_restore_item_target(&self, entry_idx: usize) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let path = match entry.kind {
            EntryKind::AppDataRoaming => entry
                .target_name
                .as_ref()
                .map(|n| appdata_roaming().join(n)),
            EntryKind::AppDataLocal => entry.target_name.as_ref().map(|n| appdata_local().join(n)),
            EntryKind::CustomPath => entry
                .original_path
                .as_deref()
                .map(|o| remap_user_path(std::path::Path::new(o), &snap.manifest.username)),
            EntryKind::BuiltIn => {
                let builtins = build_builtin_items();
                if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                    match &def.strategy {
                        crate::items::ItemStrategy::FolderPairs { pairs, .. } => {
                            pairs.first().map(|(_, p)| p.clone())
                        }
                        crate::items::ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                            Some(user_data_dir.clone())
                        }
                        crate::items::ItemStrategy::FirefoxBrowser => {
                            Some(appdata_roaming().join("Mozilla").join("Firefox"))
                        }
                        crate::items::ItemStrategy::CodeEditor { user_dir, .. } => {
                            Some(user_dir.clone())
                        }
                        crate::items::ItemStrategy::HostsFile => {
                            Some(PathBuf::from(r"C:\Windows\System32\drivers\etc"))
                        }
                        _ => Some(user_profile()),
                    }
                } else {
                    None
                }
            }
        };
        if let Some(p) = path {
            let open_p = if p.exists() {
                if p.is_file() {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                }
            } else {
                p.parent().unwrap_or(&p).to_path_buf()
            };
            if open_p.exists() {
                open_in_explorer(&open_p);
                return;
            }
        }
        show_msg(
            self.hwnd,
            tr(self.lang, K::TitleOpenTarget),
            tr(self.lang, K::MsgTargetNotExist),
            MB_ICONINFORMATION,
        );
    }

    unsafe fn show_backup_context_menu(&mut self, lv_row: usize, pt: POINT) {
        let Some(row) = self.backup.rows.get(lv_row).cloned() else {
            return;
        };
        let lang = self.lang;
        let item_idx = row.root_idx;
        let Some(p) = self.backup.probed.get(item_idx) else {
            return;
        };
        let (expandable, is_exp, nested_src) = if row.path.is_empty() {
            let exp = self.backup.expandable[item_idx];
            (exp, exp && self.backup.expanded.contains(&p.item.id), None)
        } else if let Some(node) = self
            .backup
            .tree
            .get(&p.item.id)
            .and_then(|r| node_at(r, &row.path))
        {
            (node.expandable, node.expanded, node.fs_path.clone())
        } else {
            (false, false, None)
        };
        let is_chk = lv_is_checked(self.ctrl.lv_backup, lv_row);

        let menu = CreatePopupMenu();
        let add = |id: usize, txt: &str, enabled: bool| {
            let w = to_wide(txt);
            let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
            AppendMenuW(menu, flags, id, w.as_ptr());
        };
        add(
            CTX_BK_TOGGLE,
            tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }),
            true,
        );
        add(
            CTX_BK_EXPAND,
            tr(lang, if is_exp { K::CtxCollapse } else { K::CtxExpand }),
            expandable,
        );
        add(CTX_BK_RUN_ONE, tr(lang, K::CtxBackupOne), true);
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        add(CTX_BK_OPEN_SRC, tr(lang, K::CtxOpenSource), true);

        SetForegroundWindow(self.hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            self.hwnd,
            std::ptr::null(),
        ) as usize;
        DestroyMenu(menu);

        match cmd {
            CTX_BK_TOGGLE => {
                lv_set_checked(self.ctrl.lv_backup, lv_row, !is_chk);
                self.on_backup_row_checked(lv_row, !is_chk);
            }
            CTX_BK_EXPAND => {
                self.toggle_backup_expand(lv_row);
            }
            CTX_BK_RUN_ONE => self.start_backup(Some(item_idx)),
            CTX_BK_OPEN_SRC => {
                if let Some(dir) = nested_src.filter(|d| d.exists()) {
                    let target = if dir.is_file() {
                        dir.parent().unwrap_or(&dir).to_path_buf()
                    } else {
                        dir
                    };
                    open_in_explorer(&target);
                } else {
                    self.open_backup_item_source(item_idx);
                }
            }
            _ => {}
        }
    }

    unsafe fn show_restore_context_menu(&mut self, lv_row: usize, pt: POINT) {
        let Some(row) = self.restore.rows.get(lv_row).cloned() else {
            return;
        };
        let lang = self.lang;
        let entry_idx = row.root_idx;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let is_chk = lv_is_checked(self.ctrl.lv_restore, lv_row);
        let is_custom = entry.kind == EntryKind::CustomPath;
        let is_plain = !snap.encrypted;
        let (expandable, is_exp, nested_bak) = if row.path.is_empty() {
            let exp = self.restore.expandable[entry_idx];
            (exp, exp && self.restore.expanded.contains(&entry.id), None)
        } else if let Some(node) = self
            .restore
            .tree
            .get(&entry.id)
            .and_then(|r| node_at(r, &row.path))
        {
            (node.expandable, node.expanded, node.fs_path.clone())
        } else {
            (false, false, None)
        };
        let restorable = entry.restorable;

        let menu = CreatePopupMenu();
        let add = |id: usize, txt: &str, enabled: bool| {
            let w = to_wide(txt);
            let flags = MF_STRING | if enabled { 0 } else { MF_GRAYED };
            AppendMenuW(menu, flags, id, w.as_ptr());
        };
        add(
            CTX_RS_TOGGLE,
            tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }),
            true,
        );
        add(
            CTX_RS_EXPAND,
            tr(lang, if is_exp { K::CtxCollapse } else { K::CtxExpand }),
            expandable,
        );
        add(CTX_RS_RUN_ONE, tr(lang, K::CtxRestoreOne), restorable);
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        add(CTX_RS_OPEN_BAK, tr(lang, K::CtxOpenBackupSub), is_plain);
        add(CTX_RS_OPEN_DST, tr(lang, K::CtxOpenTarget), true);
        add(CTX_RS_EDIT_PATH, tr(lang, K::CtxEditCustomPath), is_custom);
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        add(CTX_RS_DELETE_ITEM, tr(lang, K::CtxDeleteFromSnap), is_plain);

        SetForegroundWindow(self.hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            self.hwnd,
            std::ptr::null(),
        ) as usize;
        DestroyMenu(menu);

        match cmd {
            CTX_RS_TOGGLE => {
                lv_set_checked(self.ctrl.lv_restore, lv_row, !is_chk);
                self.on_restore_row_checked(lv_row, !is_chk);
            }
            CTX_RS_EXPAND => {
                self.toggle_restore_expand(lv_row);
            }
            CTX_RS_RUN_ONE => self.start_restore(Some(entry_idx)),
            CTX_RS_OPEN_BAK => {
                if let Some(dir) = nested_bak.filter(|d| d.exists()) {
                    let target = if dir.is_file() {
                        dir.parent().unwrap_or(&dir).to_path_buf()
                    } else {
                        dir
                    };
                    open_in_explorer(&target);
                } else if let Some(s) = self.restore.snapshots.get(self.restore.active) {
                    if let Some(e) = s.manifest.items.get(entry_idx) {
                        let p = s.snapshot_dir.join(&e.subdir);
                        if p.exists() {
                            open_in_explorer(&p);
                        }
                    }
                }
            }
            CTX_RS_OPEN_DST => self.open_restore_item_target(entry_idx),
            CTX_RS_EDIT_PATH => {
                let (curr, label) = {
                    let Some(s) = self.restore.snapshots.get(self.restore.active) else {
                        return;
                    };
                    let Some(e) = s.manifest.items.get(entry_idx) else {
                        return;
                    };
                    (
                        e.original_path.clone().unwrap_or_default(),
                        e.display.clone(),
                    )
                };
                if let Some(new_p) = prompt_text_dialog(
                    self.hwnd,
                    self.hinst,
                    self.icon_big,
                    self.icon_small,
                    self.dpi,
                    tr(lang, K::TitleEditTargetPath),
                    &fmt_edit_target_prompt(lang, &label),
                    &curr,
                    self.theme.dark,
                    lang,
                ) {
                    if let Some(s) = self.restore.snapshots.get_mut(self.restore.active) {
                        match update_custom_entry_target_lang(s, entry_idx, &new_p, lang) {
                            Ok(()) => {
                                self.append_log(&fmt_log_updated_target(lang, &new_p));
                                self.load_active_snapshot_rows();
                            }
                            Err(e) => show_msg(
                                self.hwnd,
                                tr(lang, K::TitleUpdateFailed),
                                &format!("{:#}", e),
                                MB_ICONERROR,
                            ),
                        }
                    }
                }
            }
            CTX_RS_DELETE_ITEM => {
                let item_name = {
                    let Some(s) = self.restore.snapshots.get(self.restore.active) else {
                        return;
                    };
                    let Some(e) = s.manifest.items.get(entry_idx) else {
                        return;
                    };
                    s.format_restore_row_lang(e, lang).0
                };
                let msg = fmt_confirm_delete_item(lang, &item_name);
                if ask_yes_no(self.hwnd, tr(lang, K::TitleDeleteFromSnap), &msg) {
                    if let Some(s) = self.restore.snapshots.get_mut(self.restore.active) {
                        match delete_entry_from_snapshot_lang(s, entry_idx, lang) {
                            Ok(()) => {
                                self.append_log(&fmt_log_deleted_item(lang, &item_name));
                                self.refresh_snapshots();
                            }
                            Err(e) => show_msg(
                                self.hwnd,
                                tr(lang, K::TitleDeleteFailed),
                                &format!("{:#}", e),
                                MB_ICONERROR,
                            ),
                        }
                    }
                }
            }
            _ => {}
        }
    }

    unsafe fn encrypt_or_unlock_selected_snapshot(&mut self, encrypt: bool) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let title = tr(
            lang,
            if encrypt {
                K::TitleEncryptSnap
            } else {
                K::TitleDecryptSnap
            },
        );
        let prompt = if encrypt {
            fmt_encrypt_snap_prompt(lang, &snap.display_name)
        } else {
            fmt_decrypt_snap_prompt(lang, &snap.display_name)
        };
        let Some(pw) = prompt_password_dialog(
            self.hwnd,
            self.hinst,
            self.icon_big,
            self.icon_small,
            self.dpi,
            title,
            &prompt,
            encrypt,
            self.theme.dark,
            lang,
        ) else {
            return;
        };
        let dir = snap.snapshot_dir.clone();
        self.begin_worker(1, &format!("=== {title} {} ===", dir.display()));
        spawn_snapshot_crypto_worker(self.hwnd as isize, self.tx.clone(), dir, pw, encrypt, lang);
    }

    unsafe fn delete_selected_snapshot(&mut self) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let dir_str = snap.snapshot_dir.display().to_string();
        let msg = fmt_confirm_delete_snap(lang, &dir_str);
        if !ask_yes_no(self.hwnd, tr(lang, K::TitleDeleteSnap), &msg) {
            return;
        }
        let dir = snap.snapshot_dir.clone();
        match delete_snapshot_dir_lang(&dir, lang) {
            Ok(()) => {
                self.append_log(&fmt_log_deleted_snap(lang, &dir_str));
                self.refresh_snapshots();
            }
            Err(e) => show_msg(
                self.hwnd,
                tr(lang, K::TitleDeleteFailed),
                &format!("{:#}", e),
                MB_ICONERROR,
            ),
        }
    }

    fn build_auto_config_from_ui(&self) -> AutoBackupConfig {
        let raw_root = clean_root_input(&unsafe { get_window_text(self.ctrl.edit_root) });
        let backup_root = normalize_backup_target_root(raw_root);
        let freq_idx = unsafe { SendMessageW(self.ctrl.combo_adv_freq, CB_GETCURSEL, 0, 0) };
        let frequency = match freq_idx {
            1 => ScheduleFrequency::Weekly,
            2 => ScheduleFrequency::OnLogon,
            _ => ScheduleFrequency::Daily,
        };
        let time_hhmm = unsafe { get_window_text(self.ctrl.edit_adv_time) };
        let amode = unsafe { SendMessageW(self.ctrl.combo_adv_amode, CB_GETCURSEL, 0, 0) };
        let keep_idx = unsafe { SendMessageW(self.ctrl.combo_adv_keep, CB_GETCURSEL, 0, 0) };
        let keep_last_n = match keep_idx {
            0 => 0,
            1 => 3,
            2 => 5,
            _ => 10,
        };
        let builtin_ids: Vec<String> = self
            .backup
            .probed
            .iter()
            .enumerate()
            .filter(|(i, _)| self.backup.checked.get(*i).copied().unwrap_or(false))
            .map(|(_, p)| p.item.id.clone())
            .collect();
        let appdata: Vec<SavedAppData> = self
            .backup
            .appdata
            .iter()
            .filter(|a| a.checked)
            .map(|a| SavedAppData {
                scope_roaming: a.scope_roaming,
                folder: a.folder.clone(),
            })
            .collect();
        let custom_paths: Vec<PathBuf> = self
            .backup
            .custom
            .iter()
            .filter(|c| c.checked)
            .map(|c| c.path.clone())
            .collect();

        AutoBackupConfig {
            backup_root,
            incremental: amode == 0,
            keep_last_n,
            frequency,
            time_hhmm,
            builtin_ids,
            appdata,
            custom_paths,
        }
    }

    unsafe fn save_and_enable_schedule(&mut self) {
        let lang = self.lang;
        let mut cfg = self.build_auto_config_from_ui();
        let valid_time = match validate_hhmm_lang(&cfg.time_hhmm, lang) {
            Ok(t) => t,
            Err(e) => {
                show_msg(
                    self.hwnd,
                    tr(lang, K::TitleInvalidTime),
                    &format!("{e}"),
                    MB_ICONWARNING,
                );
                return;
            }
        };
        cfg.time_hhmm = valid_time.clone();
        set_window_text(self.ctrl.edit_adv_time, &valid_time);

        let cfg_path = default_config_path();
        if let Err(e) = save_auto_config(&cfg_path, &cfg) {
            show_msg(
                self.hwnd,
                tr(lang, K::TitleSaveCfgFailed),
                &format!("{:#}", e),
                MB_ICONERROR,
            );
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        match register_scheduled_task_lang(&exe, &cfg_path, cfg.frequency, &valid_time, lang) {
            Ok(msg) => {
                let cfg_str = cfg_path.display().to_string();
                let target_str = cfg.backup_root.display().to_string();
                self.append_log(&fmt_sched_ok_log(lang, &msg, &cfg_str));
                self.refresh_schedule_status();
                show_msg(
                    self.hwnd,
                    tr(lang, K::TitleAutoScheduled),
                    &fmt_auto_scheduled_msg(lang, &msg, &target_str, &cfg_str),
                    MB_ICONINFORMATION,
                );
            }
            Err(e) => show_msg(
                self.hwnd,
                tr(lang, K::TitleSchedError),
                &format!("{:#}", e),
                MB_ICONERROR,
            ),
        }
    }

    unsafe fn run_auto_backup_now(&mut self) {
        let lang = self.lang;
        let mut cfg = self.build_auto_config_from_ui();
        if let Ok(t) = validate_hhmm_lang(&cfg.time_hhmm, lang) {
            cfg.time_hhmm = t;
        }
        let cfg_path = default_config_path();
        let _ = save_auto_config(&cfg_path, &cfg);
        self.begin_worker(1, tr(lang, K::LogAutoStarting));
        let tx = self.tx.clone();
        let hwnd_raw = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = execute_auto_backup_with_config_lang(&cfg, lang);
            match res {
                Ok(summary) => {
                    let _ = tx.send(WorkerEvent::Log(format!("[OK] {summary}")));
                    let _ = tx.send(WorkerEvent::Finished {
                        was_backup: true,
                        title: tr(lang, K::TitleAutoComplete).into(),
                        message: summary,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Log(format!("[ERR] {:#}", e)));
                    let _ = tx.send(WorkerEvent::Finished {
                        was_backup: true,
                        title: tr(lang, K::TitleAutoFailed).into(),
                        message: format!("{:#}", e),
                    });
                }
            }
            PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0);
        });
    }

    unsafe fn disable_schedule(&mut self) {
        let lang = self.lang;
        match unregister_scheduled_task() {
            Ok(()) => {
                self.append_log(tr(lang, K::LogAutoRemoved));
                self.refresh_schedule_status();
            }
            Err(e) => show_msg(
                self.hwnd,
                tr(lang, K::TitleSchedError),
                &format!("{:#}", e),
                MB_ICONERROR,
            ),
        }
    }

    unsafe fn check_for_updates(&mut self) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        self.begin_worker(100, tr(lang, K::LogCheckingUpdate));
        set_window_text(self.ctrl.lbl_status, tr(lang, K::StatusCheckingUpdate));
        SendMessageW(self.ctrl.progress, PBM_SETPOS, 20, 0);
        spawn_check_update_worker(self.hwnd as isize, self.tx.clone());
    }

    unsafe fn handle_update_check_result(&mut self, res: Result<CheckOutcome, String>) {
        let lang = self.lang;
        self.set_busy(false);
        SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
        set_window_text(self.ctrl.lbl_status, tr(lang, K::Ready));

        match res {
            Err(err) => {
                let msg = fmt_update_check_failed(lang, &err);
                self.append_log(&format!("[Update] {err}"));
                show_msg(self.hwnd, tr(lang, K::TitleAppUpdate), &msg, MB_ICONWARNING);
            }
            Ok(CheckOutcome::NoReleasesYet) => {
                let msg = fmt_update_no_releases(lang, CURRENT_VERSION);
                self.append_log(&format!(
                    "[Update] {} (v{CURRENT_VERSION})",
                    tr(lang, K::MsgNoReleasesYet)
                ));
                show_msg(
                    self.hwnd,
                    tr(lang, K::TitleAppUpdate),
                    &msg,
                    MB_ICONINFORMATION,
                );
            }
            Ok(CheckOutcome::Ready(info)) if !info.has_update => {
                let msg = fmt_update_up_to_date(lang, &info.current_version, &info.latest_version);
                self.append_log(&format!(
                    "[OK] Rust Restore v{} is up to date (GitHub: v{}).",
                    info.current_version, info.latest_version
                ));
                show_msg(
                    self.hwnd,
                    tr(lang, K::TitleAppUpdate),
                    &msg,
                    MB_ICONINFORMATION,
                );
            }
            Ok(CheckOutcome::Ready(info)) => {
                let prompt = fmt_update_available_prompt(
                    lang,
                    &info.current_version,
                    &info.latest_version,
                    &info.release_name,
                    &info.published_date,
                    &info.notes_preview,
                );
                if !ask_yes_no(self.hwnd, tr(lang, K::TitleAppUpdate), &prompt) {
                    self.append_log(tr(lang, K::MsgUpdateCanceled));
                    return;
                }
                if let Ok(exe) = std::env::current_exe() {
                    if let Some(dir) = exe.parent() {
                        if let Err(err) = verify_dir_writable(dir) {
                            let err_str = format!("{err:#}");
                            let msg = fmt_update_failed_msg(lang, &err_str);
                            self.append_log(&format!("[Update] {err_str}"));
                            show_msg(self.hwnd, tr(lang, K::TitleAppUpdate), &msg, MB_ICONERROR);
                            return;
                        }
                    }
                }
                let start_log = format!(
                    "[Update] v{} -> v{}",
                    info.current_version, info.latest_version
                );
                self.begin_worker(100, &start_log);
                set_window_text(self.ctrl.lbl_status, tr(lang, K::StatusDownloadingUpdate));
                spawn_apply_update_worker(self.hwnd as isize, self.tx.clone(), info.release, lang);
            }
        }
    }

    unsafe fn drain_worker_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::Log(line) => self.append_log(&line),
                WorkerEvent::Progress(step, total, status) => {
                    SendMessageW(
                        self.ctrl.progress,
                        PBM_SETRANGE32,
                        0,
                        total.max(1) as LPARAM,
                    );
                    SendMessageW(self.ctrl.progress, PBM_SETPOS, step as WPARAM, 0);
                    set_window_text(self.ctrl.lbl_status, &status);
                }
                WorkerEvent::Finished {
                    was_backup,
                    title,
                    message,
                } => {
                    self.set_busy(false);
                    set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                    self.refresh_snapshots();
                    if was_backup {
                        self.populate_backup_scan();
                    }
                    show_msg(self.hwnd, &title, &message, MB_ICONINFORMATION);
                }
                WorkerEvent::UpdateCheckFinished(res) => {
                    self.handle_update_check_result(res);
                }
                WorkerEvent::UpdateReadyToRestart { version } => {
                    self.append_log(&fmt_update_restarting_log(self.lang, &version));
                    self.set_busy(false);
                    DestroyWindow(self.hwnd);
                }
                WorkerEvent::UpdateFailed(err) => {
                    self.set_busy(false);
                    SendMessageW(self.ctrl.progress, PBM_SETPOS, 0, 0);
                    set_window_text(self.ctrl.lbl_status, tr(self.lang, K::Ready));
                    self.append_log(&format!("[Update] {err}"));
                    let msg = fmt_update_failed_msg(self.lang, &err);
                    show_msg(
                        self.hwnd,
                        tr(self.lang, K::TitleAppUpdate),
                        &msg,
                        MB_ICONERROR,
                    );
                }
            }
        }
    }
}

unsafe fn parse_lv_check_toggle(code: u32, lparam: LPARAM) -> Option<(usize, bool)> {
    if code == LVN_ITEMCHANGED {
        let nmlv = &*(lparam as *const NMLISTVIEW);
        if (nmlv.uChanged & LVIF_STATE) != 0
            && ((nmlv.uNewState ^ nmlv.uOldState) & LVIS_STATEIMAGEMASK) != 0
            && nmlv.iItem >= 0
        {
            return Some((nmlv.iItem as usize, ((nmlv.uNewState >> 12) & 0xF) == 2));
        }
    }
    None
}

unsafe extern "system" fn lv_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if !ptr.is_null() {
        let state = &*ptr;
        if msg == WM_NOTIFY {
            let nm = &*(lparam as *const NMHDR);
            if nm.code == NM_CUSTOMDRAW {
                let lv_hdr = SendMessageW(hwnd, LVM_GETHEADER, 0, 0) as HWND;
                if !lv_hdr.is_null() && nm.hwndFrom == lv_hdr {
                    if let Some(res) = handle_header_customdraw(
                        lv_hdr,
                        lparam,
                        &state.theme,
                        state.font_ui,
                        state.dpi,
                    ) {
                        return res;
                    }
                }
            }
        }
        let orig = if hwnd == state.ctrl.lv_backup {
            state.orig_lv_procs[0]
        } else {
            state.orig_lv_procs[1]
        };
        if orig.is_some() {
            return CallWindowProcW(orig, hwnd, msg, wparam, lparam);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn tab_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if !ptr.is_null() {
        let state = &*ptr;
        if msg == WM_ERASEBKGND {
            return 1;
        }
        if msg == WM_PAINT {
            paint_tab_control(hwnd, &state.theme, state.font_ui, state.dpi);
            return 0;
        }
        if state.orig_tab_proc.is_some() {
            return CallWindowProcW(state.orig_tab_proc, hwnd, msg, wparam, lparam);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn tab_page_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &*ptr;

    match msg {
        WM_ERASEBKGND => {
            if hwnd != state.ctrl.page_adv {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, state.theme.br_surface);
            }
            1
        }
        WM_PAINT if hwnd == state.ctrl.page_adv => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            FillRect(hdc, &ps.rcPaint, state.theme.br_main);
            let border_br = CreateSolidBrush(state.theme.border);
            for card in &state.adv_cards {
                if card.right > card.left && card.bottom > card.top {
                    FillRect(hdc, card, state.theme.br_surface);
                    FrameRect(hdc, card, border_br);
                }
            }
            DeleteObject(border_br);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLORSTATIC => {
            let ctl = lparam as HWND;
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            let col = if ctl == state.ctrl.lbl_adv_hdr_sec
                || ctl == state.ctrl.lbl_adv_hdr_sched
                || ctl == state.ctrl.lbl_adv_hdr_tools
                || ctl == state.ctrl.lbl_adv_sched_stat
            {
                state.theme.fg_accent
            } else if ctl == state.ctrl.lbl_adv_pw_stat {
                if state.adv.encrypt_enabled && state.adv.password.is_some() {
                    state.theme.fg_green
                } else if state.adv.encrypt_enabled {
                    state.theme.fg_amber
                } else {
                    state.theme.fg_muted
                }
            } else {
                state.theme.fg_text
            };
            SetTextColor(hdc, col);
            state.theme.br_surface as LRESULT
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = wparam as HDC;
            SetBkColor(hdc, state.theme.bg_input);
            SetTextColor(hdc, state.theme.fg_text);
            state.theme.br_input as LRESULT
        }
        WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetBkColor(hdc, state.theme.bg_surface);
            SetTextColor(hdc, state.theme.fg_text);
            state.theme.br_surface as LRESULT
        }
        WM_COMMAND | WM_NOTIFY | WM_DRAWITEM => SendMessageW(GetParent(hwnd), msg, wparam, lparam),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        let state = &mut *(cs.lpCreateParams as *mut AppState);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as *mut AppState as isize);
        state.create_controls(hwnd);
        return 0;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT {
                x: sc(960, state.dpi),
                y: sc(680, state.dpi),
            };
            0
        }
        WM_SIZE => {
            state.layout();
            0
        }
        WM_ERASEBKGND => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(wparam as HDC, &rc, state.theme.br_main);
            1
        }
        WM_CTLCOLORSTATIC => {
            let ctl = lparam as HWND;
            let hdc = wparam as HDC;
            if ctl == state.ctrl.edit_log {
                SetBkColor(hdc, state.theme.bg_input);
                SetTextColor(hdc, state.theme.fg_text);
                return state.theme.br_input as LRESULT;
            }
            SetBkMode(hdc, TRANSPARENT as i32);
            let col = if ctl == state.ctrl.lbl_status {
                state.theme.fg_green
            } else if ctl == state.ctrl.lbl_priv {
                if state.is_admin {
                    state.theme.fg_green
                } else {
                    state.theme.fg_amber
                }
            } else {
                state.theme.fg_text
            };
            SetTextColor(hdc, col);
            state.theme.br_main as LRESULT
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = wparam as HDC;
            SetBkColor(hdc, state.theme.bg_input);
            SetTextColor(hdc, state.theme.fg_text);
            state.theme.br_input as LRESULT
        }
        WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetBkColor(hdc, state.theme.bg_main);
            SetTextColor(hdc, state.theme.fg_text);
            state.theme.br_main as LRESULT
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            let id = dis.CtlID as i32;
            if id == ID_ADV_ENC_CHK {
                draw_owner_checkbox(dis, state.adv.encrypt_enabled, &state.theme, state.dpi);
            } else {
                let is_primary = id == ID_BK_RUN || id == ID_RS_RUN || id == ID_ADV_SCHED_SAVE;
                let outer_bg = if id == ID_ROOT_BROWSE
                    || id == ID_ROOT_OPEN
                    || id == ID_UPDATE_CHECK
                    || id == ID_THEME_TOGGLE
                {
                    state.theme.bg_main
                } else {
                    state.theme.bg_surface
                };
                draw_owner_button_with_bg(dis, &state.theme, is_primary, outer_bg, state.dpi);
            }
            1
        }
        WM_APP_WORKER => {
            state.drain_worker_events();
            0
        }
        WM_COMMAND => {
            let (id, code) = ((wparam & 0xFFFF) as i32, ((wparam >> 16) & 0xFFFF) as u32);
            match id {
                ID_UPDATE_CHECK => state.check_for_updates(),
                ID_THEME_TOGGLE => {
                    state.theme = Theme::new(!state.theme.dark);
                    state.apply_theme();
                }
                ID_LANG_COMBO if code == CBN_SELCHANGE => {
                    let idx = SendMessageW(state.ctrl.combo_lang, CB_GETCURSEL, 0, 0);
                    if idx >= 0 {
                        let new_lang = Lang::from_index(idx as usize);
                        if new_lang != state.lang {
                            state.switch_language(new_lang);
                        }
                    }
                }
                ID_ROOT_EDIT if code == EN_KILLFOCUS => {
                    if !state.busy && state.active_tab >= 1 {
                        let current = clean_root_input(&get_window_text(state.ctrl.edit_root));
                        if current.to_string_lossy() != state.restore.last_root {
                            state.refresh_snapshots();
                        }
                    }
                }
                ID_ROOT_BROWSE => {
                    if let Some(dir) =
                        browse_folder(hwnd as isize, tr(state.lang, K::SelectBackupRootTitle))
                    {
                        set_window_text(state.ctrl.edit_root, &dir.to_string_lossy());
                        state.refresh_snapshots();
                    }
                }
                ID_ROOT_OPEN => {
                    let root = clean_root_input(&get_window_text(state.ctrl.edit_root));
                    if !root.as_os_str().is_empty() {
                        if !root.exists() {
                            let _ = fs::create_dir_all(&root);
                        }
                        open_in_explorer(&root);
                    }
                }
                ID_BK_REC => state.set_all_backup_checks(2),
                ID_BK_ALL => state.set_all_backup_checks(1),
                ID_BK_NONE => state.set_all_backup_checks(0),
                ID_BK_RESCAN => state.populate_backup_scan(),
                ID_BK_EXPAND => state.toggle_all_backup_expand(),
                ID_BK_APPDATA => state.open_appdata_picker(),
                ID_BK_CUSTOM => state.open_custom_paths_picker(),
                ID_BK_RUN => state.start_backup(None),
                ID_RS_COMBO if code == CBN_SELCHANGE => {
                    let idx = SendMessageW(state.ctrl.combo_rs_snap, CB_GETCURSEL, 0, 0);
                    if idx >= 0 {
                        state.restore.active = idx as usize;
                        state.load_active_snapshot_rows();
                    }
                }
                ID_RS_REFRESH => state.refresh_snapshots(),
                ID_RS_RESTORABLE => state.set_all_restore_checks(2),
                ID_RS_ALL => state.set_all_restore_checks(1),
                ID_RS_NONE => state.set_all_restore_checks(0),
                ID_RS_EXPAND => state.toggle_all_restore_expand(),
                ID_RS_WINGET => state.open_packages_picker(),
                ID_RS_RUN => state.start_restore(None),
                ID_ADV_MODE if code == CBN_SELCHANGE => {
                    let idx = SendMessageW(state.ctrl.combo_adv_mode, CB_GETCURSEL, 0, 0);
                    state.adv.incremental = idx == 1;
                    state.update_backup_summary();
                }
                ID_ADV_ENC_CHK => {
                    let chk = !state.adv.encrypt_enabled;
                    state.adv.encrypt_enabled = chk;
                    if !chk {
                        state.adv.password = None;
                    }
                    InvalidateRect(state.ctrl.chk_adv_enc, std::ptr::null(), 1);
                    state.update_advanced_buttons();
                    state.update_backup_summary();
                }
                ID_ADV_SET_PW => {
                    let lang = state.lang;
                    if let Some(pw) = prompt_password_dialog(
                        hwnd,
                        state.hinst,
                        state.icon_big,
                        state.icon_small,
                        state.dpi,
                        tr(lang, K::TitleSetPw),
                        tr(lang, K::PromptSetPw),
                        true,
                        state.theme.dark,
                        lang,
                    ) {
                        state.adv.password = Some(pw);
                        state.update_advanced_buttons();
                    }
                }
                ID_ADV_ENC_SNAP => state.encrypt_or_unlock_selected_snapshot(true),
                ID_ADV_DEC_SNAP => state.encrypt_or_unlock_selected_snapshot(false),
                ID_ADV_DEL_SNAP => state.delete_selected_snapshot(),
                ID_ADV_SCHED_SAVE => state.save_and_enable_schedule(),
                ID_ADV_SCHED_RUN => state.run_auto_backup_now(),
                ID_ADV_SCHED_DEL => state.disable_schedule(),
                ID_ADV_TOOLS_REF => state.refresh_tools_status(),
                ID_ADV_OPEN_LOG => {
                    let raw = clean_root_input(&get_window_text(state.ctrl.edit_root));
                    let root = normalize_backup_target_root(raw);
                    let log_p = root.join(AUTO_LOG_FILENAME);
                    if log_p.exists() {
                        open_in_explorer(&log_p);
                    } else if root.exists() {
                        open_in_explorer(&root);
                    } else {
                        show_msg(
                            hwnd,
                            tr(state.lang, K::TitleAutoLog),
                            tr(state.lang, K::MsgAutoLogMissing),
                            MB_ICONINFORMATION,
                        );
                    }
                }
                _ => {}
            }
            0
        }
        WM_NOTIFY => {
            let hdr = &*(lparam as *const NMHDR);
            if hdr.idFrom == ID_BK_LIST as usize && hdr.code == NM_CUSTOMDRAW {
                return handle_listview_customdraw(
                    state.ctrl.lv_backup,
                    lparam,
                    &state.theme,
                    |r| {
                        state
                            .backup
                            .rows
                            .get(r)
                            .map_or((CellTone::Text, CellTone::Muted), |row| {
                                (row.col2_tone, row.col3_tone)
                            })
                    },
                );
            }
            if hdr.idFrom == ID_RS_LIST as usize && hdr.code == NM_CUSTOMDRAW {
                return handle_listview_customdraw(
                    state.ctrl.lv_restore,
                    lparam,
                    &state.theme,
                    |r| {
                        state
                            .restore
                            .rows
                            .get(r)
                            .map_or((CellTone::Text, CellTone::Muted), |row| {
                                (row.col2_tone, row.col3_tone)
                            })
                    },
                );
            }
            if hdr.idFrom == ID_TAB_MODE as usize && hdr.code == TCN_SELCHANGE {
                state.active_tab = SendMessageW(state.ctrl.tab, TCM_GETCURSEL, 0, 0) as i32;
                state.update_tab_visibility();
                if state.active_tab == 1 {
                    state.refresh_snapshots();
                } else if state.active_tab == 2 {
                    state.refresh_schedule_status();
                    if !state.adv.tools_checked {
                        state.refresh_tools_status();
                    }
                    state.update_advanced_buttons();
                }
            } else if hdr.idFrom == ID_BK_LIST as usize && !state.suppress_lv_events {
                if hdr.code == NM_CLICK {
                    let nmia = &*(lparam as *const NMITEMACTIVATE);
                    if is_chevron_click(
                        state.ctrl.lv_backup,
                        nmia.iItem,
                        nmia.iSubItem,
                        nmia.ptAction,
                        state.dpi,
                    ) {
                        state.toggle_backup_expand(nmia.iItem as usize);
                    }
                } else if hdr.code == NM_DBLCLK {
                    let nmlv = &*(lparam as *const NMLISTVIEW);
                    if nmlv.iItem >= 0 {
                        let lv_row = nmlv.iItem as usize;
                        if !state.toggle_backup_expand(lv_row) {
                            let next = !lv_is_checked(state.ctrl.lv_backup, lv_row);
                            lv_set_checked(state.ctrl.lv_backup, lv_row, next);
                            state.on_backup_row_checked(lv_row, next);
                        }
                    }
                } else if hdr.code == LVN_KEYDOWN {
                    let kd = &*(lparam as *const NMLVKEYDOWN);
                    if let Some(lv_row) = lv_selected_row(state.ctrl.lv_backup) {
                        if let Some(row) = state.backup.rows.get(lv_row).cloned() {
                            let id = state.backup.probed[row.root_idx].item.id.clone();
                            let is_exp = if row.path.is_empty() {
                                state.backup.expanded.contains(&id)
                            } else {
                                state
                                    .backup
                                    .tree
                                    .get(&id)
                                    .and_then(|r| node_at(r, &row.path))
                                    .is_some_and(|n| n.expanded)
                            };
                            if kd.wVKey == VK_RIGHT {
                                if !is_exp {
                                    state.toggle_backup_expand(lv_row);
                                } else if state.backup.rows.get(lv_row + 1).is_some_and(|n| {
                                    n.root_idx == row.root_idx && n.path.len() > row.path.len()
                                }) {
                                    lv_select_row(state.ctrl.lv_backup, lv_row + 1);
                                }
                            } else if kd.wVKey == VK_LEFT {
                                if is_exp {
                                    state.toggle_backup_expand(lv_row);
                                } else if !row.path.is_empty() {
                                    if let Some(pr) = find_row_pos(
                                        &state.backup.rows,
                                        row.root_idx,
                                        &row.path[..row.path.len() - 1],
                                    ) {
                                        lv_select_row(state.ctrl.lv_backup, pr);
                                    }
                                }
                            }
                        }
                    }
                } else if hdr.code == NM_RCLICK {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    if let Some(lv_row) = lv_hit_row(state.ctrl.lv_backup, pt) {
                        state.show_backup_context_menu(lv_row, pt);
                    }
                } else if let Some((lv_row, chk)) = parse_lv_check_toggle(hdr.code, lparam) {
                    state.on_backup_row_checked(lv_row, chk);
                }
            } else if hdr.idFrom == ID_RS_LIST as usize && !state.suppress_lv_events {
                if hdr.code == NM_CLICK {
                    let nmia = &*(lparam as *const NMITEMACTIVATE);
                    if is_chevron_click(
                        state.ctrl.lv_restore,
                        nmia.iItem,
                        nmia.iSubItem,
                        nmia.ptAction,
                        state.dpi,
                    ) {
                        state.toggle_restore_expand(nmia.iItem as usize);
                    }
                } else if hdr.code == NM_DBLCLK {
                    let nmlv = &*(lparam as *const NMLISTVIEW);
                    if nmlv.iItem >= 0 {
                        let lv_row = nmlv.iItem as usize;
                        if !state.toggle_restore_expand(lv_row) {
                            let next = !lv_is_checked(state.ctrl.lv_restore, lv_row);
                            lv_set_checked(state.ctrl.lv_restore, lv_row, next);
                            state.on_restore_row_checked(lv_row, next);
                        }
                    }
                } else if hdr.code == LVN_KEYDOWN {
                    let kd = &*(lparam as *const NMLVKEYDOWN);
                    if let Some(lv_row) = lv_selected_row(state.ctrl.lv_restore) {
                        if let Some(row) = state.restore.rows.get(lv_row).cloned() {
                            let id = state
                                .restore
                                .snapshots
                                .get(state.restore.active)
                                .and_then(|s| s.manifest.items.get(row.root_idx))
                                .map(|e| e.id.clone());
                            if let Some(id) = id {
                                let is_exp = if row.path.is_empty() {
                                    state.restore.expanded.contains(&id)
                                } else {
                                    state
                                        .restore
                                        .tree
                                        .get(&id)
                                        .and_then(|r| node_at(r, &row.path))
                                        .is_some_and(|n| n.expanded)
                                };
                                if kd.wVKey == VK_RIGHT {
                                    if !is_exp {
                                        state.toggle_restore_expand(lv_row);
                                    } else if state.restore.rows.get(lv_row + 1).is_some_and(|n| {
                                        n.root_idx == row.root_idx && n.path.len() > row.path.len()
                                    }) {
                                        lv_select_row(state.ctrl.lv_restore, lv_row + 1);
                                    }
                                } else if kd.wVKey == VK_LEFT {
                                    if is_exp {
                                        state.toggle_restore_expand(lv_row);
                                    } else if !row.path.is_empty() {
                                        if let Some(pr) = find_row_pos(
                                            &state.restore.rows,
                                            row.root_idx,
                                            &row.path[..row.path.len() - 1],
                                        ) {
                                            lv_select_row(state.ctrl.lv_restore, pr);
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if hdr.code == NM_RCLICK {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    if let Some(lv_row) = lv_hit_row(state.ctrl.lv_restore, pt) {
                        state.show_restore_context_menu(lv_row, pt);
                    }
                } else if let Some((lv_row, chk)) = parse_lv_check_toggle(hdr.code, lparam) {
                    state.on_restore_row_checked(lv_row, chk);
                }
            }
            0
        }
        WM_CLOSE => {
            if state.busy {
                show_msg(
                    hwnd,
                    tr(state.lang, K::MainWindowTitle),
                    tr(state.lang, K::OpRunningMsg),
                    MB_ICONWARNING,
                );
                return 0;
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chevron_hit_test_tracks_indent_across_tree_depths() {
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES,
            };
            InitCommonControlsEx(&icc);
            let hinst = GetModuleHandleW(std::ptr::null());
            let cls = to_wide("SysListView32");
            let lv = CreateWindowExW(
                0,
                cls.as_ptr(),
                std::ptr::null(),
                WS_POPUP | LVS_REPORT,
                0,
                0,
                640,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!lv.is_null());
            SendMessageW(
                lv,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as WPARAM,
                (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as LPARAM,
            );
            let font = make_font("Segoe UI", 9, FW_NORMAL, 96);
            SendMessageW(lv, WM_SETFONT, font as WPARAM, 1);
            init_listview_columns(lv, &[("Item", 380)], 96);

            let labels = [
                "▸  Desktop",
                "    ├─ ▸ L1",
                "       ├─ ▸ L2",
                "          ├─ ▸ L3",
                "             └─ L4",
            ];
            for (i, lbl) in labels.iter().enumerate() {
                lv_add_row(lv, i, &[lbl], true);
            }

            for (row_idx, lbl) in labels.iter().enumerate() {
                let mut rc: RECT = std::mem::zeroed();
                rc.left = LVIR_LABEL as i32;
                SendMessageW(
                    lv,
                    LVM_GETITEMRECT,
                    row_idx as WPARAM,
                    &mut rc as *mut _ as LPARAM,
                );
                let mid_y = (rc.top + rc.bottom) / 2;

                // Clicking checkbox column to left of rc.left must NEVER trigger chevron click
                assert!(
                    !is_chevron_click(
                        lv,
                        row_idx as i32,
                        0,
                        POINT {
                            x: rc.left - 10,
                            y: mid_y
                        },
                        96
                    ),
                    "row {row_idx} checkbox should not match chevron"
                );

                if let Some(pos) = lbl.find('▸') {
                    let prefix_w = if pos == 0 {
                        0
                    } else {
                        let pw = to_wide(&lbl[..pos]);
                        SendMessageW(lv, LVM_GETSTRINGWIDTHW, 0, pw.as_ptr() as LPARAM) as i32
                    };
                    let chev_pt = POINT {
                        x: rc.left + prefix_w + 4,
                        y: mid_y,
                    };
                    assert!(
                        is_chevron_click(lv, row_idx as i32, 0, chev_pt, 96),
                        "row {row_idx} ('{lbl}') missed chevron at x={}",
                        chev_pt.x
                    );
                } else {
                    assert!(
                        !is_chevron_click(
                            lv,
                            row_idx as i32,
                            0,
                            POINT {
                                x: rc.left + 8,
                                y: mid_y
                            },
                            96
                        ),
                        "leaf row {row_idx} without chevron matched"
                    );
                }
            }

            DestroyWindow(lv);
            DeleteObject(font);
        }
    }

    #[test]
    fn expand_all_helpers_detect_collapsed_collapse_recursively_and_restore_selection() {
        let ids = ["apps", "desktop", "licenses"];
        let expandable = [true, true, false];
        let mut expanded = HashSet::new();
        assert!(has_collapsed_expandable(
            &expandable,
            ids.iter().copied(),
            &expanded
        ));
        expanded.insert("apps".to_string());
        assert!(has_collapsed_expandable(
            &expandable,
            ids.iter().copied(),
            &expanded
        ));
        expanded.insert("desktop".to_string());
        assert!(!has_collapsed_expandable(
            &expandable,
            ids.iter().copied(),
            &expanded
        ));

        let mut child = TreeNode::leaf("sub", "Sub", "1 file", 2);
        child.expanded = true;
        let mut root = TreeNode::leaf("root", "Root", "1 dir", 1);
        root.expanded = true;
        root.children.push(child);
        let mut nodes = vec![root];
        collapse_tree_nodes(&mut nodes);
        assert!(!nodes[0].expanded);
        assert!(!nodes[0].children[0].expanded);

        let rows = vec![
            VisibleRow {
                root_idx: 0,
                path: vec![],
                col2_tone: CellTone::Text,
                col3_tone: CellTone::Muted,
            },
            VisibleRow {
                root_idx: 1,
                path: vec![],
                col2_tone: CellTone::Text,
                col3_tone: CellTone::Muted,
            },
        ];
        let child_sel = VisibleRow {
            root_idx: 1,
            path: vec![0, 2],
            col2_tone: CellTone::Text,
            col3_tone: CellTone::Muted,
        };
        assert_eq!(pick_row_after_rebuild(&rows, Some(&child_sel)), Some(1));
        assert_eq!(pick_row_after_rebuild(&rows, None), None);
    }
}
