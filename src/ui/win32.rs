//! Shared Win32 control, ListView, DPI/monitor, clipboard, and hover helpers.

use std::ffi::c_void;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{
    GlobalFree, BOOL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, MonitorFromWindow,
    ReleaseDC, ScreenToClient, SelectObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FF_MODERN, HFONT, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    EM_SETMARGINS, LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVHITTESTINFO,
    LVIF_STATE, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVIS_STATEIMAGEMASK, LVITEMW,
    LVM_GETITEMSTATE, LVM_GETITEMTEXTW, LVM_GETNEXTITEM, LVM_HITTEST, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETCOLUMNW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE,
    LVM_SETITEMTEXTW, LVNI_SELECTED, LVS_EX_CHECKBOXES, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT,
    TCIF_TEXT, TCITEMW, TCM_SETITEMW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, CallWindowProcW, CreateWindowExW, DefWindowProcW, DeferWindowPos,
    DispatchMessageW, EndDeferWindowPos, GetMessageW, GetParent, GetPropW, GetWindowTextLengthW,
    GetWindowTextW, IsDialogMessageW, IsWindow, LoadImageW, MoveWindow, RemovePropW, SendMessageW,
    SetForegroundWindow, SetPropW, SetWindowLongPtrW, SetWindowTextW, TranslateMessage,
    CB_ADDSTRING, CB_RESETCONTENT, CB_SETCURSEL, EC_LEFTMARGIN, EC_RIGHTMARGIN, GWLP_WNDPROC,
    HICON, HMENU, IMAGE_ICON, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNORMAL, WM_MOUSEMOVE,
    WM_NCDESTROY, WM_SETFONT, WM_SETREDRAW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_CONTROLPARENT, WS_VISIBLE,
};

use crate::win::{from_wide_buf, to_wide};

pub use crate::theme::sc;

pub const EM_SETCUEBANNER: u32 = 0x1501;
pub const EM_SETPASSWORDCHAR: u32 = 0x00CC;
pub const EM_SETLIMITTEXT: u32 = 0x00C5;
pub const DM_GETDEFID: u32 = 0x0400;
pub const DC_HASDEFID: LRESULT = 0x534B;
pub const WM_DPICHANGED_MSG: u32 = 0x02E0;
pub const TCM_SETITEMSIZE: u32 = 4905;
pub const TCM_SETPADDING: u32 = 4907;
const CF_UNICODETEXT_FMT: u32 = 13;

struct DeferMove {
    hwnd: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Batched atomic control repositioning via `BeginDeferWindowPos` / `EndDeferWindowPos` (zero resize flicker),
/// grouped per parent HWND because Win32 requires all handles in an `HDWP` to share the same parent.
pub struct DeferLayout {
    moves: Vec<DeferMove>,
}

impl DeferLayout {
    pub unsafe fn new(capacity: i32) -> Self {
        Self {
            moves: Vec::with_capacity(capacity.max(1) as usize),
        }
    }

    pub unsafe fn place(&mut self, hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
        if hwnd.is_null() {
            return;
        }
        self.moves.push(DeferMove { hwnd, x, y, w, h });
    }

    pub unsafe fn commit(self) {
        if self.moves.is_empty() {
            return;
        }
        // SAFETY: Groups live child handles by `GetParent(hwnd)` so each `HDWP` batch contains siblings only,
        // and falls back to `MoveWindow` if `BeginDeferWindowPos`, `DeferWindowPos`, or `EndDeferWindowPos` fails.
        unsafe {
            let mut groups: Vec<(HWND, Vec<DeferMove>)> = Vec::new();
            for mv in self.moves {
                let parent = GetParent(mv.hwnd);
                if let Some((_, list)) = groups.iter_mut().find(|(p, _)| *p == parent) {
                    list.push(mv);
                } else {
                    groups.push((parent, vec![mv]));
                }
            }
            for (_parent, batch) in groups {
                let mut hdwp = BeginDeferWindowPos(batch.len() as i32);
                if !hdwp.is_null() {
                    for mv in &batch {
                        hdwp = DeferWindowPos(
                            hdwp,
                            mv.hwnd,
                            std::ptr::null_mut(),
                            mv.x,
                            mv.y,
                            mv.w,
                            mv.h,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        if hdwp.is_null() {
                            break;
                        }
                    }
                }
                if hdwp.is_null() || EndDeferWindowPos(hdwp) == 0 {
                    for mv in &batch {
                        MoveWindow(mv.hwnd, mv.x, mv.y, mv.w, mv.h, 1);
                    }
                }
            }
        }
    }
}

/// Relaunch the current executable elevated via Windows UAC (`runas`). Returns true if ShellExecute succeeded.
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb = to_wide("runas");
    let file = to_wide(&exe.to_string_lossy());
    // SAFETY: Standard UAC elevation launch of current binary with `SW_SHOWNORMAL`.
    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
    };
    res > 32
}

pub fn clamp_rect_to_work_area(desired_w: i32, desired_h: i32, work: RECT) -> (i32, i32) {
    let work_w = (work.right - work.left).max(480);
    let work_h = (work.bottom - work.top).max(360);
    let w = desired_w.min((work_w - 24).max(320));
    let h = desired_h.min((work_h - 24).max(240));
    (w.max(320), h.max(240))
}

pub unsafe fn monitor_work_area(hwnd: HWND) -> RECT {
    // SAFETY: `MONITORINFO` `cbSize` is initialized before calling `GetMonitorInfoW`; falls back to primary screen size.
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            return mi.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    }
}

pub unsafe fn load_app_icon(hinst: HINSTANCE, size: i32) -> HICON {
    let id = std::ptr::without_provenance::<u16>(1);
    // SAFETY: Resource ID `1` is embedded as `IDI_ICON` via `build.rs`.
    unsafe { LoadImageW(hinst, id, IMAGE_ICON, size, size, 0) as HICON }
}

pub unsafe fn set_enabled(h: HWND, en: bool) {
    // SAFETY: `h` is a live child/dialog HWND owned by this thread.
    unsafe {
        EnableWindow(h, i32::from(en));
    }
}

pub unsafe fn add_combo_items(cb: HWND, items: &[&str], selected: usize) {
    // SAFETY: `cb` is a valid ComboBox control handle; strings are NUL-terminated UTF-16.
    unsafe {
        SendMessageW(cb, CB_RESETCONTENT, 0, 0);
        for item in items {
            let w = to_wide(item);
            SendMessageW(cb, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
        }
        SendMessageW(cb, CB_SETCURSEL, selected as WPARAM, 0);
    }
}

pub unsafe fn create_tab_page(parent: HWND, hinst: HINSTANCE, visible: bool) -> HWND {
    let cls = to_wide("RustRestoreTabPage");
    let vis = if visible { WS_VISIBLE } else { 0 };
    // SAFETY: `"RustRestoreTabPage"` is registered before creating tab pages.
    unsafe {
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
}

pub unsafe fn measure_text_width(hwnd: HWND, font: HFONT, text: &str) -> i32 {
    // SAFETY: Acquires client DC for `hwnd`, restores previous font, and always calls `ReleaseDC`.
    unsafe {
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
}

pub unsafe fn make_font_named(name: &str, pt: i32, weight: u32, dpi: u32) -> HFONT {
    // SAFETY: Delegates to `make_font` with valid font family name.
    unsafe { make_font(name, pt, weight, dpi) }
}

pub unsafe fn make_font(name: &str, pt: i32, weight: u32, dpi: u32) -> HFONT {
    let h = -((pt * dpi as i32) / 72);
    let name_w = to_wide(name);
    let pitch_family = if name.eq_ignore_ascii_case("Consolas") {
        DEFAULT_PITCH | FF_MODERN
    } else {
        DEFAULT_PITCH | FF_DONTCARE
    };
    // SAFETY: Valid NUL-terminated font family name; caller destroys returned `HFONT` via `DeleteObject`.
    unsafe {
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
    // SAFETY: Creates a child Win32 control inside live window `parent` and assigns `font`.
    unsafe {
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
        if !font.is_null() && !h.is_null() {
            SendMessageW(h, WM_SETFONT, font as WPARAM, 0);
        }
        h
    }
}

pub unsafe fn get_window_text(hwnd: HWND) -> String {
    // SAFETY: Queries exact character count via `GetWindowTextLengthW` and reads UTF-16 into `buf`.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide_buf(&buf)
    }
}

pub unsafe fn set_window_text(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    // SAFETY: `w` is NUL-terminated UTF-16 and valid for `SetWindowTextW`.
    unsafe {
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

pub unsafe fn set_cue_banner(edit: HWND, cue: &str) {
    let w = to_wide(cue);
    // SAFETY: `EM_SETCUEBANNER` (`wParam = 1` keeps banner until typed) expects NUL-terminated UTF-16 `lParam`.
    unsafe {
        SendMessageW(edit, EM_SETCUEBANNER, 1, w.as_ptr() as LPARAM);
    }
}

pub unsafe fn set_edit_margins(ed: HWND, dpi: u32) {
    let px = sc(6, dpi) as usize;
    // SAFETY: Sends `EM_SETMARGINS` to a valid `EDIT` control handle.
    unsafe {
        SendMessageW(
            ed,
            EM_SETMARGINS,
            (EC_LEFTMARGIN | EC_RIGHTMARGIN) as WPARAM,
            ((px << 16) | px) as LPARAM,
        );
    }
}

pub unsafe fn show_msg(chrome: super::modal::DialogChrome, title: &str, text: &str, flags: u32) {
    // SAFETY: Caller passes valid `DialogChrome` on GUI thread.
    unsafe {
        super::fluent_dlg::show_fluent_msg(chrome, title, text, flags);
    }
}

pub unsafe fn ask_yes_no(chrome: super::modal::DialogChrome, title: &str, text: &str) -> bool {
    // SAFETY: Caller passes valid `DialogChrome` on GUI thread.
    unsafe { super::fluent_dlg::ask_fluent_yes_no(chrome, title, text) }
}

pub unsafe fn init_listview_columns(lv: HWND, cols: &[(&str, i32)], dpi: u32) {
    let ex = LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
    // SAFETY: `lv` is a valid `SysListView32` control handle; column strings are valid for the send call.
    unsafe {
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
    // SAFETY: `lv` is a live `SysListView32` handle; text buffers outlive synchronous `SendMessageW`.
    unsafe {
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
}

/// Set ListView state image index directly (`1` = unchecked, `2` = checked, `3` = partial `[-]`).
pub unsafe fn lv_set_check_state(lv: HWND, row: usize, state_1_based: u32) {
    let state_val = (state_1_based & 0xF) << 12;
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
    // SAFETY: `lv` is a live `SysListView32` handle with state imagelist attached.
    unsafe {
        SendMessageW(
            lv,
            LVM_SETITEMSTATE,
            row as WPARAM,
            &item as *const _ as LPARAM,
        );
    }
}

pub unsafe fn lv_set_checked(lv: HWND, row: usize, checked: bool) {
    // SAFETY: Delegates to `lv_set_check_state` with valid state image index 1 or 2.
    unsafe {
        lv_set_check_state(lv, row, if checked { 2 } else { 1 });
    }
}

pub unsafe fn lv_is_checked(lv: HWND, row: usize) -> bool {
    // SAFETY: Queries `LVIS_STATEIMAGEMASK` bits for `row` in live `lv`.
    let st = unsafe {
        SendMessageW(
            lv,
            LVM_GETITEMSTATE,
            row as WPARAM,
            LVIS_STATEIMAGEMASK as LPARAM,
        ) as u32
    };
    ((st >> 12) & 0xF) == 2
}

pub unsafe fn lv_selected_row(lv: HWND) -> Option<usize> {
    // SAFETY: Queries focused/selected item index on live `lv`.
    let idx = unsafe { SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM) };
    if idx >= 0 {
        Some(idx as usize)
    } else {
        None
    }
}

pub unsafe fn lv_hit_row(lv: HWND, screen_pt: POINT) -> Option<usize> {
    // SAFETY: Converts `screen_pt` into client coordinates of live `lv` and hit-tests row index.
    unsafe {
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
}

pub unsafe fn lv_set_cell_text(lv: HWND, row: usize, sub: i32, text: &str) {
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
    // SAFETY: `tw` lives through the synchronous `SendMessageW`.
    unsafe {
        SendMessageW(
            lv,
            LVM_SETITEMTEXTW,
            row as WPARAM,
            &item as *const _ as LPARAM,
        );
    }
}

pub unsafe fn lv_select_row(lv: HWND, row: usize) {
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
    // SAFETY: `lv` is a live `SysListView32` handle.
    unsafe {
        SendMessageW(
            lv,
            LVM_SETITEMSTATE,
            row as WPARAM,
            &item as *const _ as LPARAM,
        );
    }
}

pub unsafe fn lv_get_cell_text(lv: HWND, row: i32, sub_item: i32) -> String {
    let mut buf = [0u16; 260];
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
    // SAFETY: `buf` matches `cchTextMax` for synchronous `LVM_GETITEMTEXTW`.
    unsafe {
        SendMessageW(
            lv,
            LVM_GETITEMTEXTW,
            row as WPARAM,
            &item as *const _ as LPARAM,
        );
    }
    from_wide_buf(&buf)
}

pub unsafe fn lv_set_column_titles(lv: HWND, titles: &[&str]) {
    // SAFETY: Updates column headers for `titles` on live `lv`.
    unsafe {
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
}

pub unsafe fn tab_set_titles(tab: HWND, titles: &[&str]) {
    // SAFETY: Updates tab labels on live `SysTabControl32` `tab`.
    unsafe {
        for (idx, title) in titles.iter().enumerate() {
            let lw = to_wide(title);
            let mut tci: TCITEMW = std::mem::zeroed();
            tci.mask = TCIF_TEXT;
            tci.pszText = lw.as_ptr() as *mut u16;
            SendMessageW(tab, TCM_SETITEMW, idx as WPARAM, &tci as *const _ as LPARAM);
        }
    }
}

pub unsafe fn with_listview_redraw_paused(lv: HWND, f: impl FnOnce()) {
    // SAFETY: Pairs `WM_SETREDRAW(0)` and `WM_SETREDRAW(1)` cleanly around batch item updates.
    unsafe {
        SendMessageW(lv, WM_SETREDRAW, 0, 0);
        f();
        SendMessageW(lv, WM_SETREDRAW, 1, 0);
        InvalidateRect(lv, std::ptr::null(), 1);
    }
}

/// Copy plain UTF-8 text as UTF-16 (`CF_UNICODETEXT`) onto the Windows clipboard.
pub unsafe fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> bool {
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: Allocates moveable `GlobalAlloc` block, writes UTF-16 slice while locked, transfers ownership to clipboard on success.
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        let ok = !SetClipboardData(CF_UNICODETEXT_FMT, hmem).is_null();
        if !ok {
            let _ = GlobalFree(hmem);
        }
        CloseClipboard();
        ok
    }
}

/// Show native Save File dialog (used for Save Log...).
/// Check whether client coordinates `pt` lie within `rc`.
pub fn pt_in_rect(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom
}

/// Run a synchronous Win32 modal dialog message loop and restore `parent` focus afterward.
pub unsafe fn run_modal_message_loop(
    parent: HWND,
    hwnd: HWND,
    mut keep_running: impl FnMut() -> bool,
) {
    // SAFETY: Caller supplies valid modal `hwnd` and optional owner `parent` on GUI thread.
    unsafe {
        if !parent.is_null() {
            EnableWindow(parent, 0);
        }
        let mut msg: MSG = std::mem::zeroed();
        while keep_running()
            && IsWindow(hwnd) != 0
            && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0
        {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !parent.is_null() {
            EnableWindow(parent, 1);
            SetForegroundWindow(parent);
        }
    }
}

unsafe fn run_file_dialog(
    owner: HWND,
    title: &str,
    filter_wide: &mut [u16],
    default_name: Option<&str>,
    default_ext: Option<&str>,
    save: bool,
) -> Option<PathBuf> {
    let title_w = to_wide(title);
    let def_ext_w = default_ext.map(to_wide);
    let mut file_buf = vec![0u16; 1024];
    if let Some(name) = default_name {
        for (i, ch) in name.encode_utf16().take(1020).enumerate() {
            file_buf[i] = ch;
        }
    }
    // SAFETY: Standard Win32 `OPENFILENAMEW` dialog owned by `owner`.
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter_wide.as_mut_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title_w.as_ptr();
        if let Some(ref ext) = def_ext_w {
            ofn.lpstrDefExt = ext.as_ptr();
        }
        ofn.Flags = OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            };
        let ok = if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        };
        if ok != 0 {
            let p = from_wide_buf(&file_buf);
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

pub unsafe fn save_text_file_dialog(
    owner: HWND,
    title: &str,
    default_name: &str,
) -> Option<PathBuf> {
    let mut filter_w: Vec<u16> = "Log Files (*.log;*.txt)\0*.log;*.txt\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    // SAFETY: Caller supplies valid owner HWND on GUI thread.
    unsafe {
        run_file_dialog(
            owner,
            title,
            &mut filter_w,
            Some(default_name),
            Some("log"),
            true,
        )
    }
}

/// Show native Save File dialog for `.rrprofile.json` exports.
pub unsafe fn save_json_file_dialog(
    owner: HWND,
    title: &str,
    filter_label: &str,
    default_name: &str,
) -> Option<PathBuf> {
    let filter_str = format!("{filter_label}\0*.rrprofile.json;*.json\0All Files (*.*)\0*.*\0");
    let mut filter_w = to_wide(&filter_str);
    // SAFETY: Caller supplies valid owner HWND on GUI thread.
    unsafe {
        run_file_dialog(
            owner,
            title,
            &mut filter_w,
            Some(default_name),
            Some("rrprofile.json"),
            true,
        )
    }
}

/// Show native Open File dialog filtered to `.rrprofile.json` profiles.
pub unsafe fn open_profile_file_dialog(
    owner: HWND,
    title: &str,
    filter_label: &str,
) -> Option<PathBuf> {
    let filter_str = format!("{filter_label}\0*.rrprofile.json;*.json\0All Files (*.*)\0*.*\0");
    let mut filter_w = to_wide(&filter_str);
    // SAFETY: Caller supplies valid owner HWND on GUI thread.
    unsafe { run_file_dialog(owner, title, &mut filter_w, None, None, false) }
}

pub unsafe fn enable_drag_drop(hwnd: HWND, enable: bool) {
    // SAFETY: Registers/unregisters shell `WM_DROPFILES` acceptance on live top-level window `hwnd`.
    unsafe {
        DragAcceptFiles(hwnd, BOOL::from(enable));
    }
}

pub unsafe fn extract_drop_paths(hdrop: HDROP) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut buf = [0u16; 1024];
    // SAFETY: Queries all paths from shell `HDROP` and frees `hdrop` cleanly via `DragFinish`.
    unsafe {
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
        for i in 0..count {
            if DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32) > 0 {
                paths.push(PathBuf::from(from_wide_buf(&buf)));
            }
        }
        DragFinish(hdrop);
    }
    paths
}

pub unsafe fn lv_hittest_client_row(lv: HWND, x: i32, y: i32) -> Option<i32> {
    if lv.is_null() {
        return None;
    }
    let mut hti: LVHITTESTINFO = LVHITTESTINFO {
        pt: POINT { x, y },
        flags: 0,
        iItem: -1,
        iSubItem: 0,
        iGroup: 0,
    };
    // SAFETY: Caller provides a live `SysListView32` handle.
    unsafe {
        SendMessageW(lv, LVM_HITTEST, 0, &mut hti as *mut _ as LPARAM);
    }
    (hti.iItem >= 0).then_some(hti.iItem)
}

pub unsafe fn track_mouse_leave(hwnd: HWND) {
    // SAFETY: Registers a one-shot `WM_MOUSELEAVE` notification on live `hwnd`.
    unsafe {
        let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
        tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
        tme.dwFlags = TME_LEAVE;
        tme.hwndTrack = hwnd;
        TrackMouseEvent(&mut tme);
    }
}

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const PROP_ORIG_PROC: &str = "RR_OrigBtnProc";
const PROP_BTN_HOT: &str = "RR_BtnHot";

/// Attach smooth `WM_MOUSEMOVE` / `WM_MOUSELEAVE` hover state tracking to an owner-drawn button.
pub unsafe fn attach_hover_button(btn: HWND) {
    if btn.is_null() {
        return;
    }
    let prop_orig = to_wide(PROP_ORIG_PROC);
    // SAFETY: Avoids double-subclassing; original WNDPROC is stored in window property and removed on `WM_NCDESTROY`.
    unsafe {
        if !GetPropW(btn, prop_orig.as_ptr()).is_null() {
            return;
        }
        let orig = SetWindowLongPtrW(
            btn,
            GWLP_WNDPROC,
            hover_btn_subclass_proc as *const () as usize as isize,
        );
        SetPropW(btn, prop_orig.as_ptr(), orig as *mut c_void);
    }
}

pub unsafe fn is_hwnd_hovered(btn: HWND) -> bool {
    let prop_hot = to_wide(PROP_BTN_HOT);
    // SAFETY: Reads boolean-encoded HANDLE stored by `hover_btn_subclass_proc`.
    unsafe { !GetPropW(btn, prop_hot.as_ptr()).is_null() }
}

unsafe extern "system" fn hover_btn_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prop_orig = to_wide(PROP_ORIG_PROC);
    let prop_hot = to_wide(PROP_BTN_HOT);
    // SAFETY: Restores state on `WM_NCDESTROY` and forwards to stored original `WNDPROC`.
    unsafe {
        let orig_ptr = GetPropW(hwnd, prop_orig.as_ptr()) as isize;
        let orig: WNDPROC = std::mem::transmute(orig_ptr);

        match msg {
            WM_MOUSEMOVE => {
                if GetPropW(hwnd, prop_hot.as_ptr()).is_null() {
                    SetPropW(hwnd, prop_hot.as_ptr(), std::ptr::dangling_mut::<c_void>());
                    let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
                    tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                    tme.dwFlags = TME_LEAVE;
                    tme.hwndTrack = hwnd;
                    TrackMouseEvent(&mut tme);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            WM_MOUSELEAVE_MSG => {
                if !GetPropW(hwnd, prop_hot.as_ptr()).is_null() {
                    SetPropW(hwnd, prop_hot.as_ptr(), std::ptr::null_mut());
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, prop_hot.as_ptr());
                RemovePropW(hwnd, prop_orig.as_ptr());
            }
            _ => {}
        }

        if orig.is_some() {
            CallWindowProcW(orig, hwnd, msg, wparam, lparam)
        } else {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}
