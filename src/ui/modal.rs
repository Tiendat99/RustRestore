//! Native Win32 modal dialogs: resizable searchable checklist, password/text prompt, and text report viewer.

use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, DeleteObject, EndPaint, FillRect, InvalidateRect, SetBkColor, SetBkMode,
    SetTextColor, FW_NORMAL, HDC, HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    ImageList_Destroy, DRAWITEMSTRUCT, HIMAGELIST, LVIF_STATE, LVIS_STATEIMAGEMASK,
    LVM_DELETEALLITEMS, LVM_GETHEADER, LVM_GETNEXTITEM, LVM_SETCOLUMNWIDTH, LVNI_SELECTED,
    LVN_ITEMCHANGED, LVN_KEYDOWN, LVS_REPORT, LVS_SHAREIMAGELISTS, LVS_SHOWSELALWAYS, NMHDR,
    NMLISTVIEW, NMLVKEYDOWN, NM_CUSTOMDRAW, NM_DBLCLK,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
    GetWindowLongPtrW, GetWindowRect, LoadCursorW, MoveWindow, RegisterClassExW, SendMessageW,
    SetWindowLongPtrW, SetWindowPos, BS_OWNERDRAW, CREATESTRUCTW, EN_CHANGE, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_PASSWORD, ES_READONLY, GWLP_USERDATA, GWLP_WNDPROC,
    HICON, HWND_TOP, ICON_BIG, ICON_SMALL, IDCANCEL, IDC_ARROW, IDOK, MB_ICONWARNING, MINMAXINFO,
    SWP_NOACTIVATE, SWP_NOZORDER, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_NOTIFY, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSEXW, WNDPROC, WS_CAPTION,
    WS_CLIPCHILDREN, WS_MAXIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE, WS_VSCROLL,
};

use crate::cng::zeroize_string;
use crate::fs_ops::probe_path;
use crate::i18n::{fmt_modal_summary, tr, Lang, K};
use crate::theme::{
    apply_listview_theme, apply_window_dark_mode, draw_fluent_button, draw_owner_button_with_bg,
    draw_owner_checkbox_with_bg, draw_rounded_frame, handle_header_customdraw,
    handle_listview_customdraw, ButtonStyle, CellTone, Theme,
};
use crate::win::{browse_file_with_filter, browse_folder, to_wide};

use super::controls::{
    attach_fluent_edit, paint_input_frames, preferred_ui_font_name, search_clear_rect, InputFrame,
};
use super::win32::{
    attach_hover_button, clamp_rect_to_work_area, copy_text_to_clipboard, create_ctrl,
    get_window_text, init_listview_columns, is_hwnd_hovered, lv_add_row, lv_hittest_client_row,
    lv_is_checked, lv_set_checked, make_font, make_font_named, measure_text_width,
    monitor_work_area, pt_in_rect, run_modal_message_loop, sc, set_cue_banner, set_edit_margins,
    set_enabled, set_window_text, show_msg, track_mouse_leave, DC_HASDEFID, DM_GETDEFID,
    EM_SETLIMITTEXT, EM_SETPASSWORDCHAR, WM_DPICHANGED_MSG,
};

const ID_DLG_LIST: i32 = 501;
const ID_DLG_ALL: i32 = 502;
const ID_DLG_NONE: i32 = 503;
const ID_DLG_ADD_DIR: i32 = 504;
const ID_DLG_ADD_FILE: i32 = 505;
const ID_DLG_OK: i32 = 506;
const ID_DLG_CANCEL: i32 = 507;
const ID_DLG_SEARCH: i32 = 508;
const ID_DLG_REMOVE: i32 = 509;
const ID_DLG_SRC_ALL: i32 = 510;
const ID_DLG_SRC_WINGET: i32 = 511;
const ID_DLG_SRC_SCOOP: i32 = 512;
const ID_DLG_SRC_CHOCO: i32 = 513;
const LVM_GETSELECTEDCOUNT_MSG: u32 = 0x1032;
const LVM_REDRAWITEMS_MSG: u32 = 0x1015;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ModalSourceFilter {
    #[default]
    All,
    Winget,
    Scoop,
    Choco,
}

#[derive(Clone, Copy)]
pub struct DialogChrome {
    pub parent: HWND,
    pub hinst: HINSTANCE,
    pub icon_big: HICON,
    pub icon_small: HICON,
    pub dpi: u32,
    pub dark: bool,
    pub lang: Lang,
}

#[derive(Clone)]
pub struct ChecklistRow {
    pub col1: String,
    pub col2: String,
    pub checked: bool,
    pub bytes: u64,
}

impl ChecklistRow {
    pub fn new(col1: impl Into<String>, col2: impl Into<String>, checked: bool) -> Self {
        Self {
            col1: col1.into(),
            col2: col2.into(),
            checked,
            bytes: 0,
        }
    }

    pub fn with_bytes(
        col1: impl Into<String>,
        col2: impl Into<String>,
        checked: bool,
        bytes: u64,
    ) -> Self {
        Self {
            col1: col1.into(),
            col2: col2.into(),
            checked,
            bytes,
        }
    }
}

pub struct ChecklistDialogOpts<'a> {
    pub chrome: DialogChrome,
    pub title: &'a str,
    pub cols: (&'a str, &'a str),
    pub rows: Vec<ChecklistRow>,
    pub allow_add_paths: bool,
    pub enable_source_filters: bool,
}

pub struct PromptDialogOpts<'a> {
    pub chrome: DialogChrome,
    pub title: &'a str,
    pub message: &'a str,
    pub initial: &'a str,
    pub password_mode: bool,
    pub confirm_mode: bool,
    pub browse_folder: bool,
}

struct ModalState {
    hwnd: HWND,
    lv: HWND,
    edit_search: HWND,
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    chk_iml: HIMAGELIST,
    row_iml: HIMAGELIST,
    hover_row: Option<i32>,
    orig_lv_proc: WNDPROC,
    dpi: u32,
    rows: Vec<ChecklistRow>,
    visible_indices: Vec<usize>,
    accepted: bool,
    done: bool,
    suppress_lv: bool,
    allow_add_paths: bool,
    enable_source_filters: bool,
    source_filter: ModalSourceFilter,
    btn_all: HWND,
    btn_none: HWND,
    btn_add_dir: HWND,
    btn_add_file: HWND,
    btn_remove: HWND,
    btn_src_all: HWND,
    btn_src_winget: HWND,
    btn_src_scoop: HWND,
    btn_src_choco: HWND,
    lbl_summary: HWND,
    btn_ok: HWND,
    btn_cancel: HWND,
    search_frame: RECT,
}

/// Evaluate password strength level: 0 = weak, 1 = fair, 2 = good, 3 = strong.
pub fn password_strength_level(pw: &str) -> u8 {
    let chars = pw.chars().count();
    if chars < 8 {
        return 0;
    }
    let has_lower = pw.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = pw.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = pw.chars().any(|c| c.is_ascii_digit());
    let has_sym = pw
        .chars()
        .any(|c| !c.is_ascii_alphanumeric() || !c.is_ascii());
    let classes = [has_lower, has_upper, has_digit, has_sym]
        .into_iter()
        .filter(|&x| x)
        .count();
    if chars >= 14 && classes >= 3 {
        3
    } else if chars >= 10 && classes >= 3 {
        2
    } else if classes >= 2 {
        1
    } else {
        0
    }
}

pub unsafe fn register_modal_class(hinst: HINSTANCE, icon_big: HICON, icon_small: HICON) {
    let cls = to_wide("RustRestoreModalClass");
    let pcls = to_wide("RustRestorePromptClass");
    let vcls = to_wide("RustRestoreViewerClass");
    // SAFETY: Registers process-wide modal window classes with valid `hinst` and icons.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(modal_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon_big,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: icon_small,
        };
        RegisterClassExW(&wc);

        let pwc = WNDCLASSEXW {
            lpfnWndProc: Some(prompt_wnd_proc),
            lpszClassName: pcls.as_ptr(),
            ..wc
        };
        RegisterClassExW(&pwc);

        let vwc = WNDCLASSEXW {
            lpfnWndProc: Some(viewer_wnd_proc),
            lpszClassName: vcls.as_ptr(),
            ..wc
        };
        RegisterClassExW(&vwc);
    }
}

pub unsafe fn show_checklist_dialog(opts: ChecklistDialogOpts<'_>) -> Option<Vec<ChecklistRow>> {
    let chrome = opts.chrome;
    let cls = to_wide("RustRestoreModalClass");
    let title_w = to_wide(opts.title);

    // SAFETY: Allocates modal state for the duration of the modal message loop on the GUI thread.
    unsafe {
        let font_ui = make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, chrome.dpi);
        let visible_indices: Vec<usize> = (0..opts.rows.len()).collect();
        let mut mstate = Box::new(ModalState {
            hwnd: std::ptr::null_mut(),
            lv: std::ptr::null_mut(),
            edit_search: std::ptr::null_mut(),
            font_ui,
            theme: Theme::new(chrome.dark),
            lang: chrome.lang,
            chk_iml: 0,
            row_iml: 0,
            hover_row: None,
            orig_lv_proc: None,
            dpi: chrome.dpi,
            rows: opts.rows,
            visible_indices,
            accepted: false,
            done: false,
            suppress_lv: false,
            allow_add_paths: opts.allow_add_paths,
            enable_source_filters: opts.enable_source_filters,
            source_filter: ModalSourceFilter::All,
            btn_all: std::ptr::null_mut(),
            btn_none: std::ptr::null_mut(),
            btn_add_dir: std::ptr::null_mut(),
            btn_add_file: std::ptr::null_mut(),
            btn_remove: std::ptr::null_mut(),
            btn_src_all: std::ptr::null_mut(),
            btn_src_winget: std::ptr::null_mut(),
            btn_src_scoop: std::ptr::null_mut(),
            btn_src_choco: std::ptr::null_mut(),
            lbl_summary: std::ptr::null_mut(),
            btn_ok: std::ptr::null_mut(),
            btn_cancel: std::ptr::null_mut(),
            search_frame: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        });

        let work = monitor_work_area(chrome.parent);
        let (w, h) = clamp_rect_to_work_area(sc(760, chrome.dpi), sc(540, chrome.dpi), work);
        let mut prc: RECT = std::mem::zeroed();
        GetWindowRect(chrome.parent, &mut prc);
        let x = (prc.left + ((prc.right - prc.left - w) / 2))
            .clamp(work.left + 8, (work.right - w - 8).max(work.left + 8));
        let y = (prc.top + ((prc.bottom - prc.top - h) / 2))
            .clamp(work.top + 8, (work.bottom - h - 8).max(work.top + 8));

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_VISIBLE | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            chrome.parent,
            std::ptr::null_mut(),
            chrome.hinst,
            (&mut *mstate as *mut ModalState) as *const _,
        );
        if hwnd.is_null() {
            DeleteObject(font_ui);
            return None;
        }

        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_BIG as WPARAM,
            chrome.icon_big as LPARAM,
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as WPARAM,
            chrome.icon_small as LPARAM,
        );
        apply_window_dark_mode(hwnd, &mstate.theme);
        let mptr = (&mut *mstate as *mut ModalState) as isize;
        SetWindowLongPtrW(mstate.lv, GWLP_USERDATA, mptr);
        let orig = SetWindowLongPtrW(
            mstate.lv,
            GWLP_WNDPROC,
            modal_lv_subclass_proc as *const () as usize as isize,
        );
        mstate.orig_lv_proc = std::mem::transmute::<isize, WNDPROC>(orig);
        init_listview_columns(
            mstate.lv,
            &[(opts.cols.0, 490), (opts.cols.1, 195)],
            chrome.dpi,
        );
        {
            let mut ciml = mstate.chk_iml;
            let mut riml = mstate.row_iml;
            apply_listview_theme(mstate.lv, &mstate.theme, chrome.dpi, &mut ciml, &mut riml);
            mstate.chk_iml = ciml;
            mstate.row_iml = riml;
        }
        mstate.populate_rows();
        mstate.layout();

        run_modal_message_loop(chrome.parent, hwnd, || !mstate.done);
        if mstate.chk_iml != 0 {
            ImageList_Destroy(mstate.chk_iml);
        }
        if mstate.row_iml != 0 {
            ImageList_Destroy(mstate.row_iml);
        }
        DeleteObject(mstate.font_ui);

        if mstate.accepted {
            Some(mstate.rows.clone())
        } else {
            None
        }
    }
}

impl ModalState {
    unsafe fn update_summary(&self) {
        let total = self.rows.len();
        let selected = self.rows.iter().filter(|r| r.checked).count();
        let bytes: u64 = self
            .rows
            .iter()
            .filter_map(|r| r.checked.then_some(r.bytes))
            .sum();
        let sum = fmt_modal_summary(self.lang, selected, total, bytes);
        // SAFETY: Updates live status summary label and Remove enablement on modal thread.
        unsafe {
            if !self.lbl_summary.is_null() {
                set_window_text(self.lbl_summary, &sum);
            }
            if self.allow_add_paths && !self.btn_remove.is_null() {
                let sel_cnt = SendMessageW(self.lv, LVM_GETSELECTEDCOUNT_MSG, 0, 0) as i32;
                set_enabled(self.btn_remove, sel_cnt > 0);
            }
        }
    }

    unsafe fn remove_selected_rows(&mut self) {
        if !self.allow_add_paths {
            return;
        }
        // SAFETY: Queries selected ListView rows and removes matching entries cleanly.
        unsafe {
            let mut remove_real = Vec::new();
            let mut cur = SendMessageW(
                self.lv,
                LVM_GETNEXTITEM,
                usize::MAX,
                LVNI_SELECTED as LPARAM,
            ) as i32;
            while cur >= 0 {
                if let Some(&real_idx) = self.visible_indices.get(cur as usize) {
                    remove_real.push(real_idx);
                }
                cur = SendMessageW(
                    self.lv,
                    LVM_GETNEXTITEM,
                    cur as WPARAM,
                    LVNI_SELECTED as LPARAM,
                ) as i32;
            }
            if remove_real.is_empty() {
                return;
            }
            remove_real.sort_unstable();
            remove_real.dedup();
            for idx in remove_real.into_iter().rev() {
                if idx < self.rows.len() {
                    self.rows.remove(idx);
                }
            }
            self.populate_rows();
        }
    }

    unsafe fn populate_rows(&mut self) {
        // SAFETY: `self.lv` and `self.edit_search` are valid controls created during `WM_CREATE`.
        unsafe {
            let query = get_window_text(self.edit_search)
                .trim()
                .to_ascii_lowercase();
            self.hover_row = None;
            self.suppress_lv = true;
            SendMessageW(self.lv, LVM_DELETEALLITEMS, 0, 0);
            self.visible_indices.clear();
            for (idx, r) in self.rows.iter().enumerate() {
                let c1_low = r.col1.to_ascii_lowercase();
                let c2_low = r.col2.to_ascii_lowercase();
                let src_ok = match self.source_filter {
                    ModalSourceFilter::All => true,
                    ModalSourceFilter::Winget => c1_low.starts_with("[winget]"),
                    ModalSourceFilter::Scoop => c1_low.starts_with("[scoop]"),
                    ModalSourceFilter::Choco => c1_low.starts_with("[choco]"),
                };
                if !src_ok {
                    continue;
                }
                if !query.is_empty() && !c1_low.contains(&query) && !c2_low.contains(&query) {
                    continue;
                }
                let lv_row = self.visible_indices.len();
                self.visible_indices.push(idx);
                lv_add_row(self.lv, lv_row, &[&r.col1, &r.col2], r.checked);
            }
            self.suppress_lv = false;
            self.update_summary();
        }
    }

    unsafe fn set_all_checked(&mut self, checked: bool) {
        self.suppress_lv = true;
        for (lv_row, &row_idx) in self.visible_indices.iter().enumerate() {
            if let Some(slot) = self.rows.get_mut(row_idx) {
                slot.checked = checked;
            }
            // SAFETY: `lv_row` matches populated ListView rows.
            unsafe {
                lv_set_checked(self.lv, lv_row, checked);
            }
        }
        self.suppress_lv = false;
        // SAFETY: Updates selection count & size summary label.
        unsafe {
            self.update_summary();
        }
    }

    unsafe fn add_custom_path(&mut self, path: PathBuf, probe_limit: usize) {
        let ps = path.to_string_lossy().to_string();
        if !self.rows.iter().any(|r| r.col1.eq_ignore_ascii_case(&ps)) {
            let probe = probe_path(&path, &[], probe_limit);
            let badge = probe.format_badge_lang(self.lang);
            self.rows.push(ChecklistRow {
                col1: ps,
                col2: badge,
                checked: true,
                bytes: probe.bytes,
            });
            // SAFETY: Rebuilds visible filtered rows in the live ListView.
            unsafe {
                self.populate_rows();
            }
        }
    }

    unsafe fn btn_fit_w(&self, ctl: HWND, min_px: i32) -> i32 {
        // SAFETY: Reads text and font metrics from live child control `ctl`.
        unsafe {
            let txt = get_window_text(ctl);
            let tw = measure_text_width(ctl, self.font_ui, &txt);
            (tw + sc(22, self.dpi)).max(sc(min_px, self.dpi))
        }
    }

    unsafe fn layout(&mut self) {
        // SAFETY: Repositions modal controls proportionally inside client bounds of `self.hwnd`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let d = self.dpi;
            let pad = sc(12, d);
            let btn_h = sc(28, d);
            let gap = sc(6, d);
            let ed_h = sc(18, d);
            let ed_y_off = ((btn_h - ed_h) / 2).max(2);

            let mut x = pad;
            for (btn, min_w) in [(self.btn_all, 88), (self.btn_none, 98)] {
                let bw = self.btn_fit_w(btn, min_w);
                MoveWindow(btn, x, pad, bw, btn_h, 1);
                x += bw + gap;
            }
            if self.allow_add_paths {
                let w_dir = self.btn_fit_w(self.btn_add_dir, 112);
                MoveWindow(self.btn_add_dir, x, pad, w_dir, btn_h, 1);
                x += w_dir + gap;
                let w_file = self.btn_fit_w(self.btn_add_file, 102);
                MoveWindow(self.btn_add_file, x, pad, w_file, btn_h, 1);
                x += w_file + gap;
                let w_rem = self.btn_fit_w(self.btn_remove, 76);
                MoveWindow(self.btn_remove, x, pad, w_rem, btn_h, 1);
                x += w_rem + gap;
            }
            if self.enable_source_filters {
                for (ctl, min_w) in [
                    (self.btn_src_all, 44),
                    (self.btn_src_winget, 62),
                    (self.btn_src_scoop, 58),
                    (self.btn_src_choco, 58),
                ] {
                    let bw = self.btn_fit_w(ctl, min_w);
                    MoveWindow(ctl, x, pad, bw, btn_h, 1);
                    x += bw + gap;
                }
            }

            let ok_w = self
                .btn_fit_w(self.btn_ok, 96)
                .max(self.btn_fit_w(self.btn_cancel, 96));
            let sum_w = (w - pad * 2 - ok_w * 2 - sc(16, d)).max(120);
            let search_w = (w - pad - x).max(sc(140, d));
            if w - pad - x >= sc(140, d) {
                self.search_frame = RECT {
                    left: x,
                    top: pad,
                    right: x + search_w,
                    bottom: pad + btn_h,
                };
                MoveWindow(
                    self.edit_search,
                    x + sc(24, d),
                    pad + ed_y_off,
                    (search_w - sc(46, d)).max(60),
                    ed_h,
                    1,
                );
                let lv_y = pad + btn_h + sc(8, d);
                let lv_w = (w - pad * 2).max(160);
                let lv_h = (h - lv_y - btn_h - pad * 2).max(120);
                MoveWindow(self.lv, pad, lv_y, lv_w, lv_h, 1);
                let c1_w = sc(175, d).min((lv_w / 3).max(sc(110, d)));
                let c0_w = (lv_w - c1_w - sc(26, d)).max(sc(180, d));
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 0, c0_w as LPARAM);
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 1, c1_w as LPARAM);
                let y_bot = lv_y + lv_h + pad;
                MoveWindow(self.lbl_summary, pad, y_bot + sc(4, d), sum_w, sc(20, d), 1);
                MoveWindow(self.btn_cancel, w - pad - ok_w, y_bot, ok_w, btn_h, 1);
                MoveWindow(
                    self.btn_ok,
                    w - pad - ok_w * 2 - sc(8, d),
                    y_bot,
                    ok_w,
                    btn_h,
                    1,
                );
            } else {
                let y2 = pad + btn_h + sc(6, d);
                let sw = (w - pad * 2).max(120);
                self.search_frame = RECT {
                    left: pad,
                    top: y2,
                    right: pad + sw,
                    bottom: y2 + btn_h,
                };
                MoveWindow(
                    self.edit_search,
                    pad + sc(24, d),
                    y2 + ed_y_off,
                    (sw - sc(46, d)).max(60),
                    ed_h,
                    1,
                );
                let lv_y = y2 + btn_h + sc(8, d);
                let lv_w = (w - pad * 2).max(160);
                let lv_h = (h - lv_y - btn_h - pad * 2).max(120);
                MoveWindow(self.lv, pad, lv_y, lv_w, lv_h, 1);
                let c1_w = sc(175, d).min((lv_w / 3).max(sc(110, d)));
                let c0_w = (lv_w - c1_w - sc(26, d)).max(sc(180, d));
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 0, c0_w as LPARAM);
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 1, c1_w as LPARAM);
                let y_bot = lv_y + lv_h + pad;
                MoveWindow(self.lbl_summary, pad, y_bot + sc(4, d), sum_w, sc(20, d), 1);
                MoveWindow(self.btn_cancel, w - pad - ok_w, y_bot, ok_w, btn_h, 1);
                MoveWindow(
                    self.btn_ok,
                    w - pad - ok_w * 2 - sc(8, d),
                    y_bot,
                    ok_w,
                    btn_h,
                    1,
                );
            }
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
    }
}

unsafe extern "system" fn modal_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` stores a live `&mut ModalState` from `show_checklist_dialog`.
    unsafe {
        if msg == WM_CREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let mstate = &mut *(cs.lpCreateParams as *mut ModalState);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, mstate as *mut ModalState as isize);
            mstate.hwnd = hwnd;

            let lang = mstate.lang;
            mstate.btn_all = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(lang, K::DlgCheckAll),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_DLG_ALL,
                mstate.font_ui,
            );
            mstate.btn_none = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(lang, K::DlgUncheckAll),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_DLG_NONE,
                mstate.font_ui,
            );
            if mstate.allow_add_paths {
                mstate.btn_add_dir = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    tr(lang, K::DlgAddFolder),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_DLG_ADD_DIR,
                    mstate.font_ui,
                );
                mstate.btn_add_file = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    tr(lang, K::DlgAddFile),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_DLG_ADD_FILE,
                    mstate.font_ui,
                );
                mstate.btn_remove = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    tr(lang, K::BtnRemove),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_DLG_REMOVE,
                    mstate.font_ui,
                );
                set_enabled(mstate.btn_remove, false);
            }
            if mstate.enable_source_filters {
                for (slot, label, ctl_id) in [
                    (
                        &mut mstate.btn_src_all,
                        tr(lang, K::FilterAll),
                        ID_DLG_SRC_ALL,
                    ),
                    (&mut mstate.btn_src_winget, "Winget", ID_DLG_SRC_WINGET),
                    (&mut mstate.btn_src_scoop, "Scoop", ID_DLG_SRC_SCOOP),
                    (&mut mstate.btn_src_choco, "Choco", ID_DLG_SRC_CHOCO),
                ] {
                    *slot = create_ctrl(
                        hwnd,
                        cs.hInstance,
                        "BUTTON",
                        label,
                        WS_TABSTOP | BS_OWNERDRAW as u32,
                        ctl_id,
                        mstate.font_ui,
                    );
                }
            }
            mstate.edit_search = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                "",
                WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32,
                ID_DLG_SEARCH,
                mstate.font_ui,
            );
            attach_fluent_edit(mstate.edit_search, hwnd);
            set_edit_margins(mstate.edit_search, mstate.dpi);
            set_cue_banner(mstate.edit_search, tr(lang, K::SearchCue));

            mstate.lv = create_ctrl(
                hwnd,
                cs.hInstance,
                "SysListView32",
                "",
                WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS,
                ID_DLG_LIST,
                mstate.font_ui,
            );
            mstate.lbl_summary = create_ctrl(
                hwnd,
                cs.hInstance,
                "STATIC",
                "",
                SS_LEFT | SS_NOPREFIX,
                0,
                mstate.font_ui,
            );
            mstate.btn_ok = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(lang, K::DlgOk),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_DLG_OK,
                mstate.font_ui,
            );
            mstate.btn_cancel = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(lang, K::BtnCancel),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_DLG_CANCEL,
                mstate.font_ui,
            );
            for b in [
                mstate.btn_all,
                mstate.btn_none,
                mstate.btn_add_dir,
                mstate.btn_add_file,
                mstate.btn_remove,
                mstate.btn_src_all,
                mstate.btn_src_winget,
                mstate.btn_src_scoop,
                mstate.btn_src_choco,
                mstate.btn_ok,
                mstate.btn_cancel,
            ] {
                attach_hover_button(b);
            }
            return 0;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ModalState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let mstate = &mut *ptr;

        match msg {
            DM_GETDEFID => ((DC_HASDEFID & 0xFFFF) << 16) | (ID_DLG_OK as LRESULT),
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                let work = monitor_work_area(hwnd);
                let (min_w, min_h) =
                    clamp_rect_to_work_area(sc(520, mstate.dpi), sc(360, mstate.dpi), work);
                mmi.ptMinTrackSize.x = min_w;
                mmi.ptMinTrackSize.y = min_h;
                0
            }
            WM_SIZE => {
                mstate.layout();
                0
            }
            WM_DPICHANGED_MSG => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 72 {
                    mstate.dpi = new_dpi;
                    let old_f = mstate.font_ui;
                    mstate.font_ui =
                        make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, new_dpi);
                    for ctl in [
                        mstate.btn_all,
                        mstate.btn_none,
                        mstate.btn_add_dir,
                        mstate.btn_add_file,
                        mstate.btn_remove,
                        mstate.btn_src_all,
                        mstate.btn_src_winget,
                        mstate.btn_src_scoop,
                        mstate.btn_src_choco,
                        mstate.edit_search,
                        mstate.lv,
                        mstate.lbl_summary,
                        mstate.btn_ok,
                        mstate.btn_cancel,
                    ] {
                        if !ctl.is_null() {
                            SendMessageW(ctl, WM_SETFONT, mstate.font_ui as WPARAM, 1);
                        }
                    }
                    if !old_f.is_null() {
                        DeleteObject(old_f);
                    }
                    set_edit_margins(mstate.edit_search, new_dpi);
                    let mut ciml = mstate.chk_iml;
                    let mut riml = mstate.row_iml;
                    apply_listview_theme(mstate.lv, &mstate.theme, new_dpi, &mut ciml, &mut riml);
                    mstate.chk_iml = ciml;
                    mstate.row_iml = riml;
                    let sr = &*(lparam as *const RECT);
                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        sr.left,
                        sr.top,
                        sr.right - sr.left,
                        sr.bottom - sr.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    mstate.layout();
                }
                0
            }
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, mstate.theme.br_main);
                1
            }
            WM_LBUTTONDOWN => {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let crc = search_clear_rect(&mstate.search_frame, mstate.dpi);
                if pt_in_rect(&crc, x, y) && !get_window_text(mstate.edit_search).is_empty() {
                    set_window_text(mstate.edit_search, "");
                    SetFocus(mstate.edit_search);
                    mstate.populate_rows();
                    InvalidateRect(hwnd, &mstate.search_frame, 0);
                }
                0
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                FillRect(hdc, &ps.rcPaint, mstate.theme.br_main);
                let frame = [InputFrame {
                    edit: mstate.edit_search,
                    rect: mstate.search_frame,
                    is_search: true,
                }];
                paint_input_frames(hdc, &frame, &mstate.theme, mstate.dpi);
                EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                SetBkMode(wparam as HDC, TRANSPARENT as i32);
                SetTextColor(wparam as HDC, mstate.theme.fg_text);
                mstate.theme.br_main as LRESULT
            }
            WM_CTLCOLOREDIT => {
                SetBkColor(wparam as HDC, mstate.theme.bg_input);
                SetTextColor(wparam as HDC, mstate.theme.fg_text);
                mstate.theme.br_input as LRESULT
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                let style = if dis.CtlID == ID_DLG_OK as u32 {
                    ButtonStyle::Primary
                } else if dis.CtlID == ID_DLG_REMOVE as u32 {
                    ButtonStyle::Danger
                } else if (ID_DLG_SRC_ALL as u32..=ID_DLG_SRC_CHOCO as u32).contains(&dis.CtlID) {
                    let active = matches!(
                        (dis.CtlID as i32, mstate.source_filter),
                        (ID_DLG_SRC_ALL, ModalSourceFilter::All)
                            | (ID_DLG_SRC_WINGET, ModalSourceFilter::Winget)
                            | (ID_DLG_SRC_SCOOP, ModalSourceFilter::Scoop)
                            | (ID_DLG_SRC_CHOCO, ModalSourceFilter::Choco)
                    );
                    if active {
                        ButtonStyle::PillSelected
                    } else {
                        ButtonStyle::Ghost
                    }
                } else {
                    ButtonStyle::Secondary
                };
                draw_fluent_button(
                    dis,
                    &mstate.theme,
                    style,
                    is_hwnd_hovered(dis.hwndItem),
                    mstate.theme.bg_main,
                    mstate.dpi,
                );
                1
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as i32;
                let code = ((wparam >> 16) & 0xFFFF) as u32;
                match id {
                    ID_DLG_SEARCH if code == EN_CHANGE => mstate.populate_rows(),
                    ID_DLG_ALL => mstate.set_all_checked(true),
                    ID_DLG_NONE => mstate.set_all_checked(false),
                    ID_DLG_SRC_ALL | ID_DLG_SRC_WINGET | ID_DLG_SRC_SCOOP | ID_DLG_SRC_CHOCO => {
                        mstate.source_filter = match id {
                            ID_DLG_SRC_WINGET => ModalSourceFilter::Winget,
                            ID_DLG_SRC_SCOOP => ModalSourceFilter::Scoop,
                            ID_DLG_SRC_CHOCO => ModalSourceFilter::Choco,
                            _ => ModalSourceFilter::All,
                        };
                        for b in [
                            mstate.btn_src_all,
                            mstate.btn_src_winget,
                            mstate.btn_src_scoop,
                            mstate.btn_src_choco,
                        ] {
                            InvalidateRect(b, std::ptr::null(), 0);
                        }
                        mstate.populate_rows();
                    }
                    ID_DLG_ADD_DIR => {
                        let prompt_title = tr(mstate.lang, K::DlgSelectAddFolder);
                        let _ = mstate;
                        if let Some(p) = browse_folder(hwnd as isize, prompt_title) {
                            (&mut *ptr).add_custom_path(p, 500);
                        }
                    }
                    ID_DLG_ADD_FILE => {
                        let (prompt_title, filter_all) = (
                            tr(mstate.lang, K::DlgSelectAddFile),
                            tr(mstate.lang, K::FileFilterAll),
                        );
                        let _ = mstate;
                        if let Some(p) =
                            browse_file_with_filter(hwnd as isize, prompt_title, filter_all)
                        {
                            (&mut *ptr).add_custom_path(p, 10);
                        }
                    }
                    ID_DLG_REMOVE => mstate.remove_selected_rows(),
                    ID_DLG_OK | IDOK => {
                        mstate.accepted = true;
                        mstate.done = true;
                        DestroyWindow(hwnd);
                    }
                    ID_DLG_CANCEL | IDCANCEL => {
                        mstate.accepted = false;
                        mstate.done = true;
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                0
            }
            WM_NOTIFY => {
                let hdr = &*(lparam as *const NMHDR);
                if hdr.idFrom == ID_DLG_LIST as usize && hdr.code == NM_CUSTOMDRAW {
                    return handle_listview_customdraw(
                        mstate.lv,
                        lparam,
                        &mstate.theme,
                        mstate.dpi,
                        mstate.hover_row,
                        (false, false),
                        |_| (CellTone::Text, CellTone::Muted),
                    );
                }
                if hdr.idFrom == ID_DLG_LIST as usize && !mstate.suppress_lv {
                    if hdr.code == LVN_ITEMCHANGED {
                        let nmlv = &*(lparam as *const NMLISTVIEW);
                        if (nmlv.uChanged & LVIF_STATE) != 0 {
                            if ((nmlv.uNewState ^ nmlv.uOldState) & LVIS_STATEIMAGEMASK) != 0 {
                                let lv_row = nmlv.iItem as usize;
                                if let Some(&real_idx) = mstate.visible_indices.get(lv_row) {
                                    mstate.rows[real_idx].checked =
                                        ((nmlv.uNewState >> 12) & 0xF) == 2;
                                }
                            }
                            mstate.update_summary();
                        }
                    } else if hdr.code == NM_DBLCLK {
                        let nmlv = &*(lparam as *const NMLISTVIEW);
                        let lv_row = nmlv.iItem;
                        if lv_row >= 0 && (lv_row as usize) < mstate.visible_indices.len() {
                            let v = !lv_is_checked(mstate.lv, lv_row as usize);
                            lv_set_checked(mstate.lv, lv_row as usize, v);
                        }
                    } else if hdr.code == LVN_KEYDOWN {
                        let kd = &*(lparam as *const NMLVKEYDOWN);
                        if kd.wVKey == 0x20 {
                            let sel_cnt =
                                SendMessageW(mstate.lv, LVM_GETSELECTEDCOUNT_MSG, 0, 0) as i32;
                            if sel_cnt > 1 {
                                let mut first_target = None;
                                let mut rows_to_flip = Vec::new();
                                let mut cur = SendMessageW(
                                    mstate.lv,
                                    LVM_GETNEXTITEM,
                                    usize::MAX,
                                    LVNI_SELECTED as LPARAM,
                                ) as i32;
                                while cur >= 0 {
                                    if first_target.is_none() {
                                        first_target =
                                            Some(!lv_is_checked(mstate.lv, cur as usize));
                                    }
                                    rows_to_flip.push(cur as usize);
                                    cur = SendMessageW(
                                        mstate.lv,
                                        LVM_GETNEXTITEM,
                                        cur as WPARAM,
                                        LVNI_SELECTED as LPARAM,
                                    ) as i32;
                                }
                                if let Some(next_chk) = first_target {
                                    mstate.suppress_lv = true;
                                    for r in rows_to_flip {
                                        if let Some(&real_idx) = mstate.visible_indices.get(r) {
                                            mstate.rows[real_idx].checked = next_chk;
                                        }
                                        lv_set_checked(mstate.lv, r, next_chk);
                                    }
                                    mstate.suppress_lv = false;
                                    mstate.update_summary();
                                    return 1;
                                }
                            }
                        }
                    }
                }
                0
            }
            WM_CLOSE => {
                mstate.accepted = false;
                mstate.done = true;
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn modal_lv_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Forwards subclassed ListView header `NM_CUSTOMDRAW`, tracks hover row, and delegates remaining messages.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ModalState;
        if !ptr.is_null() {
            if msg == WM_MOUSEMOVE {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let next_hover = lv_hittest_client_row(hwnd, x, y);
                let prev_hover = {
                    let ms = &mut *ptr;
                    let old = ms.hover_row;
                    if old != next_hover {
                        ms.hover_row = next_hover;
                    }
                    old
                };
                if prev_hover.is_none() {
                    track_mouse_leave(hwnd);
                }
                if prev_hover != next_hover {
                    if let Some(r) = prev_hover {
                        SendMessageW(hwnd, LVM_REDRAWITEMS_MSG, r as WPARAM, r as LPARAM);
                    }
                    if let Some(r) = next_hover {
                        SendMessageW(hwnd, LVM_REDRAWITEMS_MSG, r as WPARAM, r as LPARAM);
                    }
                }
            } else if msg == WM_MOUSELEAVE_MSG {
                let prev_hover = (*ptr).hover_row.take();
                if let Some(r) = prev_hover {
                    SendMessageW(hwnd, LVM_REDRAWITEMS_MSG, r as WPARAM, r as LPARAM);
                }
            }
            let mstate = &*ptr;
            if msg == WM_NOTIFY {
                let nm = &*(lparam as *const NMHDR);
                if nm.code == NM_CUSTOMDRAW {
                    let lv_hdr = SendMessageW(hwnd, LVM_GETHEADER, 0, 0) as HWND;
                    if !lv_hdr.is_null() && nm.hwndFrom == lv_hdr {
                        if let Some(res) = handle_header_customdraw(
                            lv_hdr,
                            lparam,
                            &mstate.theme,
                            mstate.font_ui,
                            mstate.dpi,
                        ) {
                            return res;
                        }
                    }
                }
            }
            if mstate.orig_lv_proc.is_some() {
                return CallWindowProcW(mstate.orig_lv_proc, hwnd, msg, wparam, lparam);
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

const ID_PM_EDIT1: i32 = 601;
const ID_PM_EDIT2: i32 = 602;
const ID_PM_OK: i32 = 603;
const ID_PM_CANCEL: i32 = 604;
const ID_PM_SHOW_PW: i32 = 605;
const ID_PM_STRENGTH: i32 = 606;
const ID_PM_BROWSE: i32 = 607;

struct PromptState {
    chrome: DialogChrome,
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    dpi: u32,
    message: String,
    initial: String,
    password_mode: bool,
    confirm_mode: bool,
    browse_folder: bool,
    show_pw: bool,
    lbl_msg: HWND,
    lbl_confirm: HWND,
    edit1: HWND,
    edit2: HWND,
    last_edit: HWND,
    btn_browse: HWND,
    btn_ok: HWND,
    btn_cancel: HWND,
    edit1_frame: RECT,
    edit2_frame: RECT,
    chk_show: HWND,
    lbl_strength: HWND,
    result: Option<String>,
    done: bool,
}

pub unsafe fn prompt_password_dialog(
    chrome: DialogChrome,
    title: &str,
    message: &str,
    confirm: bool,
) -> Option<String> {
    // SAFETY: Caller supplies valid dialog parent/instance handles on GUI thread.
    unsafe {
        show_prompt_dialog(PromptDialogOpts {
            chrome,
            title,
            message,
            initial: "",
            password_mode: true,
            confirm_mode: confirm,
            browse_folder: false,
        })
    }
}

pub unsafe fn prompt_text_dialog(
    chrome: DialogChrome,
    title: &str,
    message: &str,
    initial: &str,
) -> Option<String> {
    // SAFETY: Caller supplies valid dialog parent/instance handles on GUI thread.
    unsafe {
        show_prompt_dialog(PromptDialogOpts {
            chrome,
            title,
            message,
            initial,
            password_mode: false,
            confirm_mode: false,
            browse_folder: false,
        })
    }
}

pub unsafe fn prompt_folder_path_dialog(
    chrome: DialogChrome,
    title: &str,
    message: &str,
    initial: &str,
) -> Option<String> {
    // SAFETY: Shows prompt dialog with integrated Browse Folder button on GUI thread.
    unsafe {
        show_prompt_dialog(PromptDialogOpts {
            chrome,
            title,
            message,
            initial,
            password_mode: false,
            confirm_mode: false,
            browse_folder: true,
        })
    }
}

unsafe fn show_prompt_dialog(opts: PromptDialogOpts<'_>) -> Option<String> {
    let chrome = opts.chrome;
    let cls = to_wide("RustRestorePromptClass");
    let title_w = to_wide(opts.title);

    // SAFETY: Standard synchronous Win32 modal prompt dialog with password masking, Enter key `DM_GETDEFID`, and zeroization.
    unsafe {
        let font_ui = make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, chrome.dpi);
        let zero_rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut pstate = Box::new(PromptState {
            chrome,
            font_ui,
            theme: Theme::new(chrome.dark),
            lang: chrome.lang,
            dpi: chrome.dpi,
            message: opts.message.to_string(),
            initial: opts.initial.to_string(),
            password_mode: opts.password_mode,
            confirm_mode: opts.confirm_mode,
            browse_folder: opts.browse_folder,
            show_pw: false,
            lbl_msg: std::ptr::null_mut(),
            lbl_confirm: std::ptr::null_mut(),
            edit1: std::ptr::null_mut(),
            edit2: std::ptr::null_mut(),
            last_edit: std::ptr::null_mut(),
            btn_browse: std::ptr::null_mut(),
            btn_ok: std::ptr::null_mut(),
            btn_cancel: std::ptr::null_mut(),
            edit1_frame: zero_rc,
            edit2_frame: zero_rc,
            chk_show: std::ptr::null_mut(),
            lbl_strength: std::ptr::null_mut(),
            result: None,
            done: false,
        });

        let work = monitor_work_area(chrome.parent);
        let base_h = if opts.confirm_mode {
            285
        } else if opts.password_mode {
            225
        } else {
            190
        };
        let (w, h) = clamp_rect_to_work_area(sc(490, chrome.dpi), sc(base_h, chrome.dpi), work);
        let mut prc: RECT = std::mem::zeroed();
        GetWindowRect(chrome.parent, &mut prc);
        let x = (prc.left + ((prc.right - prc.left - w) / 2))
            .clamp(work.left + 8, (work.right - w - 8).max(work.left + 8));
        let y = (prc.top + ((prc.bottom - prc.top - h) / 2))
            .clamp(work.top + 8, (work.bottom - h - 8).max(work.top + 8));

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            chrome.parent,
            std::ptr::null_mut(),
            chrome.hinst,
            (&mut *pstate as *mut PromptState) as *const _,
        );
        if hwnd.is_null() {
            DeleteObject(font_ui);
            return None;
        }

        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_BIG as WPARAM,
            chrome.icon_big as LPARAM,
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as WPARAM,
            chrome.icon_small as LPARAM,
        );
        apply_window_dark_mode(hwnd, &pstate.theme);
        SetFocus(pstate.edit1);

        run_modal_message_loop(chrome.parent, hwnd, || !pstate.done);
        DeleteObject(pstate.font_ui);
        pstate.result
    }
}

impl PromptState {
    unsafe fn update_strength_label(&self) {
        if self.lbl_strength.is_null() || !self.password_mode || !self.confirm_mode {
            return;
        }
        // SAFETY: Reads edit control text and updates sibling label + clears temporary buffer.
        unsafe {
            let mut pw = get_window_text(self.edit1);
            let txt = if pw.is_empty() {
                ""
            } else {
                match password_strength_level(&pw) {
                    0 => tr(self.lang, K::PwStrengthWeak),
                    1 => tr(self.lang, K::PwStrengthFair),
                    2 => tr(self.lang, K::PwStrengthGood),
                    _ => tr(self.lang, K::PwStrengthStrong),
                }
            };
            zeroize_string(&mut pw);
            set_window_text(self.lbl_strength, txt);
            InvalidateRect(self.lbl_strength, std::ptr::null(), 1);
        }
    }

    unsafe fn wipe_and_destroy(&self, hwnd: HWND) {
        // SAFETY: Clears Win32 EDIT buffers before `DestroyWindow` so plaintext secrets don't persist in user32 heap.
        unsafe {
            if !self.edit1.is_null() {
                set_window_text(self.edit1, "");
            }
            if !self.edit2.is_null() {
                set_window_text(self.edit2, "");
            }
            DestroyWindow(hwnd);
        }
    }

    unsafe fn layout(&mut self, hwnd: HWND) {
        let d = self.dpi;
        // SAFETY: Repositions Prompt dialog controls cleanly on `WM_CREATE` or `WM_DPICHANGED_MSG`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let cw = rc.right - rc.left;
            let ch = rc.bottom - rc.top;
            let pad = sc(14, d);
            let inner_w = (cw - pad * 2).max(160);
            MoveWindow(self.lbl_msg, pad, pad, inner_w, sc(36, d), 1);

            let ed_box_h = sc(28, d);
            let ed_in_h = sc(18, d);
            let ed_y_off = ((ed_box_h - ed_in_h) / 2).max(2);
            let y_e1 = pad + sc(40, d);
            let mut browse_w = 0;
            if !self.btn_browse.is_null() {
                let b_txt = tr(self.lang, K::DlgBrowse);
                let bw = (measure_text_width(self.btn_browse, self.font_ui, b_txt) + sc(20, d))
                    .max(sc(86, d));
                MoveWindow(self.btn_browse, pad + inner_w - bw, y_e1, bw, ed_box_h, 1);
                browse_w = bw + sc(6, d);
            }
            let e1_box_w = (inner_w - browse_w).max(sc(140, d));
            self.edit1_frame = RECT {
                left: pad,
                top: y_e1,
                right: pad + e1_box_w,
                bottom: y_e1 + ed_box_h,
            };
            MoveWindow(
                self.edit1,
                pad + sc(6, d),
                y_e1 + ed_y_off,
                (e1_box_w - sc(12, d)).max(80),
                ed_in_h,
                1,
            );

            let mut y_after = y_e1 + ed_box_h + sc(8, d);
            if !self.lbl_confirm.is_null() && !self.edit2.is_null() {
                MoveWindow(self.lbl_confirm, pad, y_after, inner_w, sc(18, d), 1);
                let y_e2 = y_after + sc(20, d);
                self.edit2_frame = RECT {
                    left: pad,
                    top: y_e2,
                    right: pad + inner_w,
                    bottom: y_e2 + ed_box_h,
                };
                MoveWindow(
                    self.edit2,
                    pad + sc(6, d),
                    y_e2 + ed_y_off,
                    (inner_w - sc(12, d)).max(80),
                    ed_in_h,
                    1,
                );
                y_after = y_e2 + ed_box_h + sc(8, d);
            }

            if !self.chk_show.is_null() {
                let chk_w = if self.confirm_mode {
                    inner_w / 2
                } else {
                    inner_w
                };
                MoveWindow(self.chk_show, pad, y_after, chk_w, sc(22, d), 1);
                if !self.lbl_strength.is_null() {
                    MoveWindow(
                        self.lbl_strength,
                        pad + chk_w + sc(8, d),
                        y_after + sc(2, d),
                        (inner_w - chk_w - sc(8, d)).max(80),
                        sc(20, d),
                        1,
                    );
                }
            }

            let btn_h = sc(28, d);
            let y_btn = ch - pad - btn_h;
            let cancel_txt = tr(self.lang, K::BtnCancel);
            let ok_txt = tr(self.lang, K::DlgOk);
            let btn_w = sc(88, d)
                .max(measure_text_width(self.btn_cancel, self.font_ui, cancel_txt) + sc(22, d))
                .max(measure_text_width(self.btn_ok, self.font_ui, ok_txt) + sc(22, d));
            MoveWindow(self.btn_cancel, cw - pad - btn_w, y_btn, btn_w, btn_h, 1);
            MoveWindow(
                self.btn_ok,
                cw - pad - btn_w * 2 - sc(8, d),
                y_btn,
                btn_w,
                btn_h,
                1,
            );
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }
}

unsafe extern "system" fn prompt_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to stack/box-pinned `PromptState` alive for modal duration.
    unsafe {
        if msg == WM_CREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let st = &mut *(cs.lpCreateParams as *mut PromptState);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as *mut PromptState as isize);

            st.lbl_msg = create_ctrl(
                hwnd,
                cs.hInstance,
                "STATIC",
                &st.message,
                SS_LEFT | SS_NOPREFIX,
                0,
                st.font_ui,
            );

            let mut edit_st = WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32;
            if st.password_mode {
                edit_st |= ES_PASSWORD as u32;
            }
            if st.browse_folder {
                let b_txt = tr(st.lang, K::DlgBrowse);
                st.btn_browse = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    b_txt,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_PM_BROWSE,
                    st.font_ui,
                );
                attach_hover_button(st.btn_browse);
            }
            st.edit1 = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                &st.initial,
                edit_st,
                ID_PM_EDIT1,
                st.font_ui,
            );
            st.last_edit = st.edit1;
            attach_fluent_edit(st.edit1, hwnd);
            set_edit_margins(st.edit1, st.dpi);

            if st.confirm_mode {
                st.lbl_confirm = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "STATIC",
                    tr(st.lang, K::PromptConfirmPw),
                    SS_LEFT | SS_NOPREFIX,
                    0,
                    st.font_ui,
                );
                st.edit2 = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "EDIT",
                    "",
                    edit_st,
                    ID_PM_EDIT2,
                    st.font_ui,
                );
                attach_fluent_edit(st.edit2, hwnd);
                set_edit_margins(st.edit2, st.dpi);
            }

            if st.password_mode {
                st.chk_show = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    tr(st.lang, K::ChkShowPw),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_PM_SHOW_PW,
                    st.font_ui,
                );

                if st.confirm_mode {
                    st.lbl_strength = create_ctrl(
                        hwnd,
                        cs.hInstance,
                        "STATIC",
                        "",
                        SS_LEFT | SS_NOPREFIX,
                        ID_PM_STRENGTH,
                        st.font_ui,
                    );
                }
            }

            let cancel_txt = tr(st.lang, K::BtnCancel);
            let ok_txt = tr(st.lang, K::DlgOk);
            st.btn_cancel = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                cancel_txt,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_PM_CANCEL,
                st.font_ui,
            );
            st.btn_ok = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                ok_txt,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_PM_OK,
                st.font_ui,
            );
            attach_hover_button(st.btn_cancel);
            attach_hover_button(st.btn_ok);
            st.layout(hwnd);
            return 0;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PromptState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;

        match msg {
            DM_GETDEFID => ((DC_HASDEFID & 0xFFFF) << 16) | (ID_PM_OK as LRESULT),
            WM_DPICHANGED_MSG => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 72 {
                    st.dpi = new_dpi;
                    let old_f = st.font_ui;
                    st.font_ui = make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, new_dpi);
                    for ctl in [
                        st.lbl_msg,
                        st.lbl_confirm,
                        st.edit1,
                        st.edit2,
                        st.chk_show,
                        st.lbl_strength,
                        st.btn_browse,
                        st.btn_ok,
                        st.btn_cancel,
                    ] {
                        if !ctl.is_null() {
                            SendMessageW(ctl, WM_SETFONT, st.font_ui as WPARAM, 1);
                        }
                    }
                    if !old_f.is_null() {
                        DeleteObject(old_f);
                    }
                    set_edit_margins(st.edit1, new_dpi);
                    if !st.edit2.is_null() {
                        set_edit_margins(st.edit2, new_dpi);
                    }
                    let sr = &*(lparam as *const RECT);
                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        sr.left,
                        sr.top,
                        sr.right - sr.left,
                        sr.bottom - sr.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    st.layout(hwnd);
                }
                0
            }
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, st.theme.br_main);
                1
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                FillRect(hdc, &ps.rcPaint, st.theme.br_main);
                let mut frames = vec![InputFrame {
                    edit: st.edit1,
                    rect: st.edit1_frame,
                    is_search: false,
                }];
                if !st.edit2.is_null() {
                    frames.push(InputFrame {
                        edit: st.edit2,
                        rect: st.edit2_frame,
                        is_search: false,
                    });
                }
                paint_input_frames(hdc, &frames, &st.theme, st.dpi);
                EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let ctl = lparam as HWND;
                let color = if ctl == st.lbl_strength && !st.lbl_strength.is_null() {
                    let mut pw = get_window_text(st.edit1);
                    let lvl = if pw.is_empty() {
                        2
                    } else {
                        password_strength_level(&pw)
                    };
                    zeroize_string(&mut pw);
                    match lvl {
                        0 | 1 => st.theme.fg_amber,
                        2 => st.theme.fg_accent,
                        _ => st.theme.fg_green,
                    }
                } else {
                    st.theme.fg_text
                };
                SetBkMode(wparam as HDC, TRANSPARENT as i32);
                SetTextColor(wparam as HDC, color);
                st.theme.br_main as LRESULT
            }
            WM_CTLCOLOREDIT => {
                SetBkColor(wparam as HDC, st.theme.bg_input);
                SetTextColor(wparam as HDC, st.theme.fg_text);
                st.theme.br_input as LRESULT
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                if dis.CtlID == ID_PM_SHOW_PW as u32 {
                    draw_owner_checkbox_with_bg(
                        dis,
                        st.show_pw,
                        st.theme.bg_main,
                        &st.theme,
                        st.dpi,
                    );
                } else {
                    draw_owner_button_with_bg(
                        dis,
                        &st.theme,
                        dis.CtlID == ID_PM_OK as u32,
                        is_hwnd_hovered(dis.hwndItem),
                        st.theme.bg_main,
                        st.dpi,
                    );
                }
                1
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as i32;
                let code = ((wparam >> 16) & 0xFFFF) as u32;
                match id {
                    ID_PM_EDIT1 if code == EN_CHANGE => st.update_strength_label(),
                    ID_PM_EDIT1 if code == 0x0100 => st.last_edit = st.edit1,
                    ID_PM_EDIT2 if code == 0x0100 => st.last_edit = st.edit2,
                    ID_PM_BROWSE => {
                        let prompt_title = tr(st.lang, K::DlgSelectAddFolder);
                        let _ = st;
                        if let Some(dir) = browse_folder(hwnd as isize, prompt_title) {
                            let st = &mut *ptr;
                            set_window_text(st.edit1, &dir.to_string_lossy());
                            SetFocus(st.edit1);
                        }
                    }
                    ID_PM_SHOW_PW => {
                        st.show_pw = !st.show_pw;
                        let ch: WPARAM = if st.show_pw { 0 } else { 0x25CF };
                        SendMessageW(st.edit1, EM_SETPASSWORDCHAR, ch, 0);
                        InvalidateRect(st.edit1, std::ptr::null(), 1);
                        if !st.edit2.is_null() {
                            SendMessageW(st.edit2, EM_SETPASSWORDCHAR, ch, 0);
                            InvalidateRect(st.edit2, std::ptr::null(), 1);
                        }
                        InvalidateRect(st.chk_show, std::ptr::null(), 1);
                        let target_focus = if !st.last_edit.is_null() {
                            st.last_edit
                        } else {
                            st.edit1
                        };
                        SetFocus(target_focus);
                    }
                    ID_PM_OK | IDOK => {
                        let mut v1 = get_window_text(st.edit1);
                        let mut err_chrome = st.chrome;
                        err_chrome.parent = hwnd;
                        let (lang, pw_mode, conf_mode, e1, e2) = (
                            st.lang,
                            st.password_mode,
                            st.confirm_mode,
                            st.edit1,
                            st.edit2,
                        );
                        if pw_mode && v1.is_empty() {
                            zeroize_string(&mut v1);
                            let _ = st;
                            show_msg(
                                err_chrome,
                                tr(lang, K::TitlePwRequired),
                                tr(lang, K::MsgEnterPw),
                                MB_ICONWARNING,
                            );
                            SetFocus(e1);
                            return 0;
                        }
                        if conf_mode {
                            let mut v2 = get_window_text(e2);
                            let mismatch = v1 != v2;
                            zeroize_string(&mut v2);
                            if mismatch {
                                zeroize_string(&mut v1);
                                let _ = st;
                                show_msg(
                                    err_chrome,
                                    tr(lang, K::TitlePwMismatch),
                                    tr(lang, K::MsgPwMismatch),
                                    MB_ICONWARNING,
                                );
                                SetFocus(e2);
                                return 0;
                            }
                        }
                        let st = &mut *ptr;
                        st.result = Some(v1);
                        st.done = true;
                        st.wipe_and_destroy(hwnd);
                    }
                    ID_PM_CANCEL | IDCANCEL => {
                        st.result = None;
                        st.done = true;
                        st.wipe_and_destroy(hwnd);
                    }
                    _ => {}
                }
                0
            }
            WM_CLOSE => {
                st.result = None;
                st.done = true;
                st.wipe_and_destroy(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

const ID_VW_EDIT: i32 = 701;
const ID_VW_COPY: i32 = 702;
const ID_VW_CLOSE: i32 = 703;

struct ViewerState {
    hwnd: HWND,
    edit: HWND,
    edit_frame: RECT,
    btn_copy: HWND,
    btn_close: HWND,
    font_mono: HFONT,
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    dpi: u32,
    body: String,
    done: bool,
}

/// Show a resizable, scrollable, copyable themed report modal (used for Dry Run, Verify, Compare, Shortcuts/Help).
pub unsafe fn show_text_viewer_dialog(chrome: DialogChrome, title: &str, body: &str) {
    let cls = to_wide("RustRestoreViewerClass");
    let title_w = to_wide(title);
    let body_crlf = body.replace("\r\n", "\n").replace('\n', "\r\n");

    // SAFETY: Standard synchronous Win32 modal text report dialog owned by `chrome.parent`.
    unsafe {
        let font_ui = make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, chrome.dpi);
        let font_mono = make_font("Consolas", 9, FW_NORMAL, chrome.dpi);
        let mut st = Box::new(ViewerState {
            hwnd: std::ptr::null_mut(),
            edit: std::ptr::null_mut(),
            edit_frame: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            btn_copy: std::ptr::null_mut(),
            btn_close: std::ptr::null_mut(),
            font_mono,
            font_ui,
            theme: Theme::new(chrome.dark),
            lang: chrome.lang,
            dpi: chrome.dpi,
            body: body_crlf,
            done: false,
        });

        let work = monitor_work_area(chrome.parent);
        let (w, h) = clamp_rect_to_work_area(sc(720, chrome.dpi), sc(500, chrome.dpi), work);
        let mut prc: RECT = std::mem::zeroed();
        GetWindowRect(chrome.parent, &mut prc);
        let x = (prc.left + ((prc.right - prc.left - w) / 2))
            .clamp(work.left + 8, (work.right - w - 8).max(work.left + 8));
        let y = (prc.top + ((prc.bottom - prc.top - h) / 2))
            .clamp(work.top + 8, (work.bottom - h - 8).max(work.top + 8));

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_VISIBLE | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            chrome.parent,
            std::ptr::null_mut(),
            chrome.hinst,
            (&mut *st as *mut ViewerState) as *const _,
        );
        if hwnd.is_null() {
            DeleteObject(font_ui);
            DeleteObject(font_mono);
            return;
        }
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_BIG as WPARAM,
            chrome.icon_big as LPARAM,
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as WPARAM,
            chrome.icon_small as LPARAM,
        );
        apply_window_dark_mode(hwnd, &st.theme);
        st.layout();

        run_modal_message_loop(chrome.parent, hwnd, || !st.done);
        DeleteObject(st.font_ui);
        DeleteObject(st.font_mono);
    }
}

impl ViewerState {
    unsafe fn layout(&mut self) {
        // SAFETY: Repositions viewer edit box and buttons inside `self.hwnd`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let d = self.dpi;
            let pad = sc(12, d);
            let btn_h = sc(28, d);
            let eh = (h - pad * 3 - btn_h).max(sc(100, d));
            let ew = (w - pad * 2).max(160);
            self.edit_frame = RECT {
                left: pad,
                top: pad,
                right: pad + ew,
                bottom: pad + eh,
            };
            MoveWindow(
                self.edit,
                pad + sc(6, d),
                pad + sc(6, d),
                (ew - sc(12, d)).max(100),
                (eh - sc(12, d)).max(60),
                1,
            );

            let y_bot = pad + eh + pad;
            let copy_w =
                (measure_text_width(self.btn_copy, self.font_ui, &get_window_text(self.btn_copy))
                    + sc(22, d))
                .max(sc(100, d));
            let close_w = (measure_text_width(
                self.btn_close,
                self.font_ui,
                &get_window_text(self.btn_close),
            ) + sc(22, d))
            .max(sc(92, d));
            MoveWindow(self.btn_close, w - pad - close_w, y_bot, close_w, btn_h, 1);
            MoveWindow(
                self.btn_copy,
                w - pad - close_w - sc(8, d) - copy_w,
                y_bot,
                copy_w,
                btn_h,
                1,
            );
        }
    }
}

unsafe extern "system" fn viewer_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to live `ViewerState` for duration of modal loop.
    unsafe {
        if msg == WM_CREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let st = &mut *(cs.lpCreateParams as *mut ViewerState);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as *mut ViewerState as isize);
            st.hwnd = hwnd;
            st.edit = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                &st.body,
                WS_VSCROLL
                    | WS_TABSTOP
                    | (ES_LEFT | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                ID_VW_EDIT,
                st.font_mono,
            );
            attach_fluent_edit(st.edit, hwnd);
            SendMessageW(st.edit, EM_SETLIMITTEXT, 2_000_000, 0);
            set_edit_margins(st.edit, st.dpi);

            st.btn_copy = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(st.lang, K::BtnCopyLog),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_VW_COPY,
                st.font_ui,
            );
            st.btn_close = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                tr(st.lang, K::DlgOk),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_VW_CLOSE,
                st.font_ui,
            );
            attach_hover_button(st.btn_copy);
            attach_hover_button(st.btn_close);
            return 0;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ViewerState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;

        match msg {
            DM_GETDEFID => ((DC_HASDEFID & 0xFFFF) << 16) | (ID_VW_CLOSE as LRESULT),
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                let work = monitor_work_area(hwnd);
                let (mw, mh) = clamp_rect_to_work_area(sc(460, st.dpi), sc(320, st.dpi), work);
                mmi.ptMinTrackSize.x = mw;
                mmi.ptMinTrackSize.y = mh;
                0
            }
            WM_SIZE => {
                st.layout();
                0
            }
            WM_DPICHANGED_MSG => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 72 {
                    st.dpi = new_dpi;
                    let old_ui = st.font_ui;
                    let old_mono = st.font_mono;
                    st.font_ui = make_font_named(preferred_ui_font_name(), 9, FW_NORMAL, new_dpi);
                    st.font_mono = make_font("Consolas", 9, FW_NORMAL, new_dpi);
                    SendMessageW(st.edit, WM_SETFONT, st.font_mono as WPARAM, 1);
                    SendMessageW(st.btn_copy, WM_SETFONT, st.font_ui as WPARAM, 1);
                    SendMessageW(st.btn_close, WM_SETFONT, st.font_ui as WPARAM, 1);
                    DeleteObject(old_ui);
                    DeleteObject(old_mono);
                    let sr = &*(lparam as *const RECT);
                    SetWindowPos(
                        hwnd,
                        HWND_TOP,
                        sr.left,
                        sr.top,
                        sr.right - sr.left,
                        sr.bottom - sr.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    st.layout();
                }
                0
            }
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, st.theme.br_main);
                1
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                FillRect(hdc, &ps.rcPaint, st.theme.br_main);
                if st.edit_frame.right > st.edit_frame.left {
                    draw_rounded_frame(
                        hdc,
                        &st.edit_frame,
                        st.theme.bg_input,
                        st.theme.border,
                        1,
                        sc(6, st.dpi),
                    );
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                SetBkColor(wparam as HDC, st.theme.bg_input);
                SetTextColor(wparam as HDC, st.theme.fg_text);
                st.theme.br_input as LRESULT
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                draw_owner_button_with_bg(
                    dis,
                    &st.theme,
                    dis.CtlID == ID_VW_CLOSE as u32,
                    is_hwnd_hovered(dis.hwndItem),
                    st.theme.bg_main,
                    st.dpi,
                );
                1
            }
            WM_COMMAND => {
                match (wparam & 0xFFFF) as i32 {
                    ID_VW_COPY => {
                        let _ = copy_text_to_clipboard(hwnd, &st.body);
                    }
                    ID_VW_CLOSE | IDOK | IDCANCEL => {
                        st.done = true;
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                0
            }
            WM_CLOSE => {
                st.done = true;
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
