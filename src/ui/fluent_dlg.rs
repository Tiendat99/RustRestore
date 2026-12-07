//! Dark/Light-themed Windows 11 Fluent modal dialogs replacing legacy OS `MessageBoxW`.

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, FillRect, GetDC, ReleaseDC,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, DT_CALCRECT, DT_CENTER, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FW_BOLD, FW_NORMAL, HDC, HFONT, PS_SOLID,
    TRANSPARENT,
};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, IsDialogMessageW, IsWindow, LoadCursorW, MoveWindow,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, TranslateMessage,
    BS_OWNERDRAW, CREATESTRUCTW, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_READONLY, GWLP_USERDATA,
    HICON, ICON_BIG, ICON_SMALL, IDCANCEL, IDC_ARROW, IDNO, IDOK, IDYES, MB_ICONERROR,
    MB_ICONQUESTION, MB_ICONWARNING, MSG, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_PAINT, WM_SETICON,
    WNDCLASSEXW, WS_CAPTION, WS_CLIPCHILDREN, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::i18n::{tr, K};
use crate::theme::{
    apply_window_dark_mode, draw_fluent_button, draw_owner_checkbox_with_bg, draw_rounded_frame,
    sc, ButtonStyle, Theme,
};
use crate::win::to_wide;

use super::modal::DialogChrome;
use super::win32::{
    attach_hover_button, clamp_rect_to_work_area, is_hwnd_hovered, make_font_named,
    measure_text_width, monitor_work_area, set_edit_margins, DC_HASDEFID, DM_GETDEFID,
    EM_SETLIMITTEXT,
};

const ID_FD_CHK: i32 = 801;
const ID_FD_EDIT: i32 = 802;
const ID_FD_BTN_BASE: i32 = 810;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluentDialogTone {
    Info,
    Success,
    Warning,
    Error,
    Question,
}

#[derive(Clone, Copy)]
pub struct FluentDialogBtn<'a> {
    pub id: i32,
    pub label: &'a str,
    pub style: ButtonStyle,
    pub is_default: bool,
}

pub struct FluentDialogOpts<'a> {
    pub chrome: DialogChrome,
    pub title: &'a str,
    pub body: &'a str,
    pub tone: FluentDialogTone,
    pub checkbox: Option<(&'a str, bool)>,
    pub buttons: Vec<FluentDialogBtn<'a>>,
}

pub struct FluentDialogResult {
    pub button_id: i32,
    pub checked: bool,
}

struct FluentDlgState {
    font_ui: HFONT,
    font_bold: HFONT,
    theme: Theme,
    dpi: u32,
    tone: FluentDialogTone,
    title_text: String,
    body_text: String,
    use_scroll_edit: bool,
    scroll_frame: RECT,
    icon_rc: RECT,
    checkbox_label: Option<String>,
    checked: bool,
    chk_hwnd: HWND,
    buttons: Vec<(i32, String, ButtonStyle, bool, HWND)>,
    default_btn_id: i32,
    cancel_btn_id: i32,
    result_btn: i32,
    done: bool,
}

pub unsafe fn register_fluent_dialog_class(hinst: HINSTANCE, icon_big: HICON, icon_small: HICON) {
    let cls = to_wide("RustRestoreFluentDlgClass");
    // SAFETY: Registers reusable process-wide dialog class with valid `hinst` and icons.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(fluent_dlg_proc),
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
    }
}

pub unsafe fn show_fluent_msg(chrome: DialogChrome, title: &str, body: &str, flags: u32) {
    let tone = if (flags & MB_ICONERROR) != 0 {
        FluentDialogTone::Error
    } else if (flags & MB_ICONWARNING) != 0 {
        FluentDialogTone::Warning
    } else if (flags & MB_ICONQUESTION) != 0 {
        FluentDialogTone::Question
    } else {
        FluentDialogTone::Info
    };
    let ok_lbl = tr(chrome.lang, K::DlgOk);
    // SAFETY: Caller supplies valid `DialogChrome` on GUI thread.
    unsafe {
        let _ = show_fluent_dialog(FluentDialogOpts {
            chrome,
            title,
            body,
            tone,
            checkbox: None,
            buttons: vec![FluentDialogBtn {
                id: IDOK,
                label: ok_lbl,
                style: ButtonStyle::Primary,
                is_default: true,
            }],
        });
    }
}

pub unsafe fn ask_fluent_yes_no(chrome: DialogChrome, title: &str, body: &str) -> bool {
    let yes_lbl = tr(chrome.lang, K::BtnYes);
    let no_lbl = tr(chrome.lang, K::BtnNo);
    // SAFETY: Caller supplies valid `DialogChrome` on GUI thread.
    let res = unsafe {
        show_fluent_dialog(FluentDialogOpts {
            chrome,
            title,
            body,
            tone: FluentDialogTone::Question,
            checkbox: None,
            buttons: vec![
                FluentDialogBtn {
                    id: IDYES,
                    label: yes_lbl,
                    style: ButtonStyle::Primary,
                    is_default: true,
                },
                FluentDialogBtn {
                    id: IDNO,
                    label: no_lbl,
                    style: ButtonStyle::Secondary,
                    is_default: false,
                },
            ],
        })
    };
    res.button_id == IDYES
}

fn measure_wrapped_text_height(hwnd: HWND, font: HFONT, text: &str, max_w: i32) -> (i32, i32) {
    let clean = text.replace("\r\n", "\n");
    let wide = to_wide(&clean);
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: max_w.max(120),
        bottom: 0,
    };
    // SAFETY: Measures text rect on screen DC, restores old font, and calls `ReleaseDC`.
    unsafe {
        let hdc = GetDC(hwnd);
        if hdc.is_null() {
            return (max_w, 40);
        }
        let old = if !font.is_null() {
            SelectObject(hdc, font)
        } else {
            std::ptr::null_mut()
        };
        DrawTextW(
            hdc,
            wide.as_ptr(),
            -1,
            &mut rc,
            DT_CALCRECT | DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
        );
        if !old.is_null() {
            SelectObject(hdc, old);
        }
        ReleaseDC(hwnd, hdc);
    }
    (rc.right - rc.left, rc.bottom - rc.top)
}

pub unsafe fn show_fluent_dialog(opts: FluentDialogOpts<'_>) -> FluentDialogResult {
    let chrome = opts.chrome;
    let cls = to_wide("RustRestoreFluentDlgClass");
    let title_w = to_wide(opts.title);

    // SAFETY: Runs synchronous Fluent modal loop owned by `chrome.parent` and frees all GDI/HWND resources.
    unsafe {
        let font_name = super::controls::preferred_ui_font_name();
        let font_ui = make_font_named(font_name, 9, FW_NORMAL, chrome.dpi);
        let font_bold = make_font_named(font_name, 11, FW_BOLD, chrome.dpi);

        let d = chrome.dpi;
        let pad = sc(18, d);
        let icon_sz = sc(32, d);
        let icon_gap = sc(14, d);
        let target_w = sc(500, d);
        let text_w = target_w - pad * 2 - icon_sz - icon_gap;
        let (_, measured_body_h) =
            measure_wrapped_text_height(chrome.parent, font_ui, opts.body, text_w);
        let use_scroll_edit = measured_body_h > sc(220, d);
        let body_box_h = if use_scroll_edit {
            sc(220, d)
        } else {
            measured_body_h.max(sc(22, d))
        };

        let title_h = sc(24, d);
        let chk_h = if opts.checkbox.is_some() {
            sc(32, d)
        } else {
            0
        };
        let btn_h = sc(30, d);
        let footer_h = btn_h + sc(16, d);
        let desired_client_h = pad + title_h + sc(8, d) + body_box_h + chk_h + sc(16, d) + footer_h;
        let desired_w = target_w + sc(16, d);
        let desired_h = desired_client_h + sc(42, d);

        let work = monitor_work_area(chrome.parent);
        let (w, h) = clamp_rect_to_work_area(desired_w, desired_h, work);
        let mut prc: RECT = std::mem::zeroed();
        if !chrome.parent.is_null() && GetWindowRect(chrome.parent, &mut prc) != 0 {
            let x = (prc.left + ((prc.right - prc.left - w) / 2))
                .clamp(work.left + 8, (work.right - w - 8).max(work.left + 8));
            let y = (prc.top + ((prc.bottom - prc.top - h) / 2))
                .clamp(work.top + 8, (work.bottom - h - 8).max(work.top + 8));

            let default_btn_id = opts
                .buttons
                .iter()
                .find(|b| b.is_default)
                .or_else(|| opts.buttons.first())
                .map_or(IDOK, |b| b.id);
            let cancel_btn_id = opts
                .buttons
                .iter()
                .find(|b| b.id == IDCANCEL || b.id == IDNO)
                .map_or(default_btn_id, |b| b.id);

            let mut st = Box::new(FluentDlgState {
                font_ui,
                font_bold,
                theme: Theme::new(chrome.dark),
                dpi: d,
                tone: opts.tone,
                title_text: opts.title.to_string(),
                body_text: opts.body.replace("\r\n", "\n").replace('\n', "\r\n"),
                use_scroll_edit,
                scroll_frame: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                icon_rc: RECT {
                    left: pad,
                    top: pad,
                    right: pad + icon_sz,
                    bottom: pad + icon_sz,
                },
                checkbox_label: opts.checkbox.map(|(s, _)| s.to_string()),
                checked: opts.checkbox.is_some_and(|(_, c)| c),
                chk_hwnd: std::ptr::null_mut(),
                buttons: opts
                    .buttons
                    .iter()
                    .map(|b| {
                        (
                            b.id,
                            b.label.to_string(),
                            b.style,
                            b.is_default,
                            std::ptr::null_mut(),
                        )
                    })
                    .collect(),
                default_btn_id,
                cancel_btn_id,
                result_btn: cancel_btn_id,
                done: false,
            });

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
                (&mut *st as *mut FluentDlgState) as *const _,
            );
            if hwnd.is_null() {
                DeleteObject(font_ui);
                DeleteObject(font_bold);
                return FluentDialogResult {
                    button_id: default_btn_id,
                    checked: st.checked,
                };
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
            if let Some(def_btn) = st
                .buttons
                .iter()
                .find(|b| b.3)
                .or_else(|| st.buttons.first())
                .map(|b| b.4)
            {
                if !def_btn.is_null() {
                    SetFocus(def_btn);
                }
            }

            if !chrome.parent.is_null() {
                EnableWindow(chrome.parent, 0);
            }
            let mut msg: MSG = std::mem::zeroed();
            while !st.done
                && IsWindow(hwnd) != 0
                && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0
            {
                if IsDialogMessageW(hwnd, &msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if !chrome.parent.is_null() {
                EnableWindow(chrome.parent, 1);
                SetForegroundWindow(chrome.parent);
            }
            DeleteObject(st.font_ui);
            DeleteObject(st.font_bold);
            FluentDialogResult {
                button_id: st.result_btn,
                checked: st.checked,
            }
        } else {
            DeleteObject(font_ui);
            DeleteObject(font_bold);
            FluentDialogResult {
                button_id: IDOK,
                checked: false,
            }
        }
    }
}

unsafe fn draw_tone_badge(hdc: HDC, rc: &RECT, tone: FluentDialogTone, theme: &Theme, font: HFONT) {
    let (bg, fg, glyph) = match tone {
        FluentDialogTone::Info => (theme.bg_pill_accent, theme.fg_accent, "i"),
        FluentDialogTone::Success => (theme.bg_pill_green, theme.fg_green, "✓"),
        FluentDialogTone::Warning => (theme.bg_pill_amber, theme.fg_amber, "!"),
        FluentDialogTone::Error => (theme.bg_pill_danger, theme.fg_danger, "✕"),
        FluentDialogTone::Question => (theme.bg_pill_accent, theme.fg_accent, "?"),
    };
    // SAFETY: Paints circular tone badge into `hdc` and cleans up GDI objects.
    unsafe {
        let br = CreateSolidBrush(bg);
        let pen = CreatePen(PS_SOLID, 1, fg);
        let old_b = SelectObject(hdc, br);
        let old_p = SelectObject(hdc, pen);
        Ellipse(hdc, rc.left, rc.top, rc.right, rc.bottom);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(br);
        DeleteObject(pen);

        let old_f = if !font.is_null() {
            SelectObject(hdc, font)
        } else {
            std::ptr::null_mut()
        };
        let wide = to_wide(glyph);
        let mut trc = *rc;
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, fg);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            -1,
            &mut trc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !old_f.is_null() {
            SelectObject(hdc, old_f);
        }
    }
}

unsafe extern "system" fn fluent_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to live boxed `FluentDlgState` for modal duration.
    unsafe {
        if msg == WM_CREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let st = &mut *(cs.lpCreateParams as *mut FluentDlgState);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as *mut FluentDlgState as isize);

            let d = st.dpi;
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let cw = rc.right - rc.left;
            let ch = rc.bottom - rc.top;
            let pad = sc(18, d);
            let icon_sz = sc(32, d);
            let icon_gap = sc(14, d);
            let text_x = pad + icon_sz + icon_gap;
            let text_w = (cw - text_x - pad).max(160);

            let title_lbl = super::win32::create_ctrl(
                hwnd,
                cs.hInstance,
                "STATIC",
                &st.title_text,
                SS_LEFT | SS_NOPREFIX,
                0,
                st.font_bold,
            );
            let title_h = sc(24, d);
            MoveWindow(title_lbl, text_x, pad, text_w, title_h, 1);

            let btn_h = sc(30, d);
            let footer_pad = sc(14, d);
            let y_btn = ch - footer_pad - btn_h;
            let chk_h = if st.checkbox_label.is_some() {
                sc(24, d)
            } else {
                0
            };
            let y_chk = y_btn - sc(12, d) - chk_h;
            let y_body = pad + title_h + sc(8, d);
            let body_h = (if st.checkbox_label.is_some() {
                y_chk - sc(8, d)
            } else {
                y_btn - sc(16, d)
            } - y_body)
                .max(sc(28, d));

            if st.use_scroll_edit {
                st.scroll_frame = RECT {
                    left: text_x,
                    top: y_body,
                    right: text_x + text_w,
                    bottom: y_body + body_h,
                };
                let ed = super::win32::create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "EDIT",
                    &st.body_text,
                    WS_VSCROLL
                        | WS_TABSTOP
                        | (ES_LEFT | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                    ID_FD_EDIT,
                    st.font_ui,
                );
                SendMessageW(ed, EM_SETLIMITTEXT, 500_000, 0);
                set_edit_margins(ed, d);
                MoveWindow(
                    ed,
                    text_x + sc(6, d),
                    y_body + sc(6, d),
                    (text_w - sc(12, d)).max(80),
                    (body_h - sc(12, d)).max(24),
                    1,
                );
            } else {
                let body_lbl = super::win32::create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "STATIC",
                    &st.body_text,
                    SS_LEFT | SS_NOPREFIX,
                    0,
                    st.font_ui,
                );
                MoveWindow(body_lbl, text_x, y_body, text_w, body_h, 1);
            }

            if let Some(ref chk_txt) = st.checkbox_label {
                st.chk_hwnd = super::win32::create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    chk_txt,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ID_FD_CHK,
                    st.font_ui,
                );
                MoveWindow(st.chk_hwnd, text_x, y_chk, text_w, chk_h, 1);
            }

            let mut bx = cw - pad;
            let gap = sc(8, d);
            for idx in (0..st.buttons.len()).rev() {
                let ctl_id = ID_FD_BTN_BASE + idx as i32;
                let lbl = st.buttons[idx].1.clone();
                let b = super::win32::create_ctrl(
                    hwnd,
                    cs.hInstance,
                    "BUTTON",
                    &lbl,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    ctl_id,
                    st.font_ui,
                );
                attach_hover_button(b);
                let bw = (measure_text_width(b, st.font_ui, &lbl) + sc(28, d)).max(sc(86, d));
                bx -= bw;
                MoveWindow(b, bx, y_btn, bw, btn_h, 1);
                bx -= gap;
                st.buttons[idx].4 = b;
            }
            return 0;
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FluentDlgState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let st = &mut *ptr;

        match msg {
            DM_GETDEFID => ((DC_HASDEFID & 0xFFFF) << 16) | (IDOK as LRESULT),
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, st.theme.br_main);
                1
            }
            WM_PAINT => {
                let mut ps: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT = std::mem::zeroed();
                let hdc = windows_sys::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, st.theme.br_main);
                let footer_top = rc.bottom - sc(58, st.dpi);
                if footer_top > rc.top {
                    let foot_rc = RECT {
                        left: rc.left,
                        top: footer_top,
                        right: rc.right,
                        bottom: rc.bottom,
                    };
                    FillRect(hdc, &foot_rc, st.theme.br_surface);
                    let sep = CreateSolidBrush(st.theme.border);
                    FillRect(
                        hdc,
                        &RECT {
                            left: rc.left,
                            top: footer_top,
                            right: rc.right,
                            bottom: footer_top + 1,
                        },
                        sep,
                    );
                    DeleteObject(sep);
                }
                draw_tone_badge(hdc, &st.icon_rc, st.tone, &st.theme, st.font_bold);
                if st.use_scroll_edit && st.scroll_frame.right > st.scroll_frame.left {
                    draw_rounded_frame(
                        hdc,
                        &st.scroll_frame,
                        st.theme.bg_input,
                        st.theme.border,
                        1,
                        sc(6, st.dpi),
                    );
                }
                windows_sys::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let ctl = lparam as HWND;
                let hdc = wparam as HDC;
                if st.use_scroll_edit
                    && ctl
                        == windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem(hwnd, ID_FD_EDIT)
                {
                    SetBkColor(hdc, st.theme.bg_input);
                    SetTextColor(hdc, st.theme.fg_text);
                    return st.theme.br_input as LRESULT;
                }
                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(hdc, st.theme.fg_text);
                st.theme.br_main as LRESULT
            }
            WM_CTLCOLOREDIT => {
                SetBkColor(wparam as HDC, st.theme.bg_input);
                SetTextColor(wparam as HDC, st.theme.fg_text);
                st.theme.br_input as LRESULT
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                if dis.CtlID == ID_FD_CHK as u32 {
                    draw_owner_checkbox_with_bg(
                        dis,
                        st.checked,
                        st.theme.bg_main,
                        &st.theme,
                        st.dpi,
                    );
                } else {
                    let idx = (dis.CtlID as i32) - ID_FD_BTN_BASE;
                    let style = st
                        .buttons
                        .get(idx as usize)
                        .map_or(ButtonStyle::Secondary, |b| b.2);
                    draw_fluent_button(
                        dis,
                        &st.theme,
                        style,
                        is_hwnd_hovered(dis.hwndItem),
                        st.theme.bg_surface,
                        st.dpi,
                    );
                }
                1
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as i32;
                if id == ID_FD_CHK {
                    st.checked = !st.checked;
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                        st.chk_hwnd,
                        std::ptr::null(),
                        1,
                    );
                } else if id == IDOK {
                    st.result_btn = st.default_btn_id;
                    st.done = true;
                    DestroyWindow(hwnd);
                } else if id == IDCANCEL {
                    st.result_btn = st.cancel_btn_id;
                    st.done = true;
                    DestroyWindow(hwnd);
                } else if id >= ID_FD_BTN_BASE {
                    let idx = (id - ID_FD_BTN_BASE) as usize;
                    if let Some((btn_id, ..)) = st.buttons.get(idx) {
                        st.result_btn = *btn_id;
                        st.done = true;
                        DestroyWindow(hwnd);
                    }
                }
                0
            }
            WM_CLOSE => {
                st.result_btn = st.cancel_btn_id;
                st.done = true;
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
