use std::ffi::c_void;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    InvalidateRect, LineTo, MoveToEx, RedrawWindow, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, HPEN,
    PAINTSTRUCT, PS_SOLID, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    ImageList_Add, ImageList_Create, ImageList_Destroy, CDDS_ITEMPREPAINT, CDDS_POSTPAINT,
    CDDS_PREPAINT, CDDS_SUBITEM, CDRF_DODEFAULT, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW,
    CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYSUBITEMDRAW, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, HDITEMW,
    HDI_TEXT, HDM_GETITEMCOUNT, HDM_GETITEMRECT, HDM_GETITEMW, HIMAGELIST, ILC_COLOR32,
    LVIS_SELECTED, LVITEMW, LVM_GETHEADER, LVM_GETITEMSTATE, LVM_GETITEMTEXTW, LVM_SETBKCOLOR,
    LVM_SETIMAGELIST, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, LVSIL_STATE, NMCUSTOMDRAW,
    NMLVCUSTOMDRAW, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, TCIF_TEXT, TCITEMW, TCM_GETCURSEL,
    TCM_GETITEMCOUNT, TCM_GETITEMRECT, TCM_GETITEMW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowTextLengthW, GetWindowTextW, SendMessageW,
};

use crate::win::{from_wide_buf, to_wide};

const LVM_GETSUBITEMRECT_MSG: u32 = 0x1038;
const LVIR_BOUNDS_CODE: i32 = 0;
const LVSIL_SMALL_LIST: WPARAM = 1;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Ghost,
    Danger,
    PillSelected,
    BadgeGreen,
    BadgeAmber,
}

pub struct Theme {
    pub dark: bool,
    pub bg_main: u32,
    pub bg_surface: u32,
    pub bg_elevated: u32,
    pub bg_input: u32,
    pub bg_btn: u32,
    pub bg_btn_hot: u32,
    pub bg_primary: u32,
    pub bg_primary_hot: u32,
    pub bg_danger: u32,
    pub bg_danger_hot: u32,
    pub bg_row_hover: u32,
    pub bg_row_sel: u32,
    pub bg_pill_green: u32,
    pub bg_pill_amber: u32,
    pub bg_pill_accent: u32,
    pub bg_pill_muted: u32,
    pub bg_pill_danger: u32,
    pub border: u32,
    pub border_focus: u32,
    pub fg_text: u32,
    pub fg_muted: u32,
    pub fg_accent: u32,
    pub fg_green: u32,
    pub fg_amber: u32,
    pub fg_danger: u32,
    pub fg_primary_text: u32,
    pub fg_disabled: u32,
    pub br_main: HBRUSH,
    pub br_surface: HBRUSH,
    pub br_elevated: HBRUSH,
    pub br_input: HBRUSH,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        let (
            bg_main,
            bg_surface,
            bg_elevated,
            bg_input,
            bg_btn,
            bg_btn_hot,
            bg_primary,
            bg_primary_hot,
            bg_danger,
            bg_danger_hot,
            bg_row_hover,
            bg_row_sel,
            bg_pill_green,
            bg_pill_amber,
            bg_pill_accent,
            bg_pill_muted,
            bg_pill_danger,
            border,
            border_focus,
            fg_text,
            fg_muted,
            fg_accent,
            fg_green,
            fg_amber,
            fg_danger,
            fg_primary_text,
            fg_disabled,
        ) = if dark {
            // Windows 11 Fluent Slate/Zinc Dark palette
            (
                rgb(24, 26, 32),    // bg_main (#181A20)
                rgb(33, 36, 45),    // bg_surface (#21242D)
                rgb(43, 47, 59),    // bg_elevated (#2B2F3B)
                rgb(18, 20, 26),    // bg_input (#12141A)
                rgb(44, 49, 61),    // bg_btn (#2C313D)
                rgb(56, 63, 79),    // bg_btn_hot (#383F4F)
                rgb(37, 99, 235),   // bg_primary (#2563EB Fluent Blue)
                rgb(59, 130, 246),  // bg_primary_hot (#3B82F6)
                rgb(64, 28, 34),    // bg_danger
                rgb(94, 36, 44),    // bg_danger_hot
                rgb(37, 42, 54),    // bg_row_hover
                rgb(31, 56, 94),    // bg_row_sel
                rgb(22, 58, 42),    // bg_pill_green
                rgb(64, 46, 22),    // bg_pill_amber
                rgb(26, 51, 86),    // bg_pill_accent
                rgb(42, 47, 58),    // bg_pill_muted
                rgb(64, 28, 34),    // bg_pill_danger
                rgb(49, 55, 68),    // border (#313744)
                rgb(96, 165, 250),  // border_focus (#60A5FA)
                rgb(241, 245, 249), // fg_text (#F1F5F9)
                rgb(148, 163, 184), // fg_muted (#94A3B8)
                rgb(96, 165, 250),  // fg_accent (#60A5FA)
                rgb(74, 222, 128),  // fg_green (#4ADE80)
                rgb(251, 191, 36),  // fg_amber (#FBBF24)
                rgb(248, 113, 113), // fg_danger (#F87171)
                rgb(255, 255, 255), // fg_primary_text
                rgb(100, 116, 139), // fg_disabled
            )
        } else {
            // Windows 11 Fluent Crisp Light palette
            (
                rgb(244, 246, 250), // bg_main (#F4F6FA)
                rgb(255, 255, 255), // bg_surface (#FFFFFF)
                rgb(237, 241, 247), // bg_elevated (#EDF1F7)
                rgb(255, 255, 255), // bg_input (#FFFFFF)
                rgb(235, 240, 247), // bg_btn
                rgb(220, 228, 240), // bg_btn_hot
                rgb(0, 103, 192),   // bg_primary (#0067C0)
                rgb(16, 124, 224),  // bg_primary_hot (#107CE0)
                rgb(254, 226, 226), // bg_danger
                rgb(254, 202, 202), // bg_danger_hot
                rgb(238, 244, 252), // bg_row_hover
                rgb(219, 234, 254), // bg_row_sel
                rgb(220, 252, 231), // bg_pill_green
                rgb(254, 243, 199), // bg_pill_amber
                rgb(219, 234, 254), // bg_pill_accent
                rgb(241, 245, 249), // bg_pill_muted
                rgb(254, 226, 226), // bg_pill_danger
                rgb(212, 220, 232), // border (#D4DCE8)
                rgb(0, 103, 192),   // border_focus (#0067C0)
                rgb(15, 23, 42),    // fg_text (#0F172A)
                rgb(100, 116, 139), // fg_muted (#64748B)
                rgb(0, 103, 192),   // fg_accent (#0067C0)
                rgb(21, 128, 61),   // fg_green (#15803D)
                rgb(180, 83, 9),    // fg_amber (#B45309)
                rgb(220, 38, 38),   // fg_danger (#DC2626)
                rgb(255, 255, 255), // fg_primary_text
                rgb(148, 163, 184), // fg_disabled
            )
        };

        // SAFETY: Solid GDI brushes created here are freed in `Theme::drop`.
        unsafe {
            Self {
                dark,
                bg_main,
                bg_surface,
                bg_elevated,
                bg_input,
                bg_btn,
                bg_btn_hot,
                bg_primary,
                bg_primary_hot,
                bg_danger,
                bg_danger_hot,
                bg_row_hover,
                bg_row_sel,
                bg_pill_green,
                bg_pill_amber,
                bg_pill_accent,
                bg_pill_muted,
                bg_pill_danger,
                border,
                border_focus,
                fg_text,
                fg_muted,
                fg_accent,
                fg_green,
                fg_amber,
                fg_danger,
                fg_primary_text,
                fg_disabled,
                br_main: CreateSolidBrush(bg_main),
                br_surface: CreateSolidBrush(bg_surface),
                br_elevated: CreateSolidBrush(bg_elevated),
                br_input: CreateSolidBrush(bg_input),
            }
        }
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        // SAFETY: Frees GDI brushes owned exclusively by `Theme`.
        unsafe {
            for br in [
                self.br_main,
                self.br_surface,
                self.br_elevated,
                self.br_input,
            ] {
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
    let corner = DWMWCP_ROUND;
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
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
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

fn unpack_rgb(c: u32) -> [f32; 3] {
    [
        (c & 0xFF) as f32 / 255.0,
        ((c >> 8) & 0xFF) as f32 / 255.0,
        ((c >> 16) & 0xFF) as f32 / 255.0,
    ]
}

fn sdf_round_box(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - hw + r;
    let qy = (y - cy).abs() - hh + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn sdf_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

fn blend_premul(dst: [f32; 4], rgb: [f32; 3], a: f32) -> [f32; 4] {
    let a = a.clamp(0.0, 1.0);
    [
        dst[0] * (1.0 - a) + rgb[0] * a,
        dst[1] * (1.0 - a) + rgb[1] * a,
        dst[2] * (1.0 - a) + rgb[2] * a,
        (dst[3] + a * (1.0 - dst[3])).clamp(0.0, 1.0),
    ]
}

fn sample_checkbox_tile(u: f32, v: f32, state_idx: usize, theme: &Theme) -> [f32; 4] {
    let outer_d = sdf_round_box(u, v, 0.5, 0.5, 0.42, 0.42, 0.14);
    let aa = 0.04;
    let box_a = (0.5 - outer_d / aa).clamp(0.0, 1.0);
    if box_a <= 0.0 {
        return [0.0; 4];
    }
    let mut col = [0.0f32; 4];
    match state_idx {
        0 => {
            let fill = unpack_rgb(theme.bg_input);
            let bdr_col = unpack_rgb(if theme.dark {
                rgb(108, 122, 146)
            } else {
                rgb(130, 144, 165)
            });
            col = blend_premul(col, fill, box_a);
            let ring_a = ((outer_d + 0.095) / aa).clamp(0.0, 1.0) * box_a;
            col = blend_premul(col, bdr_col, ring_a);
        }
        1 => {
            let fill = unpack_rgb(theme.bg_primary);
            let mark = unpack_rgb(theme.fg_primary_text);
            col = blend_premul(col, fill, box_a);
            let d1 = sdf_segment(u, v, 0.27, 0.51, 0.44, 0.67) - 0.055;
            let d2 = sdf_segment(u, v, 0.44, 0.67, 0.74, 0.34) - 0.055;
            let ck_a = (0.5 - d1.min(d2) / aa).clamp(0.0, 1.0);
            col = blend_premul(col, mark, ck_a);
        }
        _ => {
            let fill = unpack_rgb(theme.bg_primary);
            let mark = unpack_rgb(theme.fg_primary_text);
            col = blend_premul(col, fill, box_a);
            let dash_d = sdf_round_box(u, v, 0.5, 0.5, 0.22, 0.055, 0.04);
            let dash_a = (0.5 - dash_d / aa).clamp(0.0, 1.0);
            col = blend_premul(col, mark, dash_a);
        }
    }
    col
}

/// Build an anti-aliased 32-bit ARGB 3-state checkbox imagelist (`1` = unchecked, `2` = checked, `3` = indeterminate `[-]`).
pub unsafe fn create_checkbox_imagelist(theme: &Theme, dpi: u32) -> HIMAGELIST {
    let sz = sc(18, dpi).max(16);
    let total_w = sz * 3;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: total_w,
            biHeight: -sz,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { std::mem::zeroed() }],
    };

    // SAFETY: Creates a 32-bit top-down DIB section, populates premultiplied BGRA pixels directly, copies into `HIMAGELIST`, and destroys the temporary DIB.
    unsafe {
        let himl = ImageList_Create(sz, sz, ILC_COLOR32, 3, 0);
        if himl == 0 {
            return 0;
        }
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            std::ptr::null_mut(),
            0,
        );
        if hbm.is_null() || bits_ptr.is_null() {
            if !hbm.is_null() {
                DeleteObject(hbm);
            }
            return himl;
        }

        let px_count = (total_w * sz) as usize;
        let pixels = std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), px_count * 4);
        let ss = 4u32;
        let inv = 1.0 / (sz as f32 * ss as f32);
        let samples_n = (ss * ss) as f32;

        for tile in 0..3usize {
            let x_off = tile * sz as usize;
            for py in 0..sz as usize {
                for px in 0..sz as usize {
                    let mut acc = [0.0f32; 4];
                    for sy in 0..ss {
                        for sx in 0..ss {
                            let u = ((px as u32 * ss + sx) as f32 + 0.5) * inv;
                            let v = ((py as u32 * ss + sy) as f32 + 0.5) * inv;
                            let s = sample_checkbox_tile(u, v, tile, theme);
                            acc[0] += s[0];
                            acc[1] += s[1];
                            acc[2] += s[2];
                            acc[3] += s[3];
                        }
                    }
                    let idx = (py * total_w as usize + x_off + px) * 4;
                    let r = (acc[0] / samples_n).clamp(0.0, 1.0);
                    let g = (acc[1] / samples_n).clamp(0.0, 1.0);
                    let b = (acc[2] / samples_n).clamp(0.0, 1.0);
                    let a = (acc[3] / samples_n).clamp(0.0, 1.0);
                    pixels[idx] = (b * 255.0).round() as u8;
                    pixels[idx + 1] = (g * 255.0).round() as u8;
                    pixels[idx + 2] = (r * 255.0).round() as u8;
                    pixels[idx + 3] = (a * 255.0).round() as u8;
                }
            }
        }

        ImageList_Add(himl, hbm, std::ptr::null_mut());
        DeleteObject(hbm);
        himl
    }
}

pub unsafe fn create_row_spacer_imagelist(dpi: u32) -> HIMAGELIST {
    let h = sc(30, dpi).max(26);
    // SAFETY: Creates a transparent 1xH 32-bit DIB imagelist used on `LVSIL_SMALL` for airy 30px rows.
    unsafe {
        let himl = ImageList_Create(1, h, ILC_COLOR32, 1, 0);
        if himl == 0 {
            return 0;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = 1;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if hbm.is_null() {
            ImageList_Destroy(himl);
            return 0;
        }
        if !bits.is_null() {
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (h as usize) * 4);
        }
        ImageList_Add(himl, hbm, std::ptr::null_mut());
        DeleteObject(hbm);
        himl
    }
}

pub unsafe fn apply_listview_theme(
    lv: HWND,
    theme: &Theme,
    dpi: u32,
    prev_chk_iml: &mut HIMAGELIST,
    prev_row_iml: &mut HIMAGELIST,
) {
    // SAFETY: `lv` is a live SysListView32 handle; old imagelists owned in `prev_*` are destroyed after swap.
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
        let new_chk = create_checkbox_imagelist(theme, dpi);
        if new_chk != 0 {
            let old_lv_iml = SendMessageW(
                lv,
                LVM_SETIMAGELIST,
                LVSIL_STATE as WPARAM,
                new_chk as LPARAM,
            ) as HIMAGELIST;
            if *prev_chk_iml != 0 && *prev_chk_iml != new_chk {
                ImageList_Destroy(*prev_chk_iml);
            } else if old_lv_iml != 0 && old_lv_iml != new_chk && *prev_chk_iml == 0 {
                let _ = old_lv_iml;
            }
            *prev_chk_iml = new_chk;
        }
        let new_row = create_row_spacer_imagelist(dpi);
        if new_row != 0 {
            SendMessageW(lv, LVM_SETIMAGELIST, LVSIL_SMALL_LIST, new_row as LPARAM);
            if *prev_row_iml != 0 && *prev_row_iml != new_row {
                ImageList_Destroy(*prev_row_iml);
            }
            *prev_row_iml = new_row;
        }
        InvalidateRect(lv, std::ptr::null(), 1);
    }
}

/// RAII offscreen back-buffer DC that blits to `screen_dc` and releases GDI handles on drop.
pub struct DoubleBufferDC {
    screen_dc: HDC,
    mem_dc: HDC,
    mem_bm: *mut c_void,
    old_bm: *mut c_void,
    pub hdc: HDC,
    w: i32,
    h: i32,
}

impl DoubleBufferDC {
    /// Allocate an offscreen bitmap DC matching `(w, h)`, falling back to `screen_dc` on zero/error.
    pub unsafe fn new(screen_dc: HDC, w: i32, h: i32) -> Self {
        if w > 0 && h > 0 {
            // SAFETY: Standard offscreen memory DC creation tied to caller's valid `screen_dc`.
            unsafe {
                let mdc = CreateCompatibleDC(screen_dc);
                let mbm = CreateCompatibleBitmap(screen_dc, w, h);
                if !mdc.is_null() && !mbm.is_null() {
                    let obm = SelectObject(mdc, mbm);
                    return Self {
                        screen_dc,
                        mem_dc: mdc,
                        mem_bm: mbm,
                        old_bm: obm,
                        hdc: mdc,
                        w,
                        h,
                    };
                }
                if !mbm.is_null() {
                    DeleteObject(mbm);
                }
                if !mdc.is_null() {
                    DeleteDC(mdc);
                }
            }
        }
        Self {
            screen_dc,
            mem_dc: std::ptr::null_mut(),
            mem_bm: std::ptr::null_mut(),
            old_bm: std::ptr::null_mut(),
            hdc: screen_dc,
            w,
            h,
        }
    }

    /// Blit offscreen surface back onto `screen_dc` once drawing completes.
    pub unsafe fn present(self) {
        // SAFETY: `mem_dc` holds completed frame matching `(w, h)`.
        unsafe {
            if !self.mem_dc.is_null() {
                BitBlt(
                    self.screen_dc,
                    0,
                    0,
                    self.w,
                    self.h,
                    self.mem_dc,
                    0,
                    0,
                    SRCCOPY,
                );
            }
        }
    }
}

impl Drop for DoubleBufferDC {
    fn drop(&mut self) {
        if !self.mem_dc.is_null() {
            // SAFETY: Restores original GDI selection before deleting offscreen bitmap and DC.
            unsafe {
                SelectObject(self.mem_dc, self.old_bm);
                DeleteObject(self.mem_bm);
                DeleteDC(self.mem_dc);
            }
        }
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

pub unsafe fn draw_rounded_frame(
    hdc: HDC,
    rc: &RECT,
    fill_col: u32,
    border_col: u32,
    border_w: i32,
    radius: i32,
) {
    // SAFETY: Caller provides a valid GDI `HDC`; brush/pen handles are restored and deleted cleanly.
    unsafe {
        let fill_br = CreateSolidBrush(fill_col);
        let pen: HPEN = CreatePen(PS_SOLID, border_w.max(1), border_col);
        let old_br = SelectObject(hdc, fill_br);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(fill_br);
        DeleteObject(pen);
    }
}

pub unsafe fn draw_fluent_button(
    dis: &DRAWITEMSTRUCT,
    theme: &Theme,
    style: ButtonStyle,
    is_hot: bool,
    outer_bg: u32,
    dpi: u32,
) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;
    let pressed = (dis.itemState & ODS_SELECTED) != 0;
    let focused = (dis.itemState & ODS_FOCUS) != 0;

    let (fill, border_col, text_col, draw_border) = if disabled {
        let dfill = if style == ButtonStyle::Ghost {
            outer_bg
        } else {
            theme.bg_surface
        };
        (
            dfill,
            theme.border,
            theme.fg_disabled,
            style != ButtonStyle::Ghost,
        )
    } else {
        match style {
            ButtonStyle::Primary => (
                if pressed || is_hot {
                    theme.bg_primary_hot
                } else {
                    theme.bg_primary
                },
                if focused {
                    theme.border_focus
                } else if pressed || is_hot {
                    theme.bg_primary_hot
                } else {
                    theme.bg_primary
                },
                theme.fg_primary_text,
                true,
            ),
            ButtonStyle::Secondary => (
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
                true,
            ),
            ButtonStyle::Ghost => {
                let show_pill = pressed || is_hot || focused;
                (
                    if pressed || is_hot {
                        theme.bg_elevated
                    } else {
                        outer_bg
                    },
                    if focused {
                        theme.border_focus
                    } else {
                        theme.border
                    },
                    if is_hot || pressed {
                        theme.fg_text
                    } else {
                        theme.fg_muted
                    },
                    show_pill,
                )
            }
            ButtonStyle::Danger => (
                if pressed || is_hot {
                    theme.bg_danger_hot
                } else {
                    theme.bg_danger
                },
                if focused || is_hot {
                    theme.fg_danger
                } else {
                    theme.border
                },
                theme.fg_danger,
                true,
            ),
            ButtonStyle::PillSelected => (
                if pressed || is_hot {
                    theme.bg_primary_hot
                } else {
                    theme.bg_pill_accent
                },
                theme.fg_accent,
                if pressed || is_hot {
                    theme.fg_primary_text
                } else {
                    theme.fg_accent
                },
                true,
            ),
            ButtonStyle::BadgeGreen => (
                if is_hot {
                    theme.bg_elevated
                } else {
                    theme.bg_pill_green
                },
                theme.fg_green,
                theme.fg_green,
                true,
            ),
            ButtonStyle::BadgeAmber => (
                if is_hot {
                    theme.bg_elevated
                } else {
                    theme.bg_pill_amber
                },
                theme.fg_amber,
                theme.fg_amber,
                true,
            ),
        }
    };

    // SAFETY: `dis` comes from Win32 `WM_DRAWITEM` with a valid HDC and item handle; GDI objects are restored and deleted.
    unsafe {
        let bg_br = CreateSolidBrush(outer_bg);
        FillRect(hdc, &rc, bg_br);
        DeleteObject(bg_br);

        let rad = match style {
            ButtonStyle::PillSelected | ButtonStyle::BadgeGreen | ButtonStyle::BadgeAmber => {
                (rc.bottom - rc.top).max(sc(14, dpi))
            }
            _ => sc(6, dpi),
        };
        let bdr = if draw_border { border_col } else { fill };
        draw_rounded_frame(hdc, &rc, fill, bdr, 1, rad);

        let raw = window_text_string(dis.hwndItem);
        let clean = raw.replace("&&", "&");
        let wide = to_wide(&clean);
        let mut trc = RECT {
            left: rc.left + sc(6, dpi),
            top: rc.top,
            right: (rc.right - sc(6, dpi)).max(rc.left),
            bottom: rc.bottom,
        };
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

pub unsafe fn draw_owner_button_with_bg(
    dis: &DRAWITEMSTRUCT,
    theme: &Theme,
    is_primary: bool,
    is_hot: bool,
    outer_bg: u32,
    dpi: u32,
) {
    let style = if is_primary {
        ButtonStyle::Primary
    } else {
        ButtonStyle::Secondary
    };
    // SAFETY: Delegates to `draw_fluent_button` with matching `DRAWITEMSTRUCT`.
    unsafe {
        draw_fluent_button(dis, theme, style, is_hot, outer_bg, dpi);
    }
}

/// Paint a Windows 11 Fluent toggle switch (rounded pill track + circular thumb + label).
pub unsafe fn draw_toggle_switch(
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

    // SAFETY: `dis` provides a live `HDC`; GDI brushes/pens are restored and deleted before returning.
    unsafe {
        let bg_br = CreateSolidBrush(outer_bg);
        FillRect(hdc, &rc, bg_br);
        DeleteObject(bg_br);

        let track_w = sc(34, dpi);
        let track_h = sc(18, dpi);
        let tx = rc.left + sc(2, dpi);
        let ty = rc.top + ((rc.bottom - rc.top - track_h) / 2);
        let track_rc = RECT {
            left: tx,
            top: ty,
            right: tx + track_w,
            bottom: ty + track_h,
        };

        let track_fill = if checked {
            theme.bg_primary
        } else {
            theme.bg_input
        };
        let track_bdr = if focused {
            theme.border_focus
        } else if checked {
            theme.bg_primary
        } else {
            theme.fg_muted
        };
        draw_rounded_frame(hdc, &track_rc, track_fill, track_bdr, 1, track_h);

        let pad = sc(3, dpi);
        let knob_d = (track_h - pad * 2).max(6);
        let kx = if checked {
            track_rc.right - pad - knob_d
        } else {
            track_rc.left + pad
        };
        let ky = ty + pad;
        let knob_col = if checked {
            theme.fg_primary_text
        } else {
            theme.fg_muted
        };
        let kbr = CreateSolidBrush(knob_col);
        let kpen = CreatePen(PS_SOLID, 1, knob_col);
        let old_b = SelectObject(hdc, kbr);
        let old_p = SelectObject(hdc, kpen);
        Ellipse(hdc, kx, ky, kx + knob_d, ky + knob_d);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(kbr);
        DeleteObject(kpen);

        let raw = window_text_string(dis.hwndItem);
        let clean = raw.replace("&&", "&");
        let wide = to_wide(&clean);
        let mut trc = RECT {
            left: tx + track_w + sc(10, dpi),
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
        draw_rounded_frame(hdc, &box_rc, box_fill, box_border, 1, sc(4, dpi));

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
        draw_rounded_frame(hdc, rc, theme.bg_surface, theme.border, 1, sc(8, dpi));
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
        let buf = DoubleBufferDC::new(screen_dc, w, h);
        let hdc = buf.hdc;

        FillRect(hdc, &rc, theme.br_main);

        let count = SendMessageW(tab, TCM_GETITEMCOUNT, 0, 0) as i32;
        let cur = SendMessageW(tab, TCM_GETCURSEL, 0, 0) as i32;
        let mut strip_bottom = sc(34, dpi);
        let mut strip_right = rc.left;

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
                strip_right = strip_right.max(irc.right);
            }
        }

        // Segmented Pill Strip Track
        if strip_right > rc.left + sc(8, dpi) {
            let track_rc = RECT {
                left: rc.left,
                top: rc.top,
                right: (strip_right + sc(4, dpi)).min(rc.right),
                bottom: strip_bottom + sc(2, dpi),
            };
            draw_rounded_frame(
                hdc,
                &track_rc,
                theme.bg_elevated,
                theme.border,
                1,
                sc(8, dpi),
            );
        }

        // Rounded Content Card (Tabs 0 & 1 get bg_surface card; Tab 2 floats centered card on bg_main)
        let pane_top = strip_bottom + sc(6, dpi);
        if pane_top < rc.bottom && cur != 2 {
            let pane_rc = RECT {
                left: rc.left,
                top: pane_top,
                right: rc.right,
                bottom: rc.bottom,
            };
            draw_rounded_frame(hdc, &pane_rc, theme.bg_surface, theme.border, 1, sc(8, dpi));
        }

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
            let pill_rc = RECT {
                left: irc.left + sc(3, dpi),
                top: irc.top + sc(3, dpi),
                right: (irc.right - sc(1, dpi)).max(irc.left + sc(4, dpi)),
                bottom: (strip_bottom - sc(1, dpi)).max(irc.top + sc(8, dpi)),
            };
            if active {
                draw_rounded_frame(hdc, &pill_rc, theme.bg_surface, theme.border, 1, sc(6, dpi));
                let ind_w = ((pill_rc.right - pill_rc.left) / 2).max(sc(22, dpi));
                let ind_x = pill_rc.left + ((pill_rc.right - pill_rc.left - ind_w) / 2);
                let ind_rc = RECT {
                    left: ind_x,
                    top: pill_rc.bottom - sc(3, dpi),
                    right: ind_x + ind_w,
                    bottom: pill_rc.bottom - 1,
                };
                draw_rounded_frame(
                    hdc,
                    &ind_rc,
                    theme.fg_accent,
                    theme.fg_accent,
                    1,
                    sc(2, dpi),
                );
            } else if hovered {
                draw_rounded_frame(
                    hdc,
                    &pill_rc,
                    theme.bg_btn_hot,
                    theme.bg_btn_hot,
                    1,
                    sc(6, dpi),
                );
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
            let mut trc = pill_rc;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(
                hdc,
                if active || hovered {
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

        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }

        buf.present();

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

unsafe fn lv_row_bg(lv: HWND, row: i32, hover_row: Option<i32>, theme: &Theme) -> u32 {
    // SAFETY: Caller ensures `lv` is a live `SysListView32` handle.
    let selected = unsafe {
        (SendMessageW(lv, LVM_GETITEMSTATE, row as WPARAM, LVIS_SELECTED as LPARAM) as u32
            & LVIS_SELECTED)
            != 0
    };
    if selected {
        theme.bg_row_sel
    } else if hover_row == Some(row) {
        theme.bg_row_hover
    } else if row % 2 == 1 {
        theme.bg_main
    } else {
        theme.bg_input
    }
}

unsafe fn draw_subitem_pill(
    lv: HWND,
    cd: &NMLVCUSTOMDRAW,
    text: &str,
    pill: (u32, u32),
    row_bg: u32,
    dpi: u32,
) -> LRESULT {
    let row = cd.nmcd.dwItemSpec as i32;
    let (pill_bg, pill_fg) = pill;
    // SAFETY: `cd` comes from active `NM_CUSTOMDRAW` with valid `hdc`; GDI brush is freed cleanly.
    unsafe {
        let mut cell_rc = RECT {
            left: LVIR_BOUNDS_CODE,
            top: cd.iSubItem,
            right: 0,
            bottom: 0,
        };
        let ok = SendMessageW(
            lv,
            LVM_GETSUBITEMRECT_MSG,
            row as WPARAM,
            &mut cell_rc as *mut _ as LPARAM,
        ) != 0;
        if !ok || cell_rc.right <= cell_rc.left {
            cell_rc = cd.nmcd.rc;
        }
        if cell_rc.right <= cell_rc.left || cell_rc.bottom <= cell_rc.top {
            return CDRF_NEWFONT as LRESULT;
        }

        let row_br = CreateSolidBrush(row_bg);
        FillRect(cd.nmcd.hdc, &cell_rc, row_br);
        DeleteObject(row_br);

        let wide = to_wide(text);
        let mut calc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        DrawTextW(
            cd.nmcd.hdc,
            wide.as_ptr(),
            -1,
            &mut calc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        let avail_w = (cell_rc.right - cell_rc.left - sc(10, dpi)).max(sc(18, dpi));
        let pill_w = ((calc.right - calc.left) + sc(16, dpi)).clamp(sc(24, dpi), avail_w);
        let pill_h = (cell_rc.bottom - cell_rc.top - sc(8, dpi)).clamp(sc(16, dpi), sc(22, dpi));
        let px = cell_rc.left + sc(5, dpi);
        let py = cell_rc.top + ((cell_rc.bottom - cell_rc.top - pill_h) / 2);
        let pill_rc = RECT {
            left: px,
            top: py,
            right: px + pill_w,
            bottom: py + pill_h,
        };
        draw_rounded_frame(cd.nmcd.hdc, &pill_rc, pill_bg, pill_bg, 1, pill_h);

        let mut trc = RECT {
            left: pill_rc.left + sc(6, dpi),
            top: pill_rc.top,
            right: (pill_rc.right - sc(6, dpi)).max(pill_rc.left),
            bottom: pill_rc.bottom,
        };
        SetBkMode(cd.nmcd.hdc, TRANSPARENT as i32);
        SetTextColor(cd.nmcd.hdc, pill_fg);
        DrawTextW(
            cd.nmcd.hdc,
            wide.as_ptr(),
            -1,
            &mut trc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        CDRF_SKIPDEFAULT as LRESULT
    }
}

pub unsafe fn handle_listview_customdraw(
    lv: HWND,
    lparam: LPARAM,
    theme: &Theme,
    dpi: u32,
    hover_row: Option<i32>,
    pill_cols: (bool, bool),
    row_tones: impl Fn(usize) -> (CellTone, CellTone),
) -> LRESULT {
    // SAFETY: Invoked during `NM_CUSTOMDRAW` for `SysListView32`; `lparam` points to mutable `NMLVCUSTOMDRAW`.
    unsafe {
        let cd = &mut *(lparam as *mut NMLVCUSTOMDRAW);
        match cd.nmcd.dwDrawStage {
            CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
            CDDS_ITEMPREPAINT => {
                let row = cd.nmcd.dwItemSpec as i32;
                let row_bg = lv_row_bg(lv, row, hover_row, theme);
                cd.clrTextBk = row_bg;
                SetBkColor(cd.nmcd.hdc, row_bg);
                CDRF_NOTIFYSUBITEMDRAW as LRESULT
            }
            x if x == (CDDS_ITEMPREPAINT | CDDS_SUBITEM) => {
                let row = cd.nmcd.dwItemSpec as i32;
                let row_bg = lv_row_bg(lv, row, hover_row, theme);
                cd.clrTextBk = row_bg;
                SetBkColor(cd.nmcd.hdc, row_bg);

                let tone_color = |t: CellTone| match t {
                    CellTone::Text => theme.fg_text,
                    CellTone::Muted => theme.fg_muted,
                    CellTone::Green => theme.fg_green,
                    CellTone::Amber => theme.fg_amber,
                };
                let pill_colors = |t: CellTone| match t {
                    CellTone::Green => (theme.bg_pill_green, theme.fg_green),
                    CellTone::Amber => (theme.bg_pill_amber, theme.fg_amber),
                    CellTone::Muted => (theme.bg_pill_muted, theme.fg_muted),
                    CellTone::Text => (theme.bg_pill_accent, theme.fg_accent),
                };

                if cd.iSubItem == 1 && pill_cols.0 {
                    let txt = lv_cell_text(lv, row, 1);
                    if !txt.trim().is_empty() {
                        return draw_subitem_pill(
                            lv,
                            cd,
                            &txt,
                            (theme.bg_pill_accent, theme.fg_accent),
                            row_bg,
                            dpi,
                        );
                    }
                } else if cd.iSubItem == 2 && pill_cols.1 {
                    let txt = lv_cell_text(lv, row, 2);
                    if !txt.trim().is_empty() {
                        let (pbg, pfg) = pill_colors(row_tones(row.max(0) as usize).0);
                        return draw_subitem_pill(lv, cd, &txt, (pbg, pfg), row_bg, dpi);
                    }
                }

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
                    1 => theme.fg_muted,
                    2 => tone_color(row_tones(row.max(0) as usize).0),
                    _ => tone_color(row_tones(row.max(0) as usize).1),
                };
                CDRF_NEWFONT as LRESULT
            }
            _ => CDRF_DODEFAULT as LRESULT,
        }
    }
}
