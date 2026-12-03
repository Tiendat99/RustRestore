use std::ffi::c_void;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDC, InvalidateRect,
    LineTo, MoveToEx, RedrawWindow, ReleaseDC, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    HBRUSH, HDC, HFONT, HPEN, PAINTSTRUCT, PS_SOLID, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
    RDW_UPDATENOW, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    ImageList_AddMasked, ImageList_Create, ImageList_Destroy, CDDS_ITEMPREPAINT, CDDS_POSTPAINT,
    CDDS_PREPAINT, CDDS_SUBITEM, CDRF_DODEFAULT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW,
    CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYSUBITEMDRAW, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, HDITEMW,
    HDI_TEXT, HDM_GETITEMCOUNT, HDM_GETITEMRECT, HDM_GETITEMW, HIMAGELIST, ILC_COLOR32, ILC_MASK,
    LVIS_SELECTED, LVITEMW, LVM_GETHEADER, LVM_GETITEMSTATE, LVM_GETITEMTEXTW, LVM_SETBKCOLOR,
    LVM_SETIMAGELIST, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, LVSIL_STATE, NMCUSTOMDRAW,
    NMLVCUSTOMDRAW, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, PBM_SETBARCOLOR, PBM_SETBKCOLOR,
    TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_GETITEMCOUNT, TCM_GETITEMRECT, TCM_GETITEMW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowTextLengthW, GetWindowTextW, SendMessageW,
};

use crate::win::{from_wide_buf, to_wide};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellTone {
    #[default]
    Text,
    Muted,
    Green,
    Amber,
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

pub struct Theme {
    pub dark: bool,
    pub bg_main: u32,
    pub bg_surface: u32,
    pub bg_input: u32,
    pub bg_btn: u32,
    pub bg_btn_hot: u32,
    pub bg_primary: u32,
    pub bg_primary_hot: u32,
    pub border: u32,
    pub border_focus: u32,
    pub fg_text: u32,
    pub fg_muted: u32,
    pub fg_accent: u32,
    pub fg_green: u32,
    pub fg_amber: u32,
    pub fg_primary_text: u32,
    pub fg_disabled: u32,
    pub br_main: HBRUSH,
    pub br_surface: HBRUSH,
    pub br_input: HBRUSH,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        let (
            bg_main,
            bg_surface,
            bg_input,
            bg_btn,
            bg_btn_hot,
            bg_primary,
            bg_primary_hot,
            border,
            border_focus,
            fg_text,
            fg_muted,
            fg_accent,
            fg_green,
            fg_amber,
            fg_primary_text,
            fg_disabled,
        ) = if dark {
            // High-contrast terminal/CLI dark palette
            (
                rgb(12, 16, 22),    // bg_main (#0C1016)
                rgb(20, 26, 35),    // bg_surface (#141A23)
                rgb(7, 10, 14),     // bg_input (#070A0E)
                rgb(32, 40, 52),    // bg_btn (#202834)
                rgb(46, 57, 74),    // bg_btn_hot
                rgb(28, 128, 54),   // bg_primary (#1C8036)
                rgb(40, 158, 70),   // bg_primary_hot
                rgb(58, 69, 86),    // border (#3A4556)
                rgb(88, 166, 255),  // border_focus (#58A6FF)
                rgb(242, 246, 252), // fg_text (#F2F6FC)
                rgb(154, 166, 182), // fg_muted (#9AA6B6)
                rgb(86, 182, 246),  // fg_accent (terminal cyan #56B6F6)
                rgb(74, 222, 128),  // fg_green (#4ADE80)
                rgb(251, 191, 36),  // fg_amber (#FBBF24)
                rgb(255, 255, 255), // fg_primary_text
                rgb(132, 145, 165), // fg_disabled
            )
        } else {
            // High-contrast crisp light palette
            (
                rgb(243, 246, 250),
                rgb(255, 255, 255),
                rgb(255, 255, 255),
                rgb(232, 238, 245),
                rgb(214, 224, 236),
                rgb(26, 127, 55),
                rgb(34, 150, 68),
                rgb(185, 196, 210),
                rgb(9, 105, 218),
                rgb(15, 23, 42),
                rgb(71, 85, 105),
                rgb(9, 105, 218),
                rgb(22, 128, 61),
                rgb(180, 83, 9),
                rgb(255, 255, 255),
                rgb(100, 116, 139),
            )
        };

        unsafe {
            Self {
                dark,
                bg_main,
                bg_surface,
                bg_input,
                bg_btn,
                bg_btn_hot,
                bg_primary,
                bg_primary_hot,
                border,
                border_focus,
                fg_text,
                fg_muted,
                fg_accent,
                fg_green,
                fg_amber,
                fg_primary_text,
                fg_disabled,
                br_main: CreateSolidBrush(bg_main),
                br_surface: CreateSolidBrush(bg_surface),
                br_input: CreateSolidBrush(bg_input),
            }
        }
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            for br in [self.br_main, self.br_surface, self.br_input] {
                if !br.is_null() {
                    DeleteObject(br);
                }
            }
        }
    }
}

pub unsafe fn apply_window_dark_mode(hwnd: HWND, theme: &Theme) {
    let dark_val: BOOL = i32::from(theme.dark);
    let cap = theme.bg_main;
    let bdr = theme.border;
    // SAFETY: `hwnd` is a live top-level window; pointers point to fixed-size stack scalars matching `dwAttribute`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_val as *const BOOL).cast::<c_void>(),
            std::mem::size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            (&cap as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&bdr as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

pub unsafe fn set_window_theme(hwnd: HWND, subapp: Option<&str>) {
    type SetWindowThemeFn =
        unsafe extern "system" fn(HWND, *const u16, *const u16) -> windows_sys::core::HRESULT;

    let mod_name = to_wide("uxtheme.dll");
    // SAFETY: Dynamically resolves `SetWindowTheme` from `uxtheme.dll` and passes NUL-terminated UTF-16 buffers.
    unsafe {
        let mut hmod = GetModuleHandleW(mod_name.as_ptr());
        if hmod.is_null() {
            hmod = LoadLibraryW(mod_name.as_ptr());
        }
        if hmod.is_null() {
            return;
        }
        let Some(proc) = GetProcAddress(hmod, c"SetWindowTheme".as_ptr().cast()) else {
            return;
        };
        let func: SetWindowThemeFn = std::mem::transmute(proc);
        match subapp {
            Some(name) => {
                let w = to_wide(name);
                let _ = func(hwnd, w.as_ptr(), std::ptr::null());
            }
            None => {
                let empty = to_wide("");
                let _ = func(hwnd, empty.as_ptr(), empty.as_ptr());
            }
        }
    }
}

/// Build a 3-state checkbox imagelist (state 1 = unchecked, 2 = checked, 3 = indeterminate `[-]`).
pub unsafe fn create_checkbox_imagelist(theme: &Theme, dpi: u32) -> HIMAGELIST {
    let sz = sc(16, dpi).max(16);
    // SAFETY: GDI bitmap/DC/pens are created and deleted cleanly in reverse order; `ImageList_AddMasked` copies bitmap pixels.
    unsafe {
        let himl = ImageList_Create(sz, sz, ILC_COLOR32 | ILC_MASK, 3, 0);
        let screen_dc = GetDC(std::ptr::null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let hbm = CreateCompatibleBitmap(screen_dc, sz * 3, sz);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        let old_bm = SelectObject(mem_dc, hbm);

        let mask_col = rgb(255, 0, 255);
        let mask_br = CreateSolidBrush(mask_col);
        FillRect(
            mem_dc,
            &RECT {
                left: 0,
                top: 0,
                right: sz * 3,
                bottom: sz,
            },
            mask_br,
        );
        DeleteObject(mask_br);

        let box_sz = sc(13, dpi).clamp(11, sz - 2);
        let ix = (sz - box_sz) / 2;
        let iy = (sz - box_sz) / 2;

        // Tile 0 (state 1: unchecked)
        let rc0 = RECT {
            left: ix,
            top: iy,
            right: ix + box_sz,
            bottom: iy + box_sz,
        };
        let unchk_border_col = if theme.dark {
            rgb(112, 128, 150)
        } else {
            rgb(100, 116, 139)
        };
        let u_fill = CreateSolidBrush(theme.bg_input);
        let u_bdr = CreateSolidBrush(unchk_border_col);
        FillRect(mem_dc, &rc0, u_fill);
        FrameRect(mem_dc, &rc0, u_bdr);
        DeleteObject(u_fill);
        DeleteObject(u_bdr);

        // Tile 1 (state 2: checked)
        let rc1 = RECT {
            left: sz + ix,
            top: iy,
            right: sz + ix + box_sz,
            bottom: iy + box_sz,
        };
        let c_fill = CreateSolidBrush(theme.bg_primary);
        let c_bdr = CreateSolidBrush(theme.fg_green);
        FillRect(mem_dc, &rc1, c_fill);
        FrameRect(mem_dc, &rc1, c_bdr);
        DeleteObject(c_fill);
        DeleteObject(c_bdr);

        let pen = CreatePen(PS_SOLID, sc(2, dpi).max(2), theme.fg_primary_text);
        let old_pen = SelectObject(mem_dc, pen);
        let mut pt: POINT = std::mem::zeroed();
        MoveToEx(mem_dc, sz + ix + sc(2, dpi), iy + box_sz / 2, &mut pt);
        LineTo(mem_dc, sz + ix + sc(5, dpi), iy + box_sz - sc(3, dpi));
        LineTo(mem_dc, sz + ix + box_sz - sc(2, dpi), iy + sc(3, dpi));
        SelectObject(mem_dc, old_pen);
        DeleteObject(pen);

        // Tile 2 (state 3: partial / indeterminate `[-]`)
        let rc2 = RECT {
            left: sz * 2 + ix,
            top: iy,
            right: sz * 2 + ix + box_sz,
            bottom: iy + box_sz,
        };
        let p_fill_col = if theme.dark {
            rgb(26, 78, 134)
        } else {
            rgb(29, 108, 206)
        };
        let p_fill = CreateSolidBrush(p_fill_col);
        let p_bdr = CreateSolidBrush(theme.fg_accent);
        FillRect(mem_dc, &rc2, p_fill);
        FrameRect(mem_dc, &rc2, p_bdr);
        DeleteObject(p_fill);
        DeleteObject(p_bdr);

        let bar_h = sc(2, dpi).max(2);
        let bar_y = iy + (box_sz - bar_h) / 2;
        let bar_rc = RECT {
            left: sz * 2 + ix + sc(3, dpi),
            top: bar_y,
            right: sz * 2 + ix + box_sz - sc(3, dpi),
            bottom: bar_y + bar_h,
        };
        let bar_br = CreateSolidBrush(theme.fg_primary_text);
        FillRect(mem_dc, &bar_rc, bar_br);
        DeleteObject(bar_br);

        SelectObject(mem_dc, old_bm);
        ImageList_AddMasked(himl, hbm, mask_col);
        DeleteObject(hbm);
        DeleteDC(mem_dc);
        himl
    }
}

pub unsafe fn apply_listview_theme(lv: HWND, theme: &Theme, dpi: u32, prev_iml: &mut HIMAGELIST) {
    // SAFETY: `lv` is a live SysListView32 handle; old imagelist owned in `prev_iml` is destroyed after swap.
    unsafe {
        SendMessageW(lv, LVM_SETBKCOLOR, 0, theme.bg_input as LPARAM);
        SendMessageW(lv, LVM_SETTEXTBKCOLOR, 0, theme.bg_input as LPARAM);
        SendMessageW(lv, LVM_SETTEXTCOLOR, 0, theme.fg_text as LPARAM);
        let hdr = SendMessageW(lv, LVM_GETHEADER, 0, 0) as HWND;
        if !hdr.is_null() {
            set_window_theme(
                hdr,
                Some(if theme.dark {
                    "DarkMode_ItemsView"
                } else {
                    "ItemsView"
                }),
            );
            InvalidateRect(hdr, std::ptr::null(), 1);
        }
        set_window_theme(
            lv,
            Some(if theme.dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            }),
        );
        let new_iml = create_checkbox_imagelist(theme, dpi);
        if new_iml != 0 {
            let old_lv_iml = SendMessageW(
                lv,
                LVM_SETIMAGELIST,
                LVSIL_STATE as WPARAM,
                new_iml as LPARAM,
            ) as HIMAGELIST;
            if *prev_iml != 0 && *prev_iml != new_iml {
                ImageList_Destroy(*prev_iml);
            } else if old_lv_iml != 0 && old_lv_iml != new_iml && *prev_iml == 0 {
                let _ = old_lv_iml;
            }
            *prev_iml = new_iml;
        }
        InvalidateRect(lv, std::ptr::null(), 1);
    }
}

pub unsafe fn apply_progress_theme(pb: HWND, theme: &Theme) {
    // SAFETY: `pb` is a valid progress bar control handle.
    unsafe {
        set_window_theme(pb, None);
        let trough = if theme.dark {
            rgb(28, 36, 48)
        } else {
            rgb(220, 228, 238)
        };
        SendMessageW(pb, PBM_SETBKCOLOR, 0, trough as LPARAM);
        SendMessageW(pb, PBM_SETBARCOLOR, 0, theme.fg_green as LPARAM);
        InvalidateRect(pb, std::ptr::null(), 1);
    }
}

pub unsafe fn force_redraw_tree(hwnd: HWND) {
    // SAFETY: Standard Win32 tree redraw across child windows.
    unsafe {
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_ERASE | RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

unsafe fn window_text_string(hwnd: HWND) -> String {
    // SAFETY: Queries exact UTF-16 text length first and allocates a zero-terminated buffer of `len + 2`.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 2];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide_buf(&buf)
    }
}

pub fn sc(v: i32, dpi: u32) -> i32 {
    ((v as i64 * dpi as i64 + 48) / 96) as i32
}

pub unsafe fn draw_owner_button_with_bg(
    dis: &DRAWITEMSTRUCT,
    theme: &Theme,
    is_primary: bool,
    is_hot: bool,
    outer_bg: u32,
    dpi: u32,
) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;
    let pressed = (dis.itemState & ODS_SELECTED) != 0;
    let focused = (dis.itemState & ODS_FOCUS) != 0;

    let (fill, border_col, text_col) = if disabled {
        let dfill = if theme.dark {
            theme.bg_surface
        } else {
            rgb(238, 242, 247)
        };
        (dfill, theme.border, theme.fg_disabled)
    } else if is_primary {
        (
            if pressed || is_hot {
                theme.bg_primary_hot
            } else {
                theme.bg_primary
            },
            if focused || is_hot {
                theme.border_focus
            } else {
                theme.fg_green
            },
            theme.fg_primary_text,
        )
    } else {
        (
            if pressed || is_hot {
                theme.bg_btn_hot
            } else {
                theme.bg_btn
            },
            if focused || is_hot {
                theme.border_focus
            } else {
                theme.border
            },
            theme.fg_text,
        )
    };

    // SAFETY: `dis` comes from Win32 `WM_DRAWITEM` with a valid HDC and item handle; GDI objects are restored and deleted.
    unsafe {
        let bg_br = CreateSolidBrush(outer_bg);
        FillRect(hdc, &rc, bg_br);
        DeleteObject(bg_br);

        let fill_br = CreateSolidBrush(fill);
        let pen: HPEN = CreatePen(PS_SOLID, 1, border_col);
        let old_br = SelectObject(hdc, fill_br);
        let old_pen = SelectObject(hdc, pen);
        let rad = sc(5, dpi);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, rad, rad);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(fill_br);
        DeleteObject(pen);

        let raw = window_text_string(dis.hwndItem);
        let clean = raw.replace("&&", "&");
        let wide = to_wide(&clean);
        let mut trc = rc;
        if pressed {
            trc.top += 1;
            trc.bottom += 1;
        }
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, text_col);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            -1,
            &mut trc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}

pub unsafe fn draw_owner_checkbox(dis: &DRAWITEMSTRUCT, checked: bool, theme: &Theme, dpi: u32) {
    // SAFETY: Caller supplies a valid `WM_DRAWITEM` payload.
    unsafe {
        draw_owner_checkbox_with_bg(dis, checked, theme.bg_surface, theme, dpi);
    }
}

pub unsafe fn draw_owner_checkbox_with_bg(
    dis: &DRAWITEMSTRUCT,
    checked: bool,
    outer_bg: u32,
    theme: &Theme,
    dpi: u32,
) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;
    let focused = (dis.itemState & ODS_FOCUS) != 0;

    // SAFETY: `dis` provides a live `HDC` and item HWND; pens/brushes are deleted immediately after use.
    unsafe {
        let bg_br = CreateSolidBrush(outer_bg);
        FillRect(hdc, &rc, bg_br);
        DeleteObject(bg_br);

        let box_sz = sc(15, dpi);
        let bx = rc.left + sc(2, dpi);
        let by = rc.top + ((rc.bottom - rc.top - box_sz) / 2);
        let box_rc = RECT {
            left: bx,
            top: by,
            right: bx + box_sz,
            bottom: by + box_sz,
        };

        let box_fill = if checked {
            theme.bg_primary
        } else {
            theme.bg_input
        };
        let box_border = if focused {
            theme.border_focus
        } else if checked {
            theme.fg_green
        } else if theme.dark {
            rgb(112, 128, 150)
        } else {
            theme.border
        };
        let fbr = CreateSolidBrush(box_fill);
        let bbr = CreateSolidBrush(box_border);
        FillRect(hdc, &box_rc, fbr);
        FrameRect(hdc, &box_rc, bbr);
        DeleteObject(fbr);
        DeleteObject(bbr);

        if checked {
            let mark_pen = CreatePen(PS_SOLID, sc(2, dpi).max(2), theme.fg_primary_text);
            let old_p = SelectObject(hdc, mark_pen);
            let mut pt: POINT = std::mem::zeroed();
            MoveToEx(hdc, bx + sc(3, dpi), by + box_sz / 2, &mut pt);
            LineTo(hdc, bx + sc(6, dpi), by + box_sz - sc(4, dpi));
            LineTo(hdc, bx + box_sz - sc(3, dpi), by + sc(4, dpi));
            SelectObject(hdc, old_p);
            DeleteObject(mark_pen);
        }

        let raw = window_text_string(dis.hwndItem);
        let clean = raw.replace("&&", "&");
        let wide = to_wide(&clean);
        let mut trc = RECT {
            left: bx + box_sz + sc(8, dpi),
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        };
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(
            hdc,
            if disabled {
                theme.fg_disabled
            } else {
                theme.fg_text
            },
        );
        DrawTextW(
            hdc,
            wide.as_ptr(),
            -1,
            &mut trc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}

/// Paint a softly rounded card backdrop inside a container DC.
pub unsafe fn draw_card_panel(hdc: HDC, rc: &RECT, theme: &Theme, dpi: u32) {
    // SAFETY: Caller supplies a valid paint `HDC`; GDI brush/pen are restored and freed before return.
    unsafe {
        let fill_br = CreateSolidBrush(theme.bg_main);
        let pen: HPEN = CreatePen(PS_SOLID, 1, theme.border);
        let old_br = SelectObject(hdc, fill_br);
        let old_pen = SelectObject(hdc, pen);
        let rad = sc(6, dpi);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, rad, rad);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(fill_br);
        DeleteObject(pen);
    }
}

pub unsafe fn paint_tab_control(
    tab: HWND,
    theme: &Theme,
    font: HFONT,
    dpi: u32,
    hover_tab: Option<i32>,
) {
    // SAFETY: Standard `BeginPaint`/`EndPaint` pair on a subclassed `SysTabControl32` with offscreen double-buffering.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let screen_dc = BeginPaint(tab, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(tab, &mut rc);

        let w = (rc.right - rc.left).max(0);
        let h = (rc.bottom - rc.top).max(0);
        let (mem_dc, mem_bm, old_bm, hdc) = if w > 0 && h > 0 {
            let mdc = CreateCompatibleDC(screen_dc);
            let mbm = CreateCompatibleBitmap(screen_dc, w, h);
            if !mdc.is_null() && !mbm.is_null() {
                let obm = SelectObject(mdc, mbm);
                (mdc, mbm, obm, mdc)
            } else {
                if !mbm.is_null() {
                    DeleteObject(mbm);
                }
                if !mdc.is_null() {
                    DeleteDC(mdc);
                }
                (
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    screen_dc,
                )
            }
        } else {
            (
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                screen_dc,
            )
        };

        let bg_br = CreateSolidBrush(theme.bg_main);
        FillRect(hdc, &rc, bg_br);
        DeleteObject(bg_br);

        let count = SendMessageW(tab, TCM_GETITEMCOUNT, 0, 0) as i32;
        let cur = SendMessageW(tab, TCM_GETCURSEL, 0, 0) as i32;
        let mut strip_bottom = sc(28, dpi);
        let mut active_rc: Option<RECT> = None;

        for idx in 0..count {
            let mut irc: RECT = std::mem::zeroed();
            if SendMessageW(
                tab,
                TCM_GETITEMRECT,
                idx as WPARAM,
                &mut irc as *mut _ as LPARAM,
            ) != 0
            {
                strip_bottom = strip_bottom.max(irc.bottom);
                if idx == cur {
                    active_rc = Some(irc);
                }
            }
        }

        let pane_rc = RECT {
            left: rc.left,
            top: strip_bottom - 1,
            right: rc.right,
            bottom: rc.bottom,
        };
        let pbr = CreateSolidBrush(theme.bg_surface);
        let bbr = CreateSolidBrush(theme.border);
        FillRect(hdc, &pane_rc, pbr);
        FrameRect(hdc, &pane_rc, bbr);
        DeleteObject(bbr);

        let old_font = if !font.is_null() {
            SelectObject(hdc, font)
        } else {
            std::ptr::null_mut()
        };

        for idx in 0..count {
            let mut irc: RECT = std::mem::zeroed();
            if SendMessageW(
                tab,
                TCM_GETITEMRECT,
                idx as WPARAM,
                &mut irc as *mut _ as LPARAM,
            ) == 0
            {
                continue;
            }
            let active = idx == cur;
            let hovered = !active && hover_tab == Some(idx);
            let fill = if active {
                theme.bg_surface
            } else if hovered {
                theme.bg_btn
            } else {
                theme.bg_main
            };
            let tbr = CreateSolidBrush(fill);
            let mut fill_rc = irc;
            fill_rc.bottom = if active { pane_rc.top + 1 } else { pane_rc.top };
            FillRect(hdc, &fill_rc, tbr);
            DeleteObject(tbr);

            let border_pen = CreatePen(PS_SOLID, 1, theme.border);
            let old_p = SelectObject(hdc, border_pen);
            let mut pt: POINT = std::mem::zeroed();
            MoveToEx(hdc, irc.left, pane_rc.top, &mut pt);
            LineTo(hdc, irc.left, irc.top);
            LineTo(hdc, irc.right - 1, irc.top);
            LineTo(hdc, irc.right - 1, pane_rc.top);
            SelectObject(hdc, old_p);
            DeleteObject(border_pen);

            if active {
                let accent_rc = RECT {
                    left: irc.left + 1,
                    top: irc.top,
                    right: irc.right - 1,
                    bottom: irc.top + sc(3, dpi),
                };
                let abr = CreateSolidBrush(theme.fg_accent);
                FillRect(hdc, &accent_rc, abr);
                DeleteObject(abr);
            }

            let mut buf = [0u16; 128];
            let mut tci: TCITEMW = std::mem::zeroed();
            tci.mask = TCIF_TEXT;
            tci.pszText = buf.as_mut_ptr();
            tci.cchTextMax = buf.len() as i32;
            SendMessageW(
                tab,
                TCM_GETITEMW,
                idx as WPARAM,
                &mut tci as *mut _ as LPARAM,
            );
            let text = from_wide_buf(&buf).replace("&&", "&");
            let wide = to_wide(&text);
            let mut trc = irc;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(
                hdc,
                if active {
                    theme.fg_accent
                } else if hovered {
                    theme.fg_text
                } else {
                    theme.fg_muted
                },
            );
            DrawTextW(
                hdc,
                wide.as_ptr(),
                -1,
                &mut trc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }

        if let Some(arc) = active_rc {
            if arc.right > arc.left + 2 {
                let seam = RECT {
                    left: arc.left + 1,
                    top: pane_rc.top,
                    right: arc.right - 1,
                    bottom: pane_rc.top + 1,
                };
                FillRect(hdc, &seam, pbr);
            }
        }
        DeleteObject(pbr);

        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }

        if !mem_dc.is_null() {
            BitBlt(screen_dc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bm);
            DeleteObject(mem_bm);
            DeleteDC(mem_dc);
        }

        EndPaint(tab, &ps);
    }
}

unsafe fn lv_cell_text(lv: HWND, row: i32, sub: i32) -> String {
    let mut buf = [0u16; 256];
    let item = LVITEMW {
        mask: 1,
        iItem: row,
        iSubItem: sub,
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
    // SAFETY: `item.pszText` points to a 256-unit stack buffer matching `cchTextMax`.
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

pub unsafe fn handle_header_customdraw(
    lv_hdr: HWND,
    lparam: LPARAM,
    theme: &Theme,
    font: HFONT,
    dpi: u32,
) -> Option<LRESULT> {
    // SAFETY: Invoked during `NM_CUSTOMDRAW` for `SysHeader32`; `lparam` points to `NMCUSTOMDRAW` with a valid HDC.
    unsafe {
        let cd = &*(lparam as *const NMCUSTOMDRAW);
        match cd.dwDrawStage {
            CDDS_PREPAINT => Some((CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as LRESULT),
            CDDS_ITEMPREPAINT => {
                FillRect(cd.hdc, &cd.rc, theme.br_surface);
                let bdr = CreateSolidBrush(theme.border);
                FillRect(
                    cd.hdc,
                    &RECT {
                        left: cd.rc.left,
                        top: cd.rc.bottom - 1,
                        right: cd.rc.right,
                        bottom: cd.rc.bottom,
                    },
                    bdr,
                );
                FillRect(
                    cd.hdc,
                    &RECT {
                        left: cd.rc.right - 1,
                        top: cd.rc.top,
                        right: cd.rc.right,
                        bottom: cd.rc.bottom,
                    },
                    bdr,
                );
                DeleteObject(bdr);

                let mut buf = [0u16; 128];
                let mut hdi: HDITEMW = std::mem::zeroed();
                hdi.mask = HDI_TEXT;
                hdi.pszText = buf.as_mut_ptr();
                hdi.cchTextMax = buf.len() as i32;
                SendMessageW(
                    lv_hdr,
                    HDM_GETITEMW,
                    cd.dwItemSpec as WPARAM,
                    &mut hdi as *mut _ as LPARAM,
                );
                let text = from_wide_buf(&buf);
                let wide = to_wide(&text);
                let old_f = if !font.is_null() {
                    SelectObject(cd.hdc, font)
                } else {
                    std::ptr::null_mut()
                };
                SetBkMode(cd.hdc, TRANSPARENT as i32);
                SetTextColor(cd.hdc, theme.fg_accent);
                let mut trc = RECT {
                    left: cd.rc.left + sc(6, dpi),
                    top: cd.rc.top,
                    right: (cd.rc.right - sc(4, dpi)).max(cd.rc.left),
                    bottom: cd.rc.bottom - 1,
                };
                DrawTextW(
                    cd.hdc,
                    wide.as_ptr(),
                    -1,
                    &mut trc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                if !old_f.is_null() {
                    SelectObject(cd.hdc, old_f);
                }
                Some(CDRF_SKIPDEFAULT as LRESULT)
            }
            CDDS_POSTPAINT => {
                let mut hrc: RECT = std::mem::zeroed();
                GetClientRect(lv_hdr, &mut hrc);
                let count = SendMessageW(lv_hdr, HDM_GETITEMCOUNT, 0, 0) as i32;
                let tail_left = if count > 0 {
                    let mut lrc: RECT = std::mem::zeroed();
                    if SendMessageW(
                        lv_hdr,
                        HDM_GETITEMRECT,
                        (count - 1) as WPARAM,
                        &mut lrc as *mut _ as LPARAM,
                    ) != 0
                    {
                        lrc.right
                    } else {
                        0
                    }
                } else {
                    0
                };
                if tail_left < hrc.right {
                    let tail_rc = RECT {
                        left: tail_left,
                        top: hrc.top,
                        right: hrc.right,
                        bottom: hrc.bottom,
                    };
                    FillRect(cd.hdc, &tail_rc, theme.br_surface);
                    let bdr = CreateSolidBrush(theme.border);
                    FillRect(
                        cd.hdc,
                        &RECT {
                            left: tail_left,
                            top: hrc.bottom - 1,
                            right: hrc.right,
                            bottom: hrc.bottom,
                        },
                        bdr,
                    );
                    DeleteObject(bdr);
                }
                Some(CDRF_DODEFAULT as LRESULT)
            }
            _ => None,
        }
    }
}

unsafe fn lv_row_bg(lv: HWND, row: i32, theme: &Theme) -> u32 {
    // SAFETY: Caller ensures `lv` is a live `SysListView32` handle.
    let selected = unsafe {
        (SendMessageW(lv, LVM_GETITEMSTATE, row as WPARAM, LVIS_SELECTED as LPARAM) as u32
            & LVIS_SELECTED)
            != 0
    };
    if selected {
        if theme.dark {
            rgb(28, 49, 78)
        } else {
            rgb(219, 234, 254)
        }
    } else if row % 2 == 1 {
        if theme.dark {
            rgb(12, 16, 22)
        } else {
            rgb(248, 250, 252)
        }
    } else {
        theme.bg_input
    }
}

pub unsafe fn handle_listview_customdraw(
    lv: HWND,
    lparam: LPARAM,
    theme: &Theme,
    row_tones: impl Fn(usize) -> (CellTone, CellTone),
) -> LRESULT {
    // SAFETY: Invoked during `NM_CUSTOMDRAW` for `SysListView32`; `lparam` points to mutable `NMLVCUSTOMDRAW`.
    unsafe {
        let cd = &mut *(lparam as *mut NMLVCUSTOMDRAW);
        match cd.nmcd.dwDrawStage {
            CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
            CDDS_ITEMPREPAINT => {
                let row = cd.nmcd.dwItemSpec as i32;
                let row_bg = lv_row_bg(lv, row, theme);
                cd.clrTextBk = row_bg;
                SetBkColor(cd.nmcd.hdc, row_bg);
                CDRF_NOTIFYSUBITEMDRAW as LRESULT
            }
            x if x == (CDDS_ITEMPREPAINT | CDDS_SUBITEM) => {
                let row = cd.nmcd.dwItemSpec as i32;
                let row_bg = lv_row_bg(lv, row, theme);
                cd.clrTextBk = row_bg;
                SetBkColor(cd.nmcd.hdc, row_bg);

                let tone_color = |t: CellTone| match t {
                    CellTone::Text => theme.fg_text,
                    CellTone::Muted => theme.fg_muted,
                    CellTone::Green => theme.fg_green,
                    CellTone::Amber => theme.fg_amber,
                };

                cd.clrText = match cd.iSubItem {
                    0 => {
                        let cell = lv_cell_text(lv, row, 0);
                        let is_child = cell.contains('├') || cell.contains('└');
                        let is_expandable_child = cell.contains('▸') || cell.contains('▾');
                        if is_child && !is_expandable_child {
                            theme.fg_muted
                        } else {
                            theme.fg_text
                        }
                    }
                    1 => theme.fg_accent,
                    2 => tone_color(row_tones(row.max(0) as usize).0),
                    _ => tone_color(row_tones(row.max(0) as usize).1),
                };
                CDRF_NEWFONT as LRESULT
            }
            _ => CDRF_DODEFAULT as LRESULT,
        }
    }
}
