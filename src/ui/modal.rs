//! Native Win32 modal dialogs: resizable searchable checklist, password/text prompt, and text report viewer.

use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, FillRect, InvalidateRect, SetBkColor, SetBkMode, SetTextColor, FW_NORMAL, HDC,
    HFONT, TRANSPARENT,
};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    ImageList_Destroy, DRAWITEMSTRUCT, HIMAGELIST, LVIF_STATE, LVIS_STATEIMAGEMASK,
    LVM_DELETEALLITEMS, LVM_GETHEADER, LVM_SETCOLUMNWIDTH, LVN_ITEMCHANGED, LVS_REPORT,
    LVS_SHAREIMAGELISTS, LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR, NMLISTVIEW, NM_CUSTOMDRAW,
    NM_DBLCLK,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetWindowLongPtrW, GetWindowRect, IsDialogMessageW, IsWindow, LoadCursorW,
    MoveWindow, PeekMessageW, RegisterClassExW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, TranslateMessage, BS_OWNERDRAW, CREATESTRUCTW, EN_CHANGE,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_PASSWORD, ES_READONLY, GWLP_USERDATA,
    GWLP_WNDPROC, HICON, HWND_TOP, ICON_BIG, ICON_SMALL, IDCANCEL, IDC_ARROW, IDOK, MB_ICONWARNING,
    MINMAXINFO, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOZORDER, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_NOTIFY, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSEXW, WNDPROC, WS_BORDER,
    WS_CAPTION, WS_CLIPCHILDREN, WS_MAXIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
    WS_VSCROLL,
};

use crate::cng::zeroize_string;
use crate::fs_ops::probe_path;
use crate::i18n::{tr, Lang, K};
use crate::theme::{
    apply_listview_theme, apply_window_dark_mode, draw_owner_button_with_bg,
    draw_owner_checkbox_with_bg, handle_header_customdraw, handle_listview_customdraw, CellTone,
    Theme,
};
use crate::win::{browse_file_with_filter, browse_folder, to_wide};

use super::win32::{
    attach_hover_button, clamp_rect_to_work_area, copy_text_to_clipboard, create_ctrl,
    get_window_text, init_listview_columns, is_hwnd_hovered, lv_add_row, lv_is_checked,
    lv_set_checked, make_font, measure_text_width, monitor_work_area, sc, set_cue_banner,
    set_edit_margins, set_window_text, show_msg, DC_HASDEFID, DM_GETDEFID, EM_SETLIMITTEXT,
    EM_SETPASSWORDCHAR, WM_DPICHANGED_MSG,
};

const ID_DLG_LIST: i32 = 501;
const ID_DLG_ALL: i32 = 502;
const ID_DLG_NONE: i32 = 503;
const ID_DLG_ADD_DIR: i32 = 504;
const ID_DLG_ADD_FILE: i32 = 505;
const ID_DLG_OK: i32 = 506;
const ID_DLG_CANCEL: i32 = 507;
const ID_DLG_SEARCH: i32 = 508;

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
}

impl ChecklistRow {
    pub fn new(col1: impl Into<String>, col2: impl Into<String>, checked: bool) -> Self {
        Self {
            col1: col1.into(),
            col2: col2.into(),
            checked,
        }
    }
}

pub struct ChecklistDialogOpts<'a> {
    pub chrome: DialogChrome,
    pub title: &'a str,
    pub cols: (&'a str, &'a str),
    pub rows: Vec<ChecklistRow>,
    pub allow_add_paths: bool,
}

pub struct PromptDialogOpts<'a> {
    pub chrome: DialogChrome,
    pub title: &'a str,
    pub message: &'a str,
    pub initial: &'a str,
    pub password_mode: bool,
    pub confirm_mode: bool,
}

struct ModalState {
    hwnd: HWND,
    lv: HWND,
    edit_search: HWND,
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    chk_iml: HIMAGELIST,
    orig_lv_proc: WNDPROC,
    dpi: u32,
    rows: Vec<ChecklistRow>,
    visible_indices: Vec<usize>,
    accepted: bool,
    done: bool,
    suppress_lv: bool,
    allow_add_paths: bool,
    btn_all: HWND,
    btn_none: HWND,
    btn_add_dir: HWND,
    btn_add_file: HWND,
    btn_ok: HWND,
    btn_cancel: HWND,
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
        let font_ui = make_font("Segoe UI", 9, FW_NORMAL, chrome.dpi);
        let visible_indices: Vec<usize> = (0..opts.rows.len()).collect();
        let mut mstate = Box::new(ModalState {
            hwnd: std::ptr::null_mut(),
            lv: std::ptr::null_mut(),
            edit_search: std::ptr::null_mut(),
            font_ui,
            theme: Theme::new(chrome.dark),
            lang: chrome.lang,
            chk_iml: 0,
            orig_lv_proc: None,
            dpi: chrome.dpi,
            rows: opts.rows,
            visible_indices,
            accepted: false,
            done: false,
            suppress_lv: false,
            allow_add_paths: opts.allow_add_paths,
            btn_all: std::ptr::null_mut(),
            btn_none: std::ptr::null_mut(),
            btn_add_dir: std::ptr::null_mut(),
            btn_add_file: std::ptr::null_mut(),
            btn_ok: std::ptr::null_mut(),
            btn_cancel: std::ptr::null_mut(),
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
        {
            let mut iml = mstate.chk_iml;
            apply_listview_theme(mstate.lv, &mstate.theme, chrome.dpi, &mut iml);
            mstate.chk_iml = iml;
        }

        init_listview_columns(
            mstate.lv,
            &[(opts.cols.0, 490), (opts.cols.1, 195)],
            chrome.dpi,
        );
        mstate.populate_rows();
        mstate.layout();

        EnableWindow(chrome.parent, 0);
        let mut msg: MSG = std::mem::zeroed();
        while !mstate.done
            && IsWindow(hwnd) != 0
            && PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
            || (!mstate.done
                && IsWindow(hwnd) != 0
                && windows_sys::Win32::UI::WindowsAndMessaging::GetMessageW(
                    &mut msg,
                    std::ptr::null_mut(),
                    0,
                    0,
                ) > 0)
        {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        EnableWindow(chrome.parent, 1);
        SetForegroundWindow(chrome.parent);
        if mstate.chk_iml != 0 {
            ImageList_Destroy(mstate.chk_iml);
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
    unsafe fn populate_rows(&mut self) {
        // SAFETY: `self.lv` and `self.edit_search` are valid controls created during `WM_CREATE`.
        unsafe {
            let query = get_window_text(self.edit_search)
                .trim()
                .to_ascii_lowercase();
            self.suppress_lv = true;
            SendMessageW(self.lv, LVM_DELETEALLITEMS, 0, 0);
            self.visible_indices.clear();
            for (idx, r) in self.rows.iter().enumerate() {
                if !query.is_empty()
                    && !r.col1.to_ascii_lowercase().contains(&query)
                    && !r.col2.to_ascii_lowercase().contains(&query)
                {
                    continue;
                }
                let lv_row = self.visible_indices.len();
                self.visible_indices.push(idx);
                lv_add_row(self.lv, lv_row, &[&r.col1, &r.col2], r.checked);
            }
            self.suppress_lv = false;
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
    }

    unsafe fn add_custom_path(&mut self, path: PathBuf, probe_limit: usize) {
        let ps = path.to_string_lossy().to_string();
        if !self.rows.iter().any(|r| r.col1.eq_ignore_ascii_case(&ps)) {
            let badge = probe_path(&path, &[], probe_limit).format_badge_lang(self.lang);
            self.rows.push(ChecklistRow {
                col1: ps,
                col2: badge,
                checked: true,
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

    unsafe fn layout(&self) {
        // SAFETY: Repositions modal controls proportionally inside client bounds of `self.hwnd`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let d = self.dpi;
            let pad = sc(10, d);
            let btn_h = sc(28, d);
            let gap = sc(6, d);

            let mut x = pad;
            for (btn, min_w) in [(self.btn_all, 88), (self.btn_none, 98)] {
                let bw = self.btn_fit_w(btn, min_w);
                MoveWindow(btn, x, pad, bw, btn_h, 1);
                x += bw + gap;
            }
            if self.allow_add_paths {
                let w_dir = self.btn_fit_w(self.btn_add_dir, 118);
                MoveWindow(self.btn_add_dir, x, pad, w_dir, btn_h, 1);
                x += w_dir + gap;
                let w_file = self.btn_fit_w(self.btn_add_file, 108);
                MoveWindow(self.btn_add_file, x, pad, w_file, btn_h, 1);
                x += w_file + gap;
            }

            let search_w = (w - pad - x).max(sc(140, d));
            if w - pad - x >= sc(140, d) {
                MoveWindow(
                    self.edit_search,
                    x,
                    pad + sc(2, d),
                    search_w,
                    btn_h - sc(4, d),
                    1,
                );
                let lv_y = pad + btn_h + sc(8, d);
                let lv_w = (w - pad * 2).max(160);
                let lv_h = (h - lv_y - btn_h - pad * 2).max(120);
                MoveWindow(self.lv, pad, lv_y, lv_w, lv_h, 1);
                let c1_w = sc(175, d);
                let c0_w = (lv_w - c1_w - sc(26, d)).max(sc(180, d));
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 0, c0_w as LPARAM);
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 1, c1_w as LPARAM);
                let y_bot = lv_y + lv_h + pad;
                let ok_w = self
                    .btn_fit_w(self.btn_ok, 96)
                    .max(self.btn_fit_w(self.btn_cancel, 96));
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
                MoveWindow(
                    self.edit_search,
                    pad,
                    y2,
                    (w - pad * 2).max(120),
                    sc(24, d),
                    1,
                );
                let lv_y = y2 + sc(24, d) + sc(8, d);
                let lv_w = (w - pad * 2).max(160);
                let lv_h = (h - lv_y - btn_h - pad * 2).max(120);
                MoveWindow(self.lv, pad, lv_y, lv_w, lv_h, 1);
                let c1_w = sc(175, d);
                let c0_w = (lv_w - c1_w - sc(26, d)).max(sc(180, d));
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 0, c0_w as LPARAM);
                SendMessageW(self.lv, LVM_SETCOLUMNWIDTH, 1, c1_w as LPARAM);
                let y_bot = lv_y + lv_h + pad;
                let ok_w = self
                    .btn_fit_w(self.btn_ok, 96)
                    .max(self.btn_fit_w(self.btn_cancel, 96));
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
            }
            mstate.edit_search = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                "",
                WS_BORDER | WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32,
                ID_DLG_SEARCH,
                mstate.font_ui,
            );
            set_edit_margins(mstate.edit_search, mstate.dpi);
            set_cue_banner(mstate.edit_search, tr(lang, K::SearchCue));

            mstate.lv = create_ctrl(
                hwnd,
                cs.hInstance,
                "SysListView32",
                "",
                WS_BORDER
                    | WS_TABSTOP
                    | LVS_REPORT
                    | LVS_SHOWSELALWAYS
                    | LVS_SINGLESEL
                    | LVS_SHAREIMAGELISTS,
                ID_DLG_LIST,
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
                tr(lang, K::DlgCancel),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_DLG_CANCEL,
                mstate.font_ui,
            );
            for b in [
                mstate.btn_all,
                mstate.btn_none,
                mstate.btn_add_dir,
                mstate.btn_add_file,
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
                    mstate.font_ui = make_font("Segoe UI", 9, FW_NORMAL, new_dpi);
                    for ctl in [
                        mstate.btn_all,
                        mstate.btn_none,
                        mstate.btn_add_dir,
                        mstate.btn_add_file,
                        mstate.edit_search,
                        mstate.lv,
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
                    let mut iml = mstate.chk_iml;
                    apply_listview_theme(mstate.lv, &mstate.theme, new_dpi, &mut iml);
                    mstate.chk_iml = iml;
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
                draw_owner_button_with_bg(
                    dis,
                    &mstate.theme,
                    dis.CtlID == ID_DLG_OK as u32,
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
                    ID_DLG_ADD_DIR => {
                        if let Some(p) =
                            browse_folder(hwnd as isize, tr(mstate.lang, K::DlgSelectAddFolder))
                        {
                            mstate.add_custom_path(p, 500);
                        }
                    }
                    ID_DLG_ADD_FILE => {
                        if let Some(p) = browse_file_with_filter(
                            hwnd as isize,
                            tr(mstate.lang, K::DlgSelectAddFile),
                            tr(mstate.lang, K::FileFilterAll),
                        ) {
                            mstate.add_custom_path(p, 10);
                        }
                    }
                    ID_DLG_OK => {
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
                    return handle_listview_customdraw(mstate.lv, lparam, &mstate.theme, |_| {
                        (CellTone::Text, CellTone::Muted)
                    });
                }
                if hdr.idFrom == ID_DLG_LIST as usize && !mstate.suppress_lv {
                    if hdr.code == LVN_ITEMCHANGED {
                        let nmlv = &*(lparam as *const NMLISTVIEW);
                        if (nmlv.uChanged & LVIF_STATE) != 0
                            && ((nmlv.uNewState ^ nmlv.uOldState) & LVIS_STATEIMAGEMASK) != 0
                        {
                            let lv_row = nmlv.iItem as usize;
                            if let Some(&real_idx) = mstate.visible_indices.get(lv_row) {
                                mstate.rows[real_idx].checked = ((nmlv.uNewState >> 12) & 0xF) == 2;
                            }
                        }
                    } else if hdr.code == NM_DBLCLK {
                        let nmlv = &*(lparam as *const NMLISTVIEW);
                        let lv_row = nmlv.iItem;
                        if lv_row >= 0 && (lv_row as usize) < mstate.visible_indices.len() {
                            let v = !lv_is_checked(mstate.lv, lv_row as usize);
                            lv_set_checked(mstate.lv, lv_row as usize, v);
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
    // SAFETY: Forwards subclassed ListView header `NM_CUSTOMDRAW` and delegates remaining messages.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ModalState;
        if !ptr.is_null() {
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

struct PromptState {
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    dpi: u32,
    message: String,
    initial: String,
    password_mode: bool,
    confirm_mode: bool,
    show_pw: bool,
    edit1: HWND,
    edit2: HWND,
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
        })
    }
}

unsafe fn show_prompt_dialog(opts: PromptDialogOpts<'_>) -> Option<String> {
    let chrome = opts.chrome;
    let cls = to_wide("RustRestorePromptClass");
    let title_w = to_wide(opts.title);

    // SAFETY: Standard synchronous Win32 modal prompt dialog with password masking, Enter key `DM_GETDEFID`, and zeroization.
    unsafe {
        let font_ui = make_font("Segoe UI", 9, FW_NORMAL, chrome.dpi);
        let mut pstate = Box::new(PromptState {
            font_ui,
            theme: Theme::new(chrome.dark),
            lang: chrome.lang,
            dpi: chrome.dpi,
            message: opts.message.to_string(),
            initial: opts.initial.to_string(),
            password_mode: opts.password_mode,
            confirm_mode: opts.confirm_mode,
            show_pw: false,
            edit1: std::ptr::null_mut(),
            edit2: std::ptr::null_mut(),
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

        EnableWindow(chrome.parent, 0);
        let mut msg: MSG = std::mem::zeroed();
        while !pstate.done
            && IsWindow(hwnd) != 0
            && windows_sys::Win32::UI::WindowsAndMessaging::GetMessageW(
                &mut msg,
                std::ptr::null_mut(),
                0,
                0,
            ) > 0
        {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(chrome.parent, 1);
        SetForegroundWindow(chrome.parent);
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

            let d = st.dpi;
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let cw = rc.right - rc.left;
            let ch = rc.bottom - rc.top;
            let pad = sc(14, d);
            let inner_w = cw - pad * 2;

            let lbl = create_ctrl(
                hwnd,
                cs.hInstance,
                "STATIC",
                &st.message,
                SS_LEFT | SS_NOPREFIX,
                0,
                st.font_ui,
            );
            MoveWindow(lbl, pad, pad, inner_w, sc(36, d), 1);

            let mut edit_st = WS_BORDER | WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32;
            if st.password_mode {
                edit_st |= ES_PASSWORD as u32;
            }
            let y_e1 = pad + sc(40, d);
            st.edit1 = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                &st.initial,
                edit_st,
                ID_PM_EDIT1,
                st.font_ui,
            );
            set_edit_margins(st.edit1, d);
            MoveWindow(st.edit1, pad, y_e1, inner_w, sc(26, d), 1);

            let mut y_after = y_e1 + sc(32, d);
            if st.confirm_mode {
                let lbl2 = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "STATIC",
                    tr(st.lang, K::PromptConfirmPw),
                    SS_LEFT | SS_NOPREFIX,
                    0,
                    st.font_ui,
                );
                MoveWindow(lbl2, pad, y_after, inner_w, sc(18, d), 1);
                st.edit2 = create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "EDIT",
                    "",
                    edit_st,
                    ID_PM_EDIT2,
                    st.font_ui,
                );
                set_edit_margins(st.edit2, d);
                MoveWindow(st.edit2, pad, y_after + sc(20, d), inner_w, sc(26, d), 1);
                y_after += sc(52, d);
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
                let chk_w = if st.confirm_mode {
                    inner_w / 2
                } else {
                    inner_w
                };
                MoveWindow(st.chk_show, pad, y_after, chk_w, sc(22, d), 1);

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
                    MoveWindow(
                        st.lbl_strength,
                        pad + chk_w + sc(8, d),
                        y_after + sc(2, d),
                        inner_w - chk_w - sc(8, d),
                        sc(20, d),
                        1,
                    );
                }
            }

            let btn_h = sc(28, d);
            let y_btn = ch - pad - btn_h;
            let cancel_txt = tr(st.lang, K::DlgCancel);
            let ok_txt = tr(st.lang, K::DlgOk);
            let cancel = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                cancel_txt,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_PM_CANCEL,
                st.font_ui,
            );
            let ok = create_ctrl(
                hwnd,
                cs.hInstance,
                "BUTTON",
                ok_txt,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_PM_OK,
                st.font_ui,
            );
            attach_hover_button(cancel);
            attach_hover_button(ok);
            let btn_w = sc(88, d)
                .max(measure_text_width(cancel, st.font_ui, cancel_txt) + sc(22, d))
                .max(measure_text_width(ok, st.font_ui, ok_txt) + sc(22, d));
            MoveWindow(cancel, cw - pad - btn_w, y_btn, btn_w, btn_h, 1);
            MoveWindow(ok, cw - pad - btn_w * 2 - sc(8, d), y_btn, btn_w, btn_h, 1);
            return 0;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PromptState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;

        match msg {
            DM_GETDEFID => ((DC_HASDEFID & 0xFFFF) << 16) | (ID_PM_OK as LRESULT),
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, st.theme.br_main);
                1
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
                        SetFocus(st.edit1);
                    }
                    ID_PM_OK | IDOK => {
                        let mut v1 = get_window_text(st.edit1);
                        if st.password_mode && v1.is_empty() {
                            zeroize_string(&mut v1);
                            show_msg(
                                hwnd,
                                tr(st.lang, K::TitlePwRequired),
                                tr(st.lang, K::MsgEnterPw),
                                MB_ICONWARNING,
                            );
                            SetFocus(st.edit1);
                            return 0;
                        }
                        if st.confirm_mode {
                            let mut v2 = get_window_text(st.edit2);
                            let mismatch = v1 != v2;
                            zeroize_string(&mut v2);
                            if mismatch {
                                zeroize_string(&mut v1);
                                show_msg(
                                    hwnd,
                                    tr(st.lang, K::TitlePwMismatch),
                                    tr(st.lang, K::MsgPwMismatch),
                                    MB_ICONWARNING,
                                );
                                SetFocus(st.edit2);
                                return 0;
                            }
                        }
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
        let font_ui = make_font("Segoe UI", 9, FW_NORMAL, chrome.dpi);
        let font_mono = make_font("Consolas", 9, FW_NORMAL, chrome.dpi);
        let mut st = Box::new(ViewerState {
            hwnd: std::ptr::null_mut(),
            edit: std::ptr::null_mut(),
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

        EnableWindow(chrome.parent, 0);
        let mut msg: MSG = std::mem::zeroed();
        while !st.done
            && IsWindow(hwnd) != 0
            && windows_sys::Win32::UI::WindowsAndMessaging::GetMessageW(
                &mut msg,
                std::ptr::null_mut(),
                0,
                0,
            ) > 0
        {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(chrome.parent, 1);
        SetForegroundWindow(chrome.parent);
        DeleteObject(st.font_ui);
        DeleteObject(st.font_mono);
    }
}

impl ViewerState {
    unsafe fn layout(&self) {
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
            MoveWindow(self.edit, pad, pad, (w - pad * 2).max(160), eh, 1);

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
                WS_BORDER
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | (ES_LEFT | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                ID_VW_EDIT,
                st.font_mono,
            );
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
                    st.font_ui = make_font("Segoe UI", 9, FW_NORMAL, new_dpi);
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
