use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, FillRect, GetDC, GetTextExtentPoint32W, ReleaseDC, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, FF_MODERN, FW_NORMAL, HDC, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    ImageList_Destroy, DRAWITEMSTRUCT, HIMAGELIST, LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH,
    LVCOLUMNW, LVIF_STATE, LVIF_TEXT, LVIS_STATEIMAGEMASK, LVITEMW, LVM_DELETEALLITEMS,
    LVM_GETHEADER, LVM_GETITEMSTATE, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETCOLUMNWIDTH,
    LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVN_ITEMCHANGED,
    LVS_EX_CHECKBOXES, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_REPORT, LVS_SHAREIMAGELISTS,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR, NMLISTVIEW, NM_CUSTOMDRAW, NM_DBLCLK,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsDialogMessageW, LoadCursorW, MessageBoxW, MoveWindow, RegisterClassExW,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, TranslateMessage,
    BS_OWNERDRAW, CREATESTRUCTW, ES_AUTOHSCROLL, ES_LEFT, ES_PASSWORD, GWLP_USERDATA, GWLP_WNDPROC,
    HICON, HMENU, ICON_BIG, ICON_SMALL, IDCANCEL, IDC_ARROW, IDOK, IDYES, MB_ICONQUESTION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MSG, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_NOTIFY, WM_SETFONT,
    WM_SETICON, WNDCLASSEXW, WNDPROC, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::fs_ops::probe_path;
use crate::i18n::{tr, Lang, K};
use crate::theme::{
    apply_listview_theme, apply_window_dark_mode, draw_owner_button_with_bg,
    handle_header_customdraw, handle_listview_customdraw, CellTone, Theme,
};
use crate::win::{browse_file_with_filter, browse_folder, from_wide_buf, to_wide};

const ID_DLG_LIST: i32 = 501;
const ID_DLG_ALL: i32 = 502;
const ID_DLG_NONE: i32 = 503;
const ID_DLG_ADD_DIR: i32 = 504;
const ID_DLG_ADD_FILE: i32 = 505;
const ID_DLG_OK: i32 = 506;
const ID_DLG_CANCEL: i32 = 507;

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

pub struct ModalState {
    hwnd: HWND,
    lv: HWND,
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    chk_iml: HIMAGELIST,
    orig_lv_proc: WNDPROC,
    dpi: u32,
    rows: Vec<ChecklistRow>,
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

pub fn sc(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32 + 48) / 96
}

pub unsafe fn measure_text_width(hwnd: HWND, font: HFONT, text: &str) -> i32 {
    let hdc = GetDC(hwnd);
    if hdc.is_null() {
        return 0;
    }
    let old = if !font.is_null() {
        SelectObject(hdc, font)
    } else {
        std::ptr::null_mut()
    };
    let clean = text.replace("&&", "&");
    let wide: Vec<u16> = clean.encode_utf16().collect();
    let mut sz = SIZE { cx: 0, cy: 0 };
    if !wide.is_empty() {
        GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32, &mut sz);
    }
    if !old.is_null() {
        SelectObject(hdc, old);
    }
    ReleaseDC(hwnd, hdc);
    sz.cx
}

pub unsafe fn make_font(name: &str, pt: i32, weight: u32, dpi: u32) -> HFONT {
    let h = -((pt * dpi as i32) / 72);
    let name_w = to_wide(name);
    let pitch_family = if name.eq_ignore_ascii_case("Consolas") {
        DEFAULT_PITCH | FF_MODERN
    } else {
        DEFAULT_PITCH | FF_DONTCARE
    };
    CreateFontW(
        h,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        pitch_family as u32,
        name_w.as_ptr(),
    )
}

pub unsafe fn create_ctrl(
    parent: HWND,
    hinst: HINSTANCE,
    class: &str,
    text: &str,
    style: u32,
    id: i32,
    font: HFONT,
) -> HWND {
    let cls_w = to_wide(class);
    let txt_w = to_wide(text);
    let h = CreateWindowExW(
        0,
        cls_w.as_ptr(),
        txt_w.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
        0,
        0,
        10,
        10,
        parent,
        id as isize as HMENU,
        hinst,
        std::ptr::null(),
    );
    if !font.is_null() {
        SendMessageW(h, WM_SETFONT, font as WPARAM, 0);
    }
    h
}

pub unsafe fn init_listview_columns(lv: HWND, cols: &[(&str, i32)], dpi: u32) {
    let ex = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
    SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as WPARAM, ex as LPARAM);

    for (idx, (title, w)) in cols.iter().enumerate() {
        let title_w = to_wide(title);
        let col = LVCOLUMNW {
            mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
            fmt: LVCFMT_LEFT,
            cx: sc(*w, dpi),
            pszText: title_w.as_ptr() as *mut u16,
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
            LVM_INSERTCOLUMNW,
            idx as WPARAM,
            &col as *const _ as LPARAM,
        );
    }
}

pub unsafe fn lv_add_row(lv: HWND, row: usize, cols: &[&str], checked: bool) {
    let c0 = to_wide(cols[0]);
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: row as i32,
        iSubItem: 0,
        state: 0,
        stateMask: 0,
        pszText: c0.as_ptr() as *mut u16,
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
    let actual = SendMessageW(lv, LVM_INSERTITEMW, 0, &item as *const _ as LPARAM);
    if actual < 0 {
        return;
    }
    let idx = actual as usize;

    for (sub, text) in cols.iter().enumerate().skip(1) {
        let tw = to_wide(text);
        let sub_item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: idx as i32,
            iSubItem: sub as i32,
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
            idx as WPARAM,
            &sub_item as *const _ as LPARAM,
        );
    }

    lv_set_checked(lv, idx, checked);
}

pub unsafe fn lv_set_checked(lv: HWND, row: usize, checked: bool) {
    let state_val = if checked { 2u32 << 12 } else { 1u32 << 12 };
    let item = LVITEMW {
        mask: LVIF_STATE,
        iItem: row as i32,
        iSubItem: 0,
        state: state_val,
        stateMask: LVIS_STATEIMAGEMASK,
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
}

pub unsafe fn lv_is_checked(lv: HWND, row: usize) -> bool {
    let st = SendMessageW(
        lv,
        LVM_GETITEMSTATE,
        row as WPARAM,
        LVIS_STATEIMAGEMASK as LPARAM,
    ) as u32;
    ((st >> 12) & 0xF) == 2
}

pub unsafe fn get_window_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    from_wide_buf(&buf)
}

pub unsafe fn set_window_text(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
}

pub unsafe fn show_msg(hwnd: HWND, title: &str, text: &str, flags: u32) {
    let t = to_wide(title);
    let m = to_wide(text);
    MessageBoxW(hwnd, m.as_ptr(), t.as_ptr(), MB_OK | flags);
}

pub unsafe fn ask_yes_no(hwnd: HWND, title: &str, text: &str) -> bool {
    let t = to_wide(title);
    let m = to_wide(text);
    MessageBoxW(hwnd, m.as_ptr(), t.as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES
}

pub unsafe fn register_modal_class(hinst: HINSTANCE, icon_big: HICON, icon_small: HICON) {
    let cls = to_wide("RustRestoreModalClass");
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

    let pcls = to_wide("RustRestorePromptClass");
    let pwc = WNDCLASSEXW {
        lpfnWndProc: Some(prompt_wnd_proc),
        lpszClassName: pcls.as_ptr(),
        ..wc
    };
    RegisterClassExW(&pwc);
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn show_checklist_dialog(
    parent: HWND,
    hinst: HINSTANCE,
    icon_big: HICON,
    icon_small: HICON,
    dpi: u32,
    title: &str,
    cols: (&str, &str),
    rows: Vec<ChecklistRow>,
    allow_add_paths: bool,
    dark: bool,
    lang: Lang,
) -> Option<Vec<ChecklistRow>> {
    let cls = to_wide("RustRestoreModalClass");
    let title_w = to_wide(title);
    let font_ui = make_font("Segoe UI", 9, FW_NORMAL, dpi);

    let mut mstate = Box::new(ModalState {
        hwnd: std::ptr::null_mut(),
        lv: std::ptr::null_mut(),
        font_ui,
        theme: Theme::new(dark),
        lang,
        chk_iml: 0,
        orig_lv_proc: None,
        dpi,
        rows,
        accepted: false,
        done: false,
        suppress_lv: false,
        allow_add_paths,
        btn_all: std::ptr::null_mut(),
        btn_none: std::ptr::null_mut(),
        btn_add_dir: std::ptr::null_mut(),
        btn_add_file: std::ptr::null_mut(),
        btn_ok: std::ptr::null_mut(),
        btn_cancel: std::ptr::null_mut(),
    });

    let w = sc(720, dpi);
    let h = sc(500, dpi);
    let mut prc: RECT = std::mem::zeroed();
    GetWindowRect(parent, &mut prc);
    let x = prc.left + ((prc.right - prc.left - w) / 2);
    let y = prc.top + ((prc.bottom - prc.top - h) / 2);

    let hwnd = CreateWindowExW(
        0,
        cls.as_ptr(),
        title_w.as_ptr(),
        WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_CLIPCHILDREN,
        x.max(10),
        y.max(10),
        w,
        h,
        parent,
        std::ptr::null_mut(),
        hinst,
        (&mut *mstate as *mut ModalState) as *const _,
    );
    if hwnd.is_null() {
        DeleteObject(font_ui);
        return None;
    }

    SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_big as LPARAM);
    SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_small as LPARAM);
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
        apply_listview_theme(mstate.lv, &mstate.theme, dpi, &mut iml);
        mstate.chk_iml = iml;
    }

    init_listview_columns(mstate.lv, &[(cols.0, 470), (cols.1, 185)], dpi);
    mstate.populate_rows();
    mstate.layout();

    EnableWindow(parent, 0);
    let mut msg: MSG = std::mem::zeroed();
    while !mstate.done && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    EnableWindow(parent, 1);
    SetForegroundWindow(parent);
    if mstate.chk_iml != 0 {
        ImageList_Destroy(mstate.chk_iml);
    }
    DeleteObject(font_ui);

    if mstate.accepted {
        Some(mstate.rows.clone())
    } else {
        None
    }
}

impl ModalState {
    unsafe fn populate_rows(&mut self) {
        self.suppress_lv = true;
        SendMessageW(self.lv, LVM_DELETEALLITEMS, 0, 0);
        for (i, r) in self.rows.iter().enumerate() {
            lv_add_row(self.lv, i, &[&r.col1, &r.col2], r.checked);
        }
        self.suppress_lv = false;
    }

    unsafe fn set_all_checked(&mut self, checked: bool) {
        self.suppress_lv = true;
        for i in 0..self.rows.len() {
            self.rows[i].checked = checked;
            lv_set_checked(self.lv, i, checked);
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
            self.populate_rows();
        }
    }

    unsafe fn btn_fit_w(&self, ctl: HWND, min_px: i32) -> i32 {
        let txt = get_window_text(ctl);
        let tw = measure_text_width(ctl, self.font_ui, &txt);
        (tw + sc(22, self.dpi)).max(sc(min_px, self.dpi))
    }

    unsafe fn layout(&self) {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let d = self.dpi;
        let pad = sc(10, d);
        let btn_h = sc(28, d);
        let gap = sc(6, d);

        let mut x = pad;
        for (btn, min_w) in [(self.btn_all, 92), (self.btn_none, 104)] {
            let bw = self.btn_fit_w(btn, min_w);
            MoveWindow(btn, x, pad, bw, btn_h, 1);
            x += bw + gap;
        }
        if self.allow_add_paths {
            let w_dir = self.btn_fit_w(self.btn_add_dir, 126);
            MoveWindow(self.btn_add_dir, x, pad, w_dir, btn_h, 1);
            x += w_dir + gap;
            let w_file = self.btn_fit_w(self.btn_add_file, 114);
            MoveWindow(self.btn_add_file, x, pad, w_file, btn_h, 1);
        }

        let lv_y = pad + btn_h + sc(8, d);
        let lv_w = w - pad * 2;
        let lv_h = (h - lv_y - btn_h - pad * 2).max(120);
        MoveWindow(self.lv, pad, lv_y, lv_w, lv_h, 1);
        let c1_w = sc(170, d);
        let c0_w = (lv_w - c1_w - sc(24, d)).max(sc(220, d));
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

pub unsafe extern "system" fn modal_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
        return 0;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ModalState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let mstate = &mut *ptr;

    match msg {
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
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            draw_owner_button_with_bg(
                dis,
                &mstate.theme,
                dis.CtlID == ID_DLG_OK as u32,
                mstate.theme.bg_main,
                mstate.dpi,
            );
            1
        }
        WM_COMMAND => {
            match (wparam & 0xFFFF) as i32 {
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
                        let idx = nmlv.iItem as usize;
                        if idx < mstate.rows.len() {
                            mstate.rows[idx].checked = ((nmlv.uNewState >> 12) & 0xF) == 2;
                        }
                    }
                } else if hdr.code == NM_DBLCLK {
                    let nmlv = &*(lparam as *const NMLISTVIEW);
                    let idx = nmlv.iItem;
                    if idx >= 0 && (idx as usize) < mstate.rows.len() {
                        let v = !lv_is_checked(mstate.lv, idx as usize);
                        lv_set_checked(mstate.lv, idx as usize, v);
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

unsafe extern "system" fn modal_lv_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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

const ID_PM_EDIT1: i32 = 601;
const ID_PM_EDIT2: i32 = 602;
const ID_PM_OK: i32 = 603;
const ID_PM_CANCEL: i32 = 604;

struct PromptState {
    font_ui: HFONT,
    theme: Theme,
    lang: Lang,
    dpi: u32,
    message: String,
    initial: String,
    password_mode: bool,
    confirm_mode: bool,
    edit1: HWND,
    edit2: HWND,
    result: Option<String>,
    done: bool,
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn prompt_password_dialog(
    parent: HWND,
    hinst: HINSTANCE,
    icon_big: HICON,
    icon_small: HICON,
    dpi: u32,
    title: &str,
    message: &str,
    confirm: bool,
    dark: bool,
    lang: Lang,
) -> Option<String> {
    show_prompt_dialog(
        parent, hinst, icon_big, icon_small, dpi, title, message, "", true, confirm, dark, lang,
    )
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn prompt_text_dialog(
    parent: HWND,
    hinst: HINSTANCE,
    icon_big: HICON,
    icon_small: HICON,
    dpi: u32,
    title: &str,
    message: &str,
    initial: &str,
    dark: bool,
    lang: Lang,
) -> Option<String> {
    show_prompt_dialog(
        parent, hinst, icon_big, icon_small, dpi, title, message, initial, false, false, dark, lang,
    )
}

#[allow(clippy::too_many_arguments)]
unsafe fn show_prompt_dialog(
    parent: HWND,
    hinst: HINSTANCE,
    icon_big: HICON,
    icon_small: HICON,
    dpi: u32,
    title: &str,
    message: &str,
    initial: &str,
    password_mode: bool,
    confirm_mode: bool,
    dark: bool,
    lang: Lang,
) -> Option<String> {
    let cls = to_wide("RustRestorePromptClass");
    let title_w = to_wide(title);
    let font_ui = make_font("Segoe UI", 9, FW_NORMAL, dpi);

    let mut pstate = Box::new(PromptState {
        font_ui,
        theme: Theme::new(dark),
        lang,
        dpi,
        message: message.to_string(),
        initial: initial.to_string(),
        password_mode,
        confirm_mode,
        edit1: std::ptr::null_mut(),
        edit2: std::ptr::null_mut(),
        result: None,
        done: false,
    });

    let w = sc(480, dpi);
    let h = sc(if confirm_mode { 235 } else { 185 }, dpi);
    let mut prc: RECT = std::mem::zeroed();
    GetWindowRect(parent, &mut prc);
    let x = prc.left + ((prc.right - prc.left - w) / 2);
    let y = prc.top + ((prc.bottom - prc.top - h) / 2);

    let hwnd = CreateWindowExW(
        0,
        cls.as_ptr(),
        title_w.as_ptr(),
        WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_CLIPCHILDREN,
        x.max(10),
        y.max(10),
        w,
        h,
        parent,
        std::ptr::null_mut(),
        hinst,
        (&mut *pstate as *mut PromptState) as *const _,
    );
    if hwnd.is_null() {
        DeleteObject(font_ui);
        return None;
    }

    SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_big as LPARAM);
    SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_small as LPARAM);
    apply_window_dark_mode(hwnd, &pstate.theme);
    SetFocus(pstate.edit1);

    EnableWindow(parent, 0);
    let mut msg: MSG = std::mem::zeroed();
    while !pstate.done && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(hwnd, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EnableWindow(parent, 1);
    SetForegroundWindow(parent);
    DeleteObject(font_ui);
    pstate.result
}

unsafe extern "system" fn prompt_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
        let y_e1 = pad + sc(42, d);
        st.edit1 = create_ctrl(
            hwnd,
            cs.hInstance,
            "EDIT",
            &st.initial,
            edit_st,
            ID_PM_EDIT1,
            st.font_ui,
        );
        MoveWindow(st.edit1, pad, y_e1, inner_w, sc(26, d), 1);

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
            MoveWindow(lbl2, pad, y_e1 + sc(34, d), inner_w, sc(18, d), 1);
            st.edit2 = create_ctrl(
                hwnd,
                cs.hInstance,
                "EDIT",
                "",
                edit_st,
                ID_PM_EDIT2,
                st.font_ui,
            );
            MoveWindow(st.edit2, pad, y_e1 + sc(54, d), inner_w, sc(26, d), 1);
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
        WM_ERASEBKGND => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(wparam as HDC, &rc, st.theme.br_main);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            SetBkMode(wparam as HDC, TRANSPARENT as i32);
            SetTextColor(wparam as HDC, st.theme.fg_text);
            st.theme.br_main as LRESULT
        }
        WM_CTLCOLOREDIT => {
            SetBkColor(wparam as HDC, st.theme.bg_input);
            SetTextColor(wparam as HDC, st.theme.fg_text);
            st.theme.br_input as LRESULT
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            draw_owner_button_with_bg(
                dis,
                &st.theme,
                dis.CtlID == ID_PM_OK as u32,
                st.theme.bg_main,
                st.dpi,
            );
            1
        }
        WM_COMMAND => {
            match (wparam & 0xFFFF) as i32 {
                ID_PM_OK | IDOK => {
                    let v1 = get_window_text(st.edit1);
                    if st.password_mode && v1.is_empty() {
                        show_msg(
                            hwnd,
                            tr(st.lang, K::TitlePwRequired),
                            tr(st.lang, K::MsgEnterPw),
                            MB_ICONWARNING,
                        );
                        return 0;
                    }
                    if st.confirm_mode {
                        let v2 = get_window_text(st.edit2);
                        if v1 != v2 {
                            show_msg(
                                hwnd,
                                tr(st.lang, K::TitlePwMismatch),
                                tr(st.lang, K::MsgPwMismatch),
                                MB_ICONWARNING,
                            );
                            return 0;
                        }
                    }
                    st.result = Some(v1);
                    st.done = true;
                    DestroyWindow(hwnd);
                }
                ID_PM_CANCEL | IDCANCEL => {
                    st.result = None;
                    st.done = true;
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            st.result = None;
            st.done = true;
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
