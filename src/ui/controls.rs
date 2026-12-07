//! Custom-painted Fluent Win32 controls: rounded input frames, search glyphs, owner-drawn comboboxes, and pill progress bars.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, EnumFontFamiliesExW, FillRect, GetDC,
    InvalidateRect, LineTo, MoveToEx, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    FONTENUMPROCW, HDC, HFONT, LOGFONTW, PAINTSTRUCT, PS_SOLID, SRCCOPY, TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETSEL, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED, PBM_GETPOS,
    PBM_GETRANGE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetClientRect, GetPropW, RemovePropW, SendMessageW, SetPropW,
    SetWindowLongPtrW, CB_GETCURSEL, CB_GETDROPPEDSTATE, CB_GETLBTEXT, CB_GETLBTEXTLEN,
    GWLP_WNDPROC, WM_CHAR, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_PAINT, WM_SETFOCUS, WNDPROC,
};

use crate::theme::{draw_rounded_frame, sc, Theme};
use crate::win::{from_wide_buf, to_wide};

use super::state::AppState;

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const PROP_EDIT_ORIG: &str = "RR_EditOrigProc";
const PROP_EDIT_HOST: &str = "RR_EditHost";
const PROP_EDIT_HOT: &str = "RR_EditHot";

const PROP_CB_ORIG: &str = "RR_ComboOrigProc";
const PROP_CB_APP: &str = "RR_ComboAppPtr";
const PROP_CB_HOT: &str = "RR_ComboHot";

const PROP_PB_ORIG: &str = "RR_PbOrigProc";
const PROP_PB_APP: &str = "RR_PbAppPtr";

pub struct InputFrame {
    pub edit: HWND,
    pub rect: RECT,
    pub is_search: bool,
}

unsafe extern "system" fn font_enum_cb(
    _lpelfe: *const LOGFONTW,
    _lpntme: *const TEXTMETRICW,
    _font_type: u32,
    lparam: LPARAM,
) -> i32 {
    if lparam != 0 {
        // SAFETY: `lparam` points to stack-allocated `bool` passed to `EnumFontFamiliesExW`.
        unsafe {
            *(lparam as *mut bool) = true;
        }
    }
    0
}

/// Prefer Windows 11 `"Segoe UI Variable Text"` when installed, otherwise fall back to `"Segoe UI"`.
pub fn preferred_ui_font_name() -> &'static str {
    static FONT_NAME: OnceLock<&'static str> = OnceLock::new();
    FONT_NAME.get_or_init(|| {
        let mut found = false;
        let target = "Segoe UI Variable Text";
        // SAFETY: Enumerates system font families for exact name into stack `found` bool and always calls `ReleaseDC`.
        unsafe {
            let hdc = GetDC(std::ptr::null_mut());
            if !hdc.is_null() {
                let mut lf: LOGFONTW = std::mem::zeroed();
                lf.lfCharSet = DEFAULT_CHARSET;
                for (i, ch) in target.encode_utf16().take(31).enumerate() {
                    lf.lfFaceName[i] = ch;
                }
                let cb: FONTENUMPROCW = Some(font_enum_cb);
                EnumFontFamiliesExW(hdc, &lf, cb, (&mut found as *mut bool) as LPARAM, 0);
                ReleaseDC(std::ptr::null_mut(), hdc);
            }
        }
        if found {
            target
        } else {
            "Segoe UI"
        }
    })
}

/// Paint a crisp magnifying glass glyph inside `rc`.
pub unsafe fn draw_search_glyph(hdc: HDC, rc: &RECT, color: u32, dpi: u32) {
    let sz = sc(10, dpi).max(8);
    let r = (sz * 7) / 10;
    let cx = rc.left + sc(10, dpi);
    let cy = rc.top + ((rc.bottom - rc.top - sz) / 2);
    // SAFETY: Caller supplies valid `HDC`; GDI pen/brush restored and deleted cleanly.
    unsafe {
        let pen = CreatePen(PS_SOLID, sc(1, dpi).max(1), color);
        let old_p = SelectObject(hdc, pen);
        let null_br = windows_sys::Win32::Graphics::Gdi::GetStockObject(
            windows_sys::Win32::Graphics::Gdi::NULL_BRUSH,
        );
        let old_b = SelectObject(hdc, null_br);
        Ellipse(hdc, cx, cy, cx + r, cy + r);
        let mut pt: POINT = std::mem::zeroed();
        MoveToEx(hdc, cx + r - 1, cy + r - 1, &mut pt);
        LineTo(hdc, cx + sz, cy + sz);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(pen);
    }
}

/// Paint a sleek downward chevron `v` inside `rc`.
pub unsafe fn draw_chevron_down(hdc: HDC, rc: &RECT, color: u32, dpi: u32) {
    let half_w = sc(4, dpi).max(3);
    let half_h = sc(2, dpi).max(2);
    let cx = (rc.left + rc.right) / 2;
    let cy = (rc.top + rc.bottom) / 2;
    // SAFETY: Caller supplies valid `HDC`; GDI pen restored and deleted cleanly.
    unsafe {
        let pen = CreatePen(PS_SOLID, sc(1, dpi).max(1), color);
        let old_p = SelectObject(hdc, pen);
        let mut pt: POINT = std::mem::zeroed();
        MoveToEx(hdc, cx - half_w, cy - half_h, &mut pt);
        LineTo(hdc, cx, cy + half_h);
        LineTo(hdc, cx + half_w + 1, cy - half_h - 1);
        SelectObject(hdc, old_p);
        DeleteObject(pen);
    }
}

/// Paint rounded Fluent borders around borderless `EDIT` controls on their parent canvas.
pub unsafe fn paint_input_frames(hdc: HDC, frames: &[InputFrame], theme: &Theme, dpi: u32) {
    // SAFETY: Queries current focus/hover state of live child HWNDs and draws rounded frames into `hdc`.
    unsafe {
        let focused_hwnd = GetFocus();
        let prop_hot = to_wide(PROP_EDIT_HOT);
        let rad = sc(6, dpi);
        for f in frames {
            if f.edit.is_null() || f.rect.right <= f.rect.left || f.rect.bottom <= f.rect.top {
                continue;
            }
            let focused = focused_hwnd == f.edit;
            let hovered = !GetPropW(f.edit, prop_hot.as_ptr()).is_null();
            let bdr_col = if focused {
                theme.border_focus
            } else if hovered {
                theme.fg_muted
            } else {
                theme.border
            };
            let bdr_w = if focused { sc(2, dpi).max(2) } else { 1 };
            draw_rounded_frame(hdc, &f.rect, theme.bg_input, bdr_col, bdr_w, rad);
            if f.is_search {
                let icon_col = if focused {
                    theme.fg_accent
                } else {
                    theme.fg_muted
                };
                draw_search_glyph(hdc, &f.rect, icon_col, dpi);
            }
        }
    }
}

/// Subclass an `EDIT` control to support `Ctrl+A` select-all and trigger parent rounded-frame repaints on focus/hover.
pub unsafe fn attach_fluent_edit(edit: HWND, frame_host: HWND) {
    if edit.is_null() || frame_host.is_null() {
        return;
    }
    let prop_orig = to_wide(PROP_EDIT_ORIG);
    let prop_host = to_wide(PROP_EDIT_HOST);
    // SAFETY: Guards against double-subclassing and stores original proc + host HWND in window properties.
    unsafe {
        if !GetPropW(edit, prop_orig.as_ptr()).is_null() {
            return;
        }
        let orig = SetWindowLongPtrW(
            edit,
            GWLP_WNDPROC,
            fluent_edit_proc as *const () as usize as isize,
        );
        SetPropW(edit, prop_orig.as_ptr(), orig as *mut c_void);
        SetPropW(edit, prop_host.as_ptr(), frame_host);
    }
}

unsafe extern "system" fn fluent_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prop_orig = to_wide(PROP_EDIT_ORIG);
    let prop_host = to_wide(PROP_EDIT_HOST);
    let prop_hot = to_wide(PROP_EDIT_HOT);
    // SAFETY: Restores state on `WM_NCDESTROY` and forwards to stored original `WNDPROC`.
    unsafe {
        let orig_ptr = GetPropW(hwnd, prop_orig.as_ptr()) as isize;
        let orig: WNDPROC = std::mem::transmute(orig_ptr);
        let host = GetPropW(hwnd, prop_host.as_ptr()) as HWND;

        match msg {
            WM_KEYDOWN if wparam == 0x41 => {
                if (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0 {
                    SendMessageW(hwnd, EM_SETSEL, 0, -1);
                    return 0;
                }
            }
            WM_CHAR if wparam == 1 => {
                return 0;
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                if !host.is_null() {
                    InvalidateRect(host, std::ptr::null(), 0);
                }
            }
            WM_MOUSEMOVE => {
                if GetPropW(hwnd, prop_hot.as_ptr()).is_null() {
                    SetPropW(hwnd, prop_hot.as_ptr(), std::ptr::dangling_mut::<c_void>());
                    let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
                    tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                    tme.dwFlags = TME_LEAVE;
                    tme.hwndTrack = hwnd;
                    TrackMouseEvent(&mut tme);
                    if !host.is_null() {
                        InvalidateRect(host, std::ptr::null(), 0);
                    }
                }
            }
            WM_MOUSELEAVE_MSG => {
                if !GetPropW(hwnd, prop_hot.as_ptr()).is_null() {
                    SetPropW(hwnd, prop_hot.as_ptr(), std::ptr::null_mut());
                    if !host.is_null() {
                        InvalidateRect(host, std::ptr::null(), 0);
                    }
                }
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, prop_hot.as_ptr());
                RemovePropW(hwnd, prop_host.as_ptr());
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

/// Subclass an owner-drawn `COMBOBOX` (`CBS_OWNERDRAWFIXED`) to paint Fluent rounded closed state.
pub unsafe fn attach_fluent_combo(combo: HWND, app_ptr: isize) {
    if combo.is_null() {
        return;
    }
    let prop_orig = to_wide(PROP_CB_ORIG);
    let prop_app = to_wide(PROP_CB_APP);
    // SAFETY: Prevents duplicate subclassing and cleans properties on `WM_NCDESTROY`.
    unsafe {
        if !GetPropW(combo, prop_orig.as_ptr()).is_null() {
            return;
        }
        let orig = SetWindowLongPtrW(
            combo,
            GWLP_WNDPROC,
            fluent_combo_proc as *const () as usize as isize,
        );
        SetPropW(combo, prop_orig.as_ptr(), orig as *mut c_void);
        SetPropW(combo, prop_app.as_ptr(), app_ptr as *mut c_void);
    }
}

unsafe fn combo_item_text(combo: HWND, idx: i32) -> String {
    if idx < 0 {
        return String::new();
    }
    // SAFETY: Queries exact item text length via `CB_GETLBTEXTLEN` before reading into UTF-16 buffer.
    unsafe {
        let len = SendMessageW(combo, CB_GETLBTEXTLEN, idx as WPARAM, 0);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 2];
        SendMessageW(
            combo,
            CB_GETLBTEXT,
            idx as WPARAM,
            buf.as_mut_ptr() as LPARAM,
        );
        from_wide_buf(&buf)
    }
}

unsafe extern "system" fn fluent_combo_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prop_orig = to_wide(PROP_CB_ORIG);
    let prop_app = to_wide(PROP_CB_APP);
    let prop_hot = to_wide(PROP_CB_HOT);
    // SAFETY: Reads `AppState` on the main GUI thread while live and forwards all non-paint messages.
    unsafe {
        let orig_ptr = GetPropW(hwnd, prop_orig.as_ptr()) as isize;
        let orig: WNDPROC = std::mem::transmute(orig_ptr);
        let app_ptr = GetPropW(hwnd, prop_app.as_ptr()) as *const AppState;

        match msg {
            WM_ERASEBKGND => return 1,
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
            WM_SETFOCUS | WM_KILLFOCUS => {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            WM_PAINT if !app_ptr.is_null() => {
                let state = &*app_ptr;
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let screen_dc = BeginPaint(hwnd, &mut ps);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let w = (rc.right - rc.left).max(0);
                let h = (rc.bottom - rc.top).max(0);
                if w > 0 && h > 0 {
                    let mdc = CreateCompatibleDC(screen_dc);
                    let mbm = CreateCompatibleBitmap(screen_dc, w, h);
                    let (old_bm, hdc) = if !mdc.is_null() && !mbm.is_null() {
                        (SelectObject(mdc, mbm), mdc)
                    } else {
                        if !mbm.is_null() {
                            DeleteObject(mbm);
                        }
                        if !mdc.is_null() {
                            DeleteDC(mdc);
                        }
                        (std::ptr::null_mut(), screen_dc)
                    };

                    let outer_bg = if windows_sys::Win32::UI::WindowsAndMessaging::GetParent(hwnd)
                        == state.hwnd
                    {
                        state.theme.bg_main
                    } else {
                        state.theme.bg_surface
                    };
                    let outer_br = CreateSolidBrush(outer_bg);
                    FillRect(hdc, &rc, outer_br);
                    DeleteObject(outer_br);

                    let enabled = IsWindowEnabled(hwnd) != 0;
                    let focused = GetFocus() == hwnd;
                    let dropped = SendMessageW(hwnd, CB_GETDROPPEDSTATE, 0, 0) != 0;
                    let hovered = !GetPropW(hwnd, prop_hot.as_ptr()).is_null();

                    let fill = if !enabled {
                        state.theme.bg_surface
                    } else if hovered || dropped {
                        state.theme.bg_elevated
                    } else {
                        state.theme.bg_input
                    };
                    let bdr_col = if focused || dropped {
                        state.theme.border_focus
                    } else if hovered {
                        state.theme.fg_muted
                    } else {
                        state.theme.border
                    };
                    let bdr_w = if focused || dropped {
                        sc(2, state.dpi).max(2)
                    } else {
                        1
                    };
                    draw_rounded_frame(hdc, &rc, fill, bdr_col, bdr_w, sc(6, state.dpi));

                    let idx = SendMessageW(hwnd, CB_GETCURSEL, 0, 0) as i32;
                    let txt = combo_item_text(hwnd, idx);
                    let wide = to_wide(&txt);
                    let old_f = if !state.font_ui.is_null() {
                        SelectObject(hdc, state.font_ui)
                    } else {
                        std::ptr::null_mut()
                    };
                    SetBkMode(hdc, TRANSPARENT as i32);
                    SetTextColor(
                        hdc,
                        if enabled {
                            state.theme.fg_text
                        } else {
                            state.theme.fg_disabled
                        },
                    );
                    let chev_w = sc(24, state.dpi);
                    let mut trc = RECT {
                        left: rc.left + sc(10, state.dpi),
                        top: rc.top,
                        right: (rc.right - chev_w).max(rc.left + sc(12, state.dpi)),
                        bottom: rc.bottom,
                    };
                    DrawTextW(
                        hdc,
                        wide.as_ptr(),
                        -1,
                        &mut trc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    if !old_f.is_null() {
                        SelectObject(hdc, old_f);
                    }

                    let chev_rc = RECT {
                        left: (rc.right - chev_w).max(rc.left),
                        top: rc.top,
                        right: rc.right - sc(4, state.dpi),
                        bottom: rc.bottom,
                    };
                    draw_chevron_down(
                        hdc,
                        &chev_rc,
                        if enabled {
                            state.theme.fg_muted
                        } else {
                            state.theme.fg_disabled
                        },
                        state.dpi,
                    );

                    if hdc == mdc {
                        BitBlt(screen_dc, 0, 0, w, h, mdc, 0, 0, SRCCOPY);
                        SelectObject(mdc, old_bm);
                        DeleteObject(mbm);
                        DeleteDC(mdc);
                    }
                }
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, prop_hot.as_ptr());
                RemovePropW(hwnd, prop_app.as_ptr());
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

/// Set DPI-scaled item height for `CBS_OWNERDRAWFIXED` ComboBox items on `WM_MEASUREITEM`.
pub fn measure_fluent_combo_item(mis: &mut MEASUREITEMSTRUCT, dpi: u32) {
    mis.itemHeight = sc(24, dpi).max(20) as u32;
}

/// Draw dropdown list items for an owner-drawn Fluent `COMBOBOX` in `WM_DRAWITEM`.
pub unsafe fn draw_fluent_combo_item(dis: &DRAWITEMSTRUCT, theme: &Theme, font: HFONT, dpi: u32) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let selected = (dis.itemState & ODS_SELECTED) != 0;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;

    let bg = if selected {
        theme.bg_row_sel
    } else {
        theme.bg_surface
    };
    let fg = if disabled {
        theme.fg_disabled
    } else {
        theme.fg_text
    };

    // SAFETY: Draws ComboLBox item inside `dis.hDC` and cleans up created GDI brush/font selection.
    unsafe {
        let br = CreateSolidBrush(bg);
        FillRect(hdc, &rc, br);
        DeleteObject(br);

        if dis.itemID != u32::MAX {
            let txt = combo_item_text(dis.hwndItem, dis.itemID as i32);
            let wide = to_wide(&txt);
            let old_f = if !font.is_null() {
                SelectObject(hdc, font)
            } else {
                std::ptr::null_mut()
            };
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, fg);
            let mut trc = RECT {
                left: rc.left + sc(10, dpi),
                top: rc.top,
                right: (rc.right - sc(8, dpi)).max(rc.left),
                bottom: rc.bottom,
            };
            DrawTextW(
                hdc,
                wide.as_ptr(),
                -1,
                &mut trc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if !old_f.is_null() {
                SelectObject(hdc, old_f);
            }
        }
    }
}

/// Subclass `msctls_progress32` to render a smooth rounded Fluent pill progress bar.
pub unsafe fn attach_fluent_progress(pb: HWND, app_ptr: isize) {
    if pb.is_null() {
        return;
    }
    let prop_orig = to_wide(PROP_PB_ORIG);
    let prop_app = to_wide(PROP_PB_APP);
    // SAFETY: Prevents double-subclassing and stores original proc + `AppState` pointer.
    unsafe {
        if !GetPropW(pb, prop_orig.as_ptr()).is_null() {
            return;
        }
        let orig = SetWindowLongPtrW(
            pb,
            GWLP_WNDPROC,
            fluent_progress_proc as *const () as usize as isize,
        );
        SetPropW(pb, prop_orig.as_ptr(), orig as *mut c_void);
        SetPropW(pb, prop_app.as_ptr(), app_ptr as *mut c_void);
    }
}

unsafe extern "system" fn fluent_progress_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prop_orig = to_wide(PROP_PB_ORIG);
    let prop_app = to_wide(PROP_PB_APP);
    // SAFETY: Double-buffers rounded pill progress track & fill on GUI thread.
    unsafe {
        let orig_ptr = GetPropW(hwnd, prop_orig.as_ptr()) as isize;
        let orig: WNDPROC = std::mem::transmute(orig_ptr);
        let app_ptr = GetPropW(hwnd, prop_app.as_ptr()) as *const AppState;

        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT if !app_ptr.is_null() => {
                let state = &*app_ptr;
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let screen_dc = BeginPaint(hwnd, &mut ps);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let w = (rc.right - rc.left).max(0);
                let h = (rc.bottom - rc.top).max(0);
                if w > 0 && h > 0 {
                    let mdc = CreateCompatibleDC(screen_dc);
                    let mbm = CreateCompatibleBitmap(screen_dc, w, h);
                    let (old_bm, hdc) = if !mdc.is_null() && !mbm.is_null() {
                        (SelectObject(mdc, mbm), mdc)
                    } else {
                        if !mbm.is_null() {
                            DeleteObject(mbm);
                        }
                        if !mdc.is_null() {
                            DeleteDC(mdc);
                        }
                        (std::ptr::null_mut(), screen_dc)
                    };

                    FillRect(hdc, &rc, state.theme.br_main);
                    let track_h = sc(8, state.dpi).clamp(6, h);
                    let ty = (h - track_h) / 2;
                    let track_rc = RECT {
                        left: 0,
                        top: ty,
                        right: w,
                        bottom: ty + track_h,
                    };
                    draw_rounded_frame(
                        hdc,
                        &track_rc,
                        state.theme.bg_elevated,
                        state.theme.border,
                        1,
                        track_h,
                    );

                    let pos = SendMessageW(hwnd, PBM_GETPOS, 0, 0) as i32;
                    let max_v = (SendMessageW(hwnd, PBM_GETRANGE, 0, 0) as i32).max(1);
                    let ratio = (pos.clamp(0, max_v) as f64) / (max_v as f64);
                    let fill_w = ((w as f64) * ratio).round() as i32;
                    if fill_w > 2 {
                        let fill_rc = RECT {
                            left: 0,
                            top: ty,
                            right: fill_w.min(w),
                            bottom: ty + track_h,
                        };
                        let col = if pos >= max_v && !state.busy {
                            state.theme.fg_green
                        } else {
                            state.theme.fg_accent
                        };
                        draw_rounded_frame(hdc, &fill_rc, col, col, 1, track_h);
                    }

                    if hdc == mdc {
                        BitBlt(screen_dc, 0, 0, w, h, mdc, 0, 0, SRCCOPY);
                        SelectObject(mdc, old_bm);
                        DeleteObject(mbm);
                        DeleteDC(mdc);
                    }
                }
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, prop_app.as_ptr());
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
