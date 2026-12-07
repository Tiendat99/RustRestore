//! Main desktop GUI window loop, DPI/monitor handling, shortcuts, drag-and-drop, and UI tests.

mod actions;
mod controls;
mod fluent_dlg;
mod layout;
pub mod modal;
mod profiles;
mod state;
mod tree;
pub mod win32;

use std::fs;
use std::sync::mpsc;

use anyhow::Result;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, InvalidateRect, SetBkColor, SetBkMode, SetTextColor, HDC,
    PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    ImageList_Destroy, InitCommonControlsEx, DRAWITEMSTRUCT, ICC_LISTVIEW_CLASSES,
    ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, LVIF_STATE,
    LVIS_STATEIMAGEMASK, LVM_GETHEADER, LVN_ITEMCHANGED, LVN_KEYDOWN, MEASUREITEMSTRUCT, NMHDR,
    NMITEMACTIVATE, NMLISTVIEW, NMLVKEYDOWN, NM_CLICK, NM_CUSTOMDRAW, NM_DBLCLK, NM_RCLICK,
    TCHITTESTINFO, TCM_GETCURSEL, TCM_HITTEST, TCM_SETCURSEL, TCN_SELCHANGE,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE,
    VK_F1, VK_F5, VK_LEFT, VK_RIGHT,
};
use windows_sys::Win32::UI::Shell::HDROP;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetCursorPos, GetMessageW, GetParent, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, IsDialogMessageW, LoadCursorW, MoveWindow, PostQuitMessage, RegisterClassExW,
    SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CBN_SELCHANGE,
    CB_GETCURSEL, CREATESTRUCTW, EN_CHANGE, EN_KILLFOCUS, GWLP_USERDATA, HWND_TOP, ICON_BIG,
    ICON_SMALL, IDC_ARROW, MB_ICONINFORMATION, MB_ICONWARNING, MINMAXINFO, MSG, SM_CXICON,
    SM_CXSMICON, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, SW_SHOWMAXIMIZED, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_MEASUREITEM, WM_MOUSEMOVE,
    WM_NOTIFY, WM_PAINT, WM_SETICON, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
};

use crate::discovery::clean_root_input;
use crate::fs_ops::probe_path;
use crate::i18n::{load_ui_prefs, tr, Lang, K};
use crate::runner::{
    normalize_backup_target_root, spawn_appdata_scan_worker, CustomChoice, WM_APP_WORKER,
};
use crate::schedule::AUTO_LOG_FILENAME;
use crate::theme::{
    apply_listview_theme, draw_card_panel, draw_fluent_button, draw_rounded_frame,
    draw_toggle_switch, handle_header_customdraw, handle_listview_customdraw, paint_tab_control,
    ButtonStyle, CellTone, Theme,
};
use crate::win::{browse_folder, is_admin, open_in_explorer, to_wide};

use controls::{draw_fluent_combo_item, measure_fluent_combo_item, paint_input_frames};
use fluent_dlg::register_fluent_dialog_class;
use layout::{delete_fonts, rebuild_fonts};
use modal::{prompt_password_dialog, register_modal_class};
use state::*;
use tree::{find_row_pos, is_chevron_click, node_at};
use win32::{
    clamp_rect_to_work_area, enable_drag_drop, extract_drop_paths, get_window_text,
    is_hwnd_hovered, load_app_icon, lv_hittest_client_row, lv_is_checked, lv_select_row,
    lv_set_checked, monitor_work_area, sc, set_enabled, set_window_text, show_msg,
    track_mouse_leave, WM_DPICHANGED_MSG,
};

struct CreateCtx<'a> {
    state: *mut AppState,
    prefs: &'a crate::i18n::UiPrefs,
}

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_DROPFILES_MSG: u32 = 0x0233;
const WM_KEYDOWN_MSG: u32 = 0x0100;
const LVM_REDRAWITEMS_MSG: u32 = 0x1015;

pub fn run() -> Result<()> {
    // SAFETY: Runs Win32 STA desktop UI loop on the process main thread.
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
        register_fluent_dialog_class(hinst, icon_big, icon_small);

        let prefs = load_ui_prefs();
        let initial_lang =
            Lang::from_code(&prefs.language).unwrap_or_else(crate::i18n::detect_system_lang);
        let (tx, rx) = mpsc::channel();
        let zero_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut state = Box::new(AppState {
            hwnd: std::ptr::null_mut(),
            hinst,
            icon_big,
            icon_small,
            font_ui: std::ptr::null_mut(),
            font_bold: std::ptr::null_mut(),
            font_mono: std::ptr::null_mut(),
            theme: Theme::new(prefs.dark_theme),
            lang: initial_lang,
            chk_imls: [0; 2],
            row_imls: [0; 2],
            adv_cards: [zero_rect; 3],
            main_input_frames: Vec::new(),
            bk_input_frames: Vec::new(),
            rs_input_frames: Vec::new(),
            adv_input_frames: Vec::new(),
            log_card_rect: zero_rect,
            orig_tab_proc: None,
            orig_lv_procs: [None; 2],
            hover_tab: None,
            hover_bk_row: None,
            hover_rs_row: None,
            cached_root_free: None,
            dpi: 96,
            is_admin: is_admin(),
            active_tab: prefs.active_tab.clamp(0, 2),
            log_drawer_open: prefs.log_drawer_open,
            has_unread_log_alert: false,
            busy: false,
            suppress_lv_events: false,
            active_cancel: None,
            ctrl: std::mem::zeroed(),
            backup: BackupData::default(),
            restore: RestoreData::default(),
            adv: AdvancedData {
                incremental: prefs.incremental,
                mirror: prefs.mirror,
                encrypt_enabled: prefs.encrypt_enabled,
                password: None,
                tools_checked: false,
                tools_status: None,
            },
            recent_roots: prefs.recent_roots.clone(),
            tx,
            rx,
            log_text: String::new(),
        });

        let work = monitor_work_area(std::ptr::null_mut());
        let (pref_w, pref_h) = (
            prefs.window_w.unwrap_or(1140),
            prefs.window_h.unwrap_or(760),
        );
        let (init_w, init_h) = clamp_rect_to_work_area(pref_w, pref_h, work);
        let default_x = work.left + ((work.right - work.left - init_w) / 2);
        let default_y = work.top + ((work.bottom - work.top - init_h) / 2);
        let x = prefs
            .window_x
            .unwrap_or(default_x)
            .clamp(work.left, (work.right - init_w).max(work.left));
        let y = prefs
            .window_y
            .unwrap_or(default_y)
            .clamp(work.top, (work.bottom - init_h).max(work.top));

        let title = to_wide(tr(initial_lang, K::MainWindowTitle));
        let create_ctx = CreateCtx {
            state: &mut *state,
            prefs: &prefs,
        };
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
            (&create_ctx as *const CreateCtx<'_>).cast(),
        );
        if hwnd.is_null() {
            anyhow::bail!("CreateWindowExW failed: {}", GetLastError());
        }

        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 && dpi != 96 && prefs.window_w.is_none() {
            state.dpi = dpi;
            let work_now = monitor_work_area(hwnd);
            let (sw, sh) = clamp_rect_to_work_area(sc(1140, dpi), sc(760, dpi), work_now);
            let sx = work_now.left + ((work_now.right - work_now.left - sw) / 2);
            let sy = work_now.top + ((work_now.bottom - work_now.top - sh) / 2);
            MoveWindow(hwnd, sx, sy, sw, sh, 1);
            rebuild_fonts(&mut state);
            state.layout();
            state.apply_theme();
        }

        enable_drag_drop(hwnd, true);
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_big as LPARAM);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_small as LPARAM);
        ShowWindow(
            hwnd,
            if prefs.maximized {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOW
            },
        );

        state.load_advanced_defaults();
        state.update_tab_visibility();
        state.append_log(tr(state.lang, K::StartupLogTip));
        state.trigger_backup_scan();
        state.trigger_snapshots_refresh();
        state.trigger_schedule_status_refresh();
        spawn_appdata_scan_worker(hwnd as isize, state.tx.clone(), false);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if handle_global_shortcut(&mut state, &msg) {
                continue;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for iml in state.chk_imls.into_iter().chain(state.row_imls) {
            if iml != 0 {
                ImageList_Destroy(iml);
            }
        }
        delete_fonts(&state);
    }
    Ok(())
}

unsafe fn handle_global_shortcut(state: &mut AppState, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN_MSG {
        return false;
    }
    let vk = msg.wParam as u16;
    // SAFETY: Queries key state and dispatches non-destructive navigation/action shortcuts on GUI thread.
    unsafe {
        let ctrl_down = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
        if ctrl_down {
            match vk {
                0x46 /* Ctrl+F */ => {
                    match state.active_tab {
                        0 => {
                            SetFocus(state.ctrl.edit_bk_search);
                        }
                        1 => {
                            SetFocus(state.ctrl.edit_rs_search);
                        }
                        _ => {
                            SetFocus(state.ctrl.edit_root);
                        }
                    }
                    return true;
                }
                0x31..=0x33 /* Ctrl+1..Ctrl+3 */ => {
                    let target = (vk - 0x31) as i32;
                    SendMessageW(state.ctrl.tab, TCM_SETCURSEL, target as WPARAM, 0);
                    switch_to_tab(state, target);
                    return true;
                }
                0x4C /* Ctrl+L */ => {
                    state.clear_log();
                    return true;
                }
                0x4A /* Ctrl+J */ => {
                    state.toggle_log_drawer();
                    return true;
                }
                _ => {}
            }
        } else if vk == VK_F5 {
            if !state.busy {
                match state.active_tab {
                    0 => state.trigger_backup_scan(),
                    1 => state.refresh_snapshots(),
                    _ => state.refresh_schedule_status(),
                }
            }
            return true;
        } else if vk == VK_F1 {
            state.show_help_about();
            return true;
        } else if vk == VK_ESCAPE && state.busy {
            if let Some(tok) = &state.active_cancel {
                tok.cancel();
                set_enabled(state.ctrl.btn_cancel, false);
                set_window_text(state.ctrl.lbl_status, tr(state.lang, K::StatusCancelling));
                return true;
            }
        }
    }
    false
}

fn chip_style(active: bool) -> ButtonStyle {
    if active {
        ButtonStyle::PillSelected
    } else {
        ButtonStyle::Ghost
    }
}

unsafe fn set_backup_filter(state: &mut AppState, filter: BackupFilter) {
    if state.backup.filter == filter {
        return;
    }
    state.backup.filter = filter;
    // SAFETY: Invalidates owner-drawn filter chips and rebuilds Backup ListView rows.
    unsafe {
        for btn in [
            state.ctrl.btn_bk_flt_all,
            state.ctrl.btn_bk_flt_found,
            state.ctrl.btn_bk_flt_selected,
            state.ctrl.btn_bk_flt_browsers,
            state.ctrl.btn_bk_flt_dev,
            state.ctrl.btn_bk_flt_system,
            state.ctrl.btn_bk_flt_extra,
        ] {
            InvalidateRect(btn, std::ptr::null(), 0);
        }
        state.rebuild_backup_tree();
    }
}

unsafe fn switch_to_tab(state: &mut AppState, tab_idx: i32) {
    state.active_tab = tab_idx.clamp(0, 2);
    // SAFETY: Shows active tab page and lazily triggers snapshot/tool scans.
    unsafe {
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
    }
}

unsafe fn parse_lv_check_toggle(code: u32, lparam: LPARAM) -> Option<(usize, bool)> {
    if code == LVN_ITEMCHANGED {
        // SAFETY: Valid `NMLISTVIEW` payload from `WM_NOTIFY` on `SysListView32`.
        let nmlv = unsafe { &*(lparam as *const NMLISTVIEW) };
        if (nmlv.uChanged & LVIF_STATE) != 0
            && ((nmlv.uNewState ^ nmlv.uOldState) & LVIS_STATEIMAGEMASK) != 0
            && nmlv.iItem >= 0
        {
            return Some((nmlv.iItem as usize, ((nmlv.uNewState >> 12) & 0xF) == 2));
        }
    }
    None
}

pub unsafe extern "system" fn lv_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Handles `SysHeader32` custom draw, tracks row hover, and forwards all other messages.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
        if !ptr.is_null() {
            if msg == WM_MOUSEMOVE {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let next_hover = lv_hittest_client_row(hwnd, x, y);
                let prev_hover = {
                    let st = &mut *ptr;
                    let slot = if hwnd == st.ctrl.lv_backup {
                        &mut st.hover_bk_row
                    } else {
                        &mut st.hover_rs_row
                    };
                    let old = *slot;
                    if old != next_hover {
                        *slot = next_hover;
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
                let prev_hover = {
                    let st = &mut *ptr;
                    if hwnd == st.ctrl.lv_backup {
                        st.hover_bk_row.take()
                    } else {
                        st.hover_rs_row.take()
                    }
                };
                if let Some(r) = prev_hover {
                    SendMessageW(hwnd, LVM_REDRAWITEMS_MSG, r as WPARAM, r as LPARAM);
                }
            }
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
}

pub unsafe extern "system" fn tab_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Tracks hovered tab index with `TCM_HITTEST` and double-buffers tab painting.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
        if !ptr.is_null() {
            let state = &mut *ptr;
            if msg == WM_ERASEBKGND {
                return 1;
            }
            if msg == WM_MOUSEMOVE {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let mut hti = TCHITTESTINFO {
                    pt: POINT { x, y },
                    flags: 0,
                };
                let hit = SendMessageW(hwnd, TCM_HITTEST, 0, &mut hti as *mut _ as LPARAM) as i32;
                let next = if hit >= 0 { Some(hit) } else { None };
                if state.hover_tab != next {
                    state.hover_tab = next;
                    let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
                    tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                    tme.dwFlags = TME_LEAVE;
                    tme.hwndTrack = hwnd;
                    TrackMouseEvent(&mut tme);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            if msg == WM_MOUSELEAVE_MSG && state.hover_tab.is_some() {
                state.hover_tab = None;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            if msg == WM_PAINT {
                paint_tab_control(
                    hwnd,
                    &state.theme,
                    state.font_ui,
                    state.dpi,
                    state.hover_tab,
                );
                return 0;
            }
            if state.orig_tab_proc.is_some() {
                return CallWindowProcW(state.orig_tab_proc, hwnd, msg, wparam, lparam);
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe extern "system" fn tab_page_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to live `AppState` on GUI thread.
    unsafe {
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
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                if hwnd == state.ctrl.page_adv {
                    FillRect(hdc, &ps.rcPaint, state.theme.br_main);
                    for card in &state.adv_cards {
                        if card.right > card.left && card.bottom > card.top {
                            draw_card_panel(hdc, card, &state.theme, state.dpi);
                        }
                    }
                    paint_input_frames(hdc, &state.adv_input_frames, &state.theme, state.dpi);
                } else if hwnd == state.ctrl.page_bk {
                    FillRect(hdc, &ps.rcPaint, state.theme.br_surface);
                    paint_input_frames(hdc, &state.bk_input_frames, &state.theme, state.dpi);
                } else {
                    FillRect(hdc, &ps.rcPaint, state.theme.br_surface);
                    paint_input_frames(hdc, &state.rs_input_frames, &state.theme, state.dpi);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MEASUREITEM => {
                let mis = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                measure_fluent_combo_item(mis, state.dpi);
                1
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
                } else if ctl == state.ctrl.lbl_rs_snap_meta || ctl == state.ctrl.lbl_adv_sync_info
                {
                    state.theme.fg_muted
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
            WM_COMMAND | WM_NOTIFY | WM_DRAWITEM => {
                SendMessageW(GetParent(hwnd), msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let _ = WM_APP;
    // SAFETY: `GWLP_USERDATA` points to live boxed `AppState` created in `run()`.
    unsafe {
        if msg == WM_CREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let ctx = &*(cs.lpCreateParams as *const CreateCtx<'_>);
            let state = &mut *ctx.state;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as *mut AppState as isize);
            state.create_controls(hwnd, ctx.prefs);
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
                let work = monitor_work_area(hwnd);
                let (min_w, min_h) =
                    clamp_rect_to_work_area(sc(860, state.dpi), sc(580, state.dpi), work);
                mmi.ptMinTrackSize = POINT { x: min_w, y: min_h };
                0
            }
            WM_SIZE => {
                state.layout();
                0
            }
            WM_DPICHANGED_MSG => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if new_dpi >= 72 {
                    state.dpi = new_dpi;
                    rebuild_fonts(state);
                    let mut iml0 = state.chk_imls[0];
                    let mut riml0 = state.row_imls[0];
                    apply_listview_theme(
                        state.ctrl.lv_backup,
                        &state.theme,
                        new_dpi,
                        &mut iml0,
                        &mut riml0,
                    );
                    state.chk_imls[0] = iml0;
                    state.row_imls[0] = riml0;
                    let mut iml1 = state.chk_imls[1];
                    let mut riml1 = state.row_imls[1];
                    apply_listview_theme(
                        state.ctrl.lv_restore,
                        &state.theme,
                        new_dpi,
                        &mut iml1,
                        &mut riml1,
                    );
                    state.chk_imls[1] = iml1;
                    state.row_imls[1] = riml1;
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
                    state.layout();
                    crate::theme::force_redraw_tree(hwnd);
                }
                0
            }
            WM_DROPFILES_MSG => {
                if !state.busy {
                    let paths = extract_drop_paths(wparam as HDROP);
                    if !paths.is_empty() {
                        let mut pt: POINT = std::mem::zeroed();
                        let mut lv_rc: RECT = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        GetWindowRect(state.ctrl.lv_backup, &mut lv_rc);
                        let over_bk_lv = state.active_tab == 0
                            && pt.x >= lv_rc.left
                            && pt.x < lv_rc.right
                            && pt.y >= lv_rc.top
                            && pt.y < lv_rc.bottom;
                        if over_bk_lv {
                            let mut added = 0usize;
                            for p in paths {
                                let ps = p.to_string_lossy().to_string();
                                if !state
                                    .backup
                                    .custom
                                    .iter()
                                    .any(|c| c.path.to_string_lossy().eq_ignore_ascii_case(&ps))
                                {
                                    let limit = if p.is_dir() { 500 } else { 10 };
                                    let probe = probe_path(&p, &[], limit);
                                    let badge = probe.format_badge_lang(state.lang);
                                    state.backup.custom.push(CustomChoice {
                                        path: p,
                                        badge,
                                        checked: true,
                                        bytes: probe.bytes,
                                    });
                                    added += 1;
                                }
                            }
                            if added > 0 {
                                state.rebuild_backup_tree();
                                state.append_log(&format!(
                                    "[Drop] Added {added} custom target(s) to Backup Tree"
                                ));
                            }
                        } else if let Some(first) = paths.into_iter().next() {
                            let dir = if first.is_dir() {
                                first
                            } else {
                                first.parent().map_or(first.clone(), |p| p.to_path_buf())
                            };
                            let norm = normalize_backup_target_root(dir);
                            let disp = norm.to_string_lossy().to_string();
                            set_window_text(state.ctrl.edit_root, &disp);
                            state.record_recent_root(&disp);
                            state.append_log(&format!("[Drop] Backup root: {disp}"));
                            state.refresh_snapshots();
                        }
                    }
                }
                0
            }
            WM_ERASEBKGND => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                FillRect(wparam as HDC, &rc, state.theme.br_main);
                1
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                FillRect(hdc, &ps.rcPaint, state.theme.br_main);
                paint_input_frames(hdc, &state.main_input_frames, &state.theme, state.dpi);
                if state.log_drawer_open
                    && state.log_card_rect.right > state.log_card_rect.left
                    && state.log_card_rect.bottom > state.log_card_rect.top
                {
                    draw_rounded_frame(
                        hdc,
                        &state.log_card_rect,
                        state.theme.bg_input,
                        state.theme.border,
                        1,
                        sc(6, state.dpi),
                    );
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MEASUREITEM => {
                let mis = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                measure_fluent_combo_item(mis, state.dpi);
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
                    if state.busy {
                        state.theme.fg_accent
                    } else {
                        state.theme.fg_green
                    }
                } else {
                    state.theme.fg_text
                };
                SetTextColor(hdc, col);
                state.theme.br_main as LRESULT
            }
            WM_CTLCOLOREDIT => {
                let hdc = wparam as HDC;
                SetBkColor(hdc, state.theme.bg_input);
                SetTextColor(hdc, state.theme.fg_text);
                state.theme.br_input as LRESULT
            }
            WM_CTLCOLORLISTBOX => {
                let hdc = wparam as HDC;
                SetBkColor(hdc, state.theme.bg_surface);
                SetTextColor(hdc, state.theme.fg_text);
                state.theme.br_surface as LRESULT
            }
            WM_CTLCOLORBTN => {
                let hdc = wparam as HDC;
                SetBkColor(hdc, state.theme.bg_main);
                SetTextColor(hdc, state.theme.fg_text);
                state.theme.br_main as LRESULT
            }
            WM_DRAWITEM => {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                if dis.CtlType == 3
                /* ODT_COMBOBOX */
                {
                    draw_fluent_combo_item(dis, &state.theme, state.font_ui, state.dpi);
                    return 1;
                }
                let id = dis.CtlID as i32;
                if id == ID_ADV_ENC_CHK {
                    draw_toggle_switch(
                        dis,
                        state.adv.encrypt_enabled,
                        state.theme.bg_surface,
                        &state.theme,
                        state.dpi,
                    );
                } else if id == ID_ADV_MIRROR_CHK {
                    draw_toggle_switch(
                        dis,
                        state.adv.mirror,
                        state.theme.bg_surface,
                        &state.theme,
                        state.dpi,
                    );
                } else {
                    let style = match id {
                        ID_BK_RUN | ID_RS_RUN | ID_ADV_SCHED_SAVE => ButtonStyle::Primary,
                        ID_ADV_DEL_SNAP | ID_CANCEL => ButtonStyle::Danger,
                        ID_BK_FLT_ALL => chip_style(state.backup.filter == BackupFilter::All),
                        ID_BK_FLT_FOUND => chip_style(state.backup.filter == BackupFilter::Found),
                        ID_BK_FLT_SELECTED => {
                            chip_style(state.backup.filter == BackupFilter::Selected)
                        }
                        ID_BK_FLT_BROWSERS => {
                            chip_style(state.backup.filter == BackupFilter::Browsers)
                        }
                        ID_BK_FLT_DEV => chip_style(state.backup.filter == BackupFilter::Dev),
                        ID_BK_FLT_SYSTEM => chip_style(state.backup.filter == BackupFilter::System),
                        ID_BK_FLT_EXTRA => chip_style(state.backup.filter == BackupFilter::Extra),
                        ID_BK_HIDE_MISSING => {
                            if state.backup.hide_missing {
                                ButtonStyle::PillSelected
                            } else {
                                ButtonStyle::Secondary
                            }
                        }
                        ID_HELP_BTN | ID_UPDATE_CHECK | ID_THEME_TOGGLE | ID_LOG_COPY
                        | ID_LOG_CLEAR | ID_LOG_SAVE | ID_BK_SEARCH_CLR | ID_RS_SEARCH_CLR => {
                            ButtonStyle::Ghost
                        }
                        ID_PRIV_BTN => {
                            if state.is_admin {
                                ButtonStyle::BadgeGreen
                            } else {
                                ButtonStyle::BadgeAmber
                            }
                        }
                        ID_LOG_TOGGLE => {
                            if state.has_unread_log_alert && !state.log_drawer_open {
                                ButtonStyle::BadgeAmber
                            } else {
                                ButtonStyle::Secondary
                            }
                        }
                        ID_RS_ENC_DEC => {
                            if state
                                .restore
                                .snapshots
                                .get(state.restore.active)
                                .is_some_and(|s| s.encrypted)
                            {
                                ButtonStyle::BadgeAmber
                            } else {
                                ButtonStyle::Secondary
                            }
                        }
                        _ => ButtonStyle::Secondary,
                    };
                    let outer_bg = if id == ID_PRIV_BTN
                        || id == ID_HELP_BTN
                        || id == ID_UPDATE_CHECK
                        || id == ID_THEME_TOGGLE
                        || id == ID_ROOT_HISTORY
                        || id == ID_ROOT_BROWSE
                        || id == ID_ROOT_OPEN
                        || id == ID_CANCEL
                        || id == ID_LOG_TOGGLE
                        || id == ID_LOG_COPY
                        || id == ID_LOG_CLEAR
                        || id == ID_LOG_SAVE
                    {
                        state.theme.bg_main
                    } else if id == ID_BK_SEARCH_CLR || id == ID_RS_SEARCH_CLR {
                        state.theme.bg_input
                    } else {
                        state.theme.bg_surface
                    };
                    draw_fluent_button(
                        dis,
                        &state.theme,
                        style,
                        is_hwnd_hovered(dis.hwndItem),
                        outer_bg,
                        state.dpi,
                    );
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
                    ID_CANCEL => {
                        if let Some(tok) = &state.active_cancel {
                            tok.cancel();
                            set_enabled(state.ctrl.btn_cancel, false);
                            set_window_text(
                                state.ctrl.lbl_status,
                                tr(state.lang, K::StatusCancelling),
                            );
                        }
                    }
                    ID_PRIV_BTN => state.prompt_relaunch_admin(),
                    ID_LOG_TOGGLE => state.toggle_log_drawer(),
                    ID_HELP_BTN => state.show_help_about(),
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
                            let current = normalize_backup_target_root(clean_root_input(
                                &get_window_text(state.ctrl.edit_root),
                            ));
                            if current.to_string_lossy() != state.restore.last_root {
                                state.refresh_snapshots();
                            }
                        }
                    }
                    ID_ROOT_HISTORY => state.show_recent_roots_menu(),
                    ID_ROOT_BROWSE => {
                        if let Some(dir) =
                            browse_folder(hwnd as isize, tr(state.lang, K::SelectBackupRootTitle))
                        {
                            let s = dir.to_string_lossy().to_string();
                            set_window_text(state.ctrl.edit_root, &s);
                            state.record_recent_root(&s);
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
                    ID_BK_SEARCH if code == EN_CHANGE => {
                        state.update_search_clear_buttons();
                        state.rebuild_backup_tree();
                    }
                    ID_BK_SEARCH_CLR => {
                        set_window_text(state.ctrl.edit_bk_search, "");
                        state.update_search_clear_buttons();
                        state.rebuild_backup_tree();
                        SetFocus(state.ctrl.edit_bk_search);
                    }
                    ID_BK_FLT_ALL => set_backup_filter(state, BackupFilter::All),
                    ID_BK_FLT_FOUND => set_backup_filter(state, BackupFilter::Found),
                    ID_BK_FLT_SELECTED => set_backup_filter(state, BackupFilter::Selected),
                    ID_BK_FLT_BROWSERS => set_backup_filter(state, BackupFilter::Browsers),
                    ID_BK_FLT_DEV => set_backup_filter(state, BackupFilter::Dev),
                    ID_BK_FLT_SYSTEM => set_backup_filter(state, BackupFilter::System),
                    ID_BK_FLT_EXTRA => set_backup_filter(state, BackupFilter::Extra),
                    ID_BK_HIDE_MISSING => {
                        state.backup.hide_missing = !state.backup.hide_missing;
                        InvalidateRect(state.ctrl.btn_bk_hide_missing, std::ptr::null(), 0);
                        state.rebuild_backup_tree();
                    }
                    ID_BK_REC => state.set_all_backup_checks(2),
                    ID_BK_ALL => state.set_all_backup_checks(1),
                    ID_BK_NONE => state.set_all_backup_checks(0),
                    ID_BK_RESCAN => state.trigger_backup_scan(),
                    ID_BK_EXPAND => state.toggle_all_backup_expand(),
                    ID_BK_APPDATA => state.open_appdata_picker(),
                    ID_BK_CUSTOM => state.open_custom_paths_picker(),
                    ID_BK_PROFILES => state.show_profiles_menu(),
                    ID_BK_DRY_RUN => state.run_dry_run_preview(),
                    ID_BK_RUN => state.start_backup(None),
                    ID_RS_COMBO if code == CBN_SELCHANGE => {
                        let idx = SendMessageW(state.ctrl.combo_rs_snap, CB_GETCURSEL, 0, 0);
                        if idx >= 0 {
                            state.restore.active = idx as usize;
                            state.load_active_snapshot_rows();
                        }
                    }
                    ID_RS_SEARCH if code == EN_CHANGE => {
                        state.update_search_clear_buttons();
                        state.rebuild_restore_tree();
                    }
                    ID_RS_SEARCH_CLR => {
                        set_window_text(state.ctrl.edit_rs_search, "");
                        state.update_search_clear_buttons();
                        state.rebuild_restore_tree();
                        SetFocus(state.ctrl.edit_rs_search);
                    }
                    ID_RS_REFRESH => state.refresh_snapshots(),
                    ID_RS_OPEN_SNAP => {
                        if let Some(snap) = state.restore.snapshots.get(state.restore.active) {
                            if snap.snapshot_dir.exists() {
                                open_in_explorer(&snap.snapshot_dir);
                            }
                        }
                    }
                    ID_RS_ENC_DEC => {
                        if let Some(snap) = state.restore.snapshots.get(state.restore.active) {
                            let enc = !snap.encrypted;
                            state.encrypt_or_unlock_selected_snapshot(enc);
                        }
                    }
                    ID_RS_PRE_BACKUP => {
                        let pre_dir = crate::win::appdata_local()
                            .join("RustRestore")
                            .join("PreRestoreBackup");
                        let _ = fs::create_dir_all(&pre_dir);
                        open_in_explorer(&pre_dir);
                    }
                    ID_RS_RESTORABLE => state.set_all_restore_checks(2),
                    ID_RS_ALL => state.set_all_restore_checks(1),
                    ID_RS_NONE => state.set_all_restore_checks(0),
                    ID_RS_EXPAND => state.toggle_all_restore_expand(),
                    ID_RS_VERIFY => state.verify_selected_snapshot(),
                    ID_RS_COMPARE => state.compare_snapshots(),
                    ID_RS_WINGET => state.open_packages_picker(),
                    ID_RS_RUN => state.start_restore(None),
                    ID_ADV_MODE if code == CBN_SELCHANGE => {
                        let idx = SendMessageW(state.ctrl.combo_adv_mode, CB_GETCURSEL, 0, 0);
                        state.adv.incremental = idx == 1;
                        state.update_backup_summary();
                    }
                    ID_ADV_MIRROR_CHK => {
                        state.adv.mirror = !state.adv.mirror;
                        InvalidateRect(state.ctrl.chk_adv_mirror, std::ptr::null(), 1);
                    }
                    ID_ADV_ENC_CHK => {
                        let chk = !state.adv.encrypt_enabled;
                        state.adv.encrypt_enabled = chk;
                        if !chk {
                            state.wipe_secrets();
                        }
                        InvalidateRect(state.ctrl.chk_adv_enc, std::ptr::null(), 1);
                        state.update_advanced_buttons();
                        state.update_backup_summary();
                    }
                    ID_ADV_SET_PW => {
                        let lang = state.lang;
                        if let Some(pw) = prompt_password_dialog(
                            state.chrome(),
                            tr(lang, K::TitleSetPw),
                            tr(lang, K::PromptSetPw),
                            true,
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
                    ID_ADV_SYNC_SEL => state.sync_auto_backup_from_tab(),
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
                                state.chrome(),
                                tr(state.lang, K::TitleAutoLog),
                                tr(state.lang, K::MsgAutoLogMissing),
                                MB_ICONINFORMATION,
                            );
                        }
                    }
                    ID_LOG_COPY => state.copy_log_to_clipboard(),
                    ID_LOG_CLEAR => state.clear_log(),
                    ID_LOG_SAVE => state.save_log_to_file(),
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
                        state.dpi,
                        state.hover_bk_row,
                        (true, true),
                        |row| {
                            state
                                .backup
                                .rows
                                .get(row)
                                .map_or((CellTone::Text, CellTone::Muted), |r| {
                                    (r.col2_tone, r.col3_tone)
                                })
                        },
                    );
                }
                if hdr.idFrom == ID_RS_LIST as usize && hdr.code == NM_CUSTOMDRAW {
                    return handle_listview_customdraw(
                        state.ctrl.lv_restore,
                        lparam,
                        &state.theme,
                        state.dpi,
                        state.hover_rs_row,
                        (true, true),
                        |row| {
                            state
                                .restore
                                .rows
                                .get(row)
                                .map_or((CellTone::Text, CellTone::Muted), |r| {
                                    (r.col2_tone, r.col3_tone)
                                })
                        },
                    );
                }
                if hdr.idFrom == ID_TAB_MODE as usize && hdr.code == TCN_SELCHANGE {
                    let next_tab = SendMessageW(state.ctrl.tab, TCM_GETCURSEL, 0, 0) as i32;
                    switch_to_tab(state, next_tab);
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
                        if let Some(lv_row) = win32::lv_selected_row(state.ctrl.lv_backup) {
                            if let Some(row) = state.backup.rows.get(lv_row).cloned() {
                                let is_exp = match row.kind {
                                    RowKind::BuiltIn(idx) => {
                                        let id = &state.backup.probed[idx].item.id;
                                        if row.path.is_empty() {
                                            state.backup.expanded.contains(id)
                                        } else {
                                            state
                                                .backup
                                                .tree
                                                .get(id)
                                                .and_then(|r| node_at(r, &row.path))
                                                .is_some_and(|n| n.expanded)
                                        }
                                    }
                                    RowKind::AppData(ap_idx) => {
                                        let k =
                                            tree::appdata_tree_key(&state.backup.appdata[ap_idx]);
                                        if row.path.is_empty() {
                                            state.backup.appdata_expanded.contains(&k)
                                        } else {
                                            state
                                                .backup
                                                .appdata_tree
                                                .get(&k)
                                                .and_then(|r| node_at(r, &row.path))
                                                .is_some_and(|n| n.expanded)
                                        }
                                    }
                                    RowKind::Custom(cu_idx) => {
                                        let k = tree::custom_tree_key(
                                            &state.backup.custom[cu_idx].path,
                                        );
                                        if row.path.is_empty() {
                                            state.backup.custom_expanded.contains(&k)
                                        } else {
                                            state
                                                .backup
                                                .custom_tree
                                                .get(&k)
                                                .and_then(|r| node_at(r, &row.path))
                                                .is_some_and(|n| n.expanded)
                                        }
                                    }
                                };
                                if kd.wVKey == VK_RIGHT {
                                    if !is_exp {
                                        state.toggle_backup_expand(lv_row);
                                    } else if state.backup.rows.get(lv_row + 1).is_some_and(|n| {
                                        n.kind == row.kind && n.path.len() > row.path.len()
                                    }) {
                                        lv_select_row(state.ctrl.lv_backup, lv_row + 1);
                                    }
                                } else if kd.wVKey == VK_LEFT {
                                    if is_exp {
                                        state.toggle_backup_expand(lv_row);
                                    } else if !row.path.is_empty() {
                                        if let Some(pr) = find_row_pos(
                                            &state.backup.rows,
                                            row.kind,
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
                        if let Some(lv_row) = win32::lv_hit_row(state.ctrl.lv_backup, pt) {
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
                        if let Some(lv_row) = win32::lv_selected_row(state.ctrl.lv_restore) {
                            if let Some(row) = state.restore.rows.get(lv_row).cloned() {
                                if let RowKind::BuiltIn(idx) = row.kind {
                                    let id = state
                                        .restore
                                        .snapshots
                                        .get(state.restore.active)
                                        .and_then(|s| s.manifest.items.get(idx))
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
                                            } else if state
                                                .restore
                                                .rows
                                                .get(lv_row + 1)
                                                .is_some_and(|n| {
                                                    n.kind == row.kind
                                                        && n.path.len() > row.path.len()
                                                })
                                            {
                                                lv_select_row(state.ctrl.lv_restore, lv_row + 1);
                                            }
                                        } else if kd.wVKey == VK_LEFT {
                                            if is_exp {
                                                state.toggle_restore_expand(lv_row);
                                            } else if !row.path.is_empty() {
                                                if let Some(pr) = find_row_pos(
                                                    &state.restore.rows,
                                                    row.kind,
                                                    &row.path[..row.path.len() - 1],
                                                ) {
                                                    lv_select_row(state.ctrl.lv_restore, pr);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if hdr.code == NM_RCLICK {
                        let mut pt: POINT = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        if let Some(lv_row) = win32::lv_hit_row(state.ctrl.lv_restore, pt) {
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
                        state.chrome(),
                        tr(state.lang, K::MainWindowTitle),
                        tr(state.lang, K::OpRunningMsg),
                        MB_ICONWARNING,
                    );
                    return 0;
                }
                state.persist_ui_prefs();
                state.wipe_secrets();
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
}

#[cfg(test)]
mod tests {
    use super::modal::password_strength_level;
    use super::tree::*;
    use super::win32::clamp_rect_to_work_area;
    use super::*;
    use crate::targets::TreeNode;
    use std::collections::HashSet;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::UI::Controls::{
        LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIR_LABEL, LVITEMW,
        LVM_GETITEMRECT, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVS_REPORT, LVS_SINGLESEL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CHILD, WS_VISIBLE};

    #[test]
    fn chevron_hit_test_tracks_indent_across_tree_depths() {
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
            };
            InitCommonControlsEx(&icc);
            let hinst = GetModuleHandleW(std::ptr::null());
            let cls = to_wide("Static");
            let parent = CreateWindowExW(
                0,
                cls.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                640,
                320,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(
                !parent.is_null(),
                "CreateWindowExW(parent) failed: {}",
                GetLastError()
            );

            let lv_cls = to_wide("SysListView32");
            let lv = CreateWindowExW(
                0,
                lv_cls.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_SINGLESEL,
                0,
                0,
                600,
                260,
                parent,
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!lv.is_null(), "SysListView32 failed: {}", GetLastError());
            let col_w = to_wide("Item");
            let col = LVCOLUMNW {
                mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
                fmt: LVCFMT_LEFT,
                cx: 500,
                pszText: col_w.as_ptr() as *mut u16,
                cchTextMax: 0,
                iSubItem: 0,
                iImage: 0,
                iOrder: 0,
                cxMin: 0,
                cxDefault: 0,
                cxIdeal: 0,
            };
            SendMessageW(lv, LVM_INSERTCOLUMNW, 0, &col as *const _ as LPARAM);

            let labels = [
                "▸  Parent",
                "    ├─ ▸ Level1",
                "       └─ ▸ Level2",
                "    └─ LeafItem",
            ];
            for (idx, txt) in labels.iter().enumerate() {
                let w = to_wide(txt);
                let item = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: idx as i32,
                    iSubItem: 0,
                    state: 0,
                    stateMask: 0,
                    pszText: w.as_ptr() as *mut u16,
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
                SendMessageW(lv, LVM_INSERTITEMW, 0, &item as *const _ as LPARAM);
            }

            let chev_x = |row: usize, txt: &str| -> i32 {
                let mut rc = RECT {
                    left: LVIR_LABEL as i32,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                SendMessageW(
                    lv,
                    LVM_GETITEMRECT,
                    row as WPARAM,
                    &mut rc as *mut _ as LPARAM,
                );
                let b = txt.find('▸').unwrap();
                let pw = to_wide(&txt[..b]);
                rc.left
                    + SendMessageW(
                        lv,
                        windows_sys::Win32::UI::Controls::LVM_GETSTRINGWIDTHW,
                        0,
                        pw.as_ptr() as LPARAM,
                    ) as i32
            };

            let x0 = chev_x(0, labels[0]);
            let x1 = chev_x(1, labels[1]);
            let x2 = chev_x(2, labels[2]);
            assert!(x1 > x0 && x2 > x1);
            assert!(is_chevron_click(lv, 0, 0, POINT { x: x0 + 4, y: 10 }, 96));
            assert!(is_chevron_click(lv, 1, 0, POINT { x: x1 + 4, y: 30 }, 96));
            assert!(!is_chevron_click(lv, 1, 0, POINT { x: x1 + 90, y: 30 }, 96));
            assert!(is_chevron_click(lv, 2, 0, POINT { x: x2 + 4, y: 50 }, 96));
            assert!(!is_chevron_click(lv, 3, 0, POINT { x: x1 + 4, y: 70 }, 96));
            assert!(!is_chevron_click(lv, 1, 1, POINT { x: x1 + 4, y: 30 }, 96));

            DestroyWindow(parent);
        }
    }

    #[test]
    fn expand_all_helpers_detect_collapsed_collapse_recursively_and_restore_selection() {
        let ids = ["a", "b", "c"];
        let expandable = [true, false, true];
        let mut expanded = HashSet::from(["a".to_string()]);
        assert!(has_collapsed_expandable(
            &expandable,
            ids.iter().copied(),
            &expanded
        ));
        expanded.insert("c".to_string());
        assert!(!has_collapsed_expandable(
            &expandable,
            ids.iter().copied(),
            &expanded
        ));

        let mut leaf = TreeNode::leaf("leaf", "leaf.txt", "1 KB", 2);
        leaf.expanded = true;
        let mut parent = TreeNode::leaf("sub", "sub", "1 KB", 1);
        parent.expandable = true;
        parent.expanded = true;
        parent.children.push(leaf);
        let mut list = vec![parent];
        collapse_tree_nodes(&mut list);
        assert!(!list[0].expanded);
        assert!(!list[0].children[0].expanded);

        let rows = vec![
            VisibleRow {
                kind: RowKind::BuiltIn(0),
                path: vec![],
                col2_tone: CellTone::Text,
                col3_tone: CellTone::Muted,
            },
            VisibleRow {
                kind: RowKind::BuiltIn(1),
                path: vec![],
                col2_tone: CellTone::Text,
                col3_tone: CellTone::Muted,
            },
            VisibleRow {
                kind: RowKind::BuiltIn(1),
                path: vec![0, 2],
                col2_tone: CellTone::Text,
                col3_tone: CellTone::Muted,
            },
        ];
        let prev_child = VisibleRow {
            kind: RowKind::BuiltIn(1),
            path: vec![0, 2],
            col2_tone: CellTone::Text,
            col3_tone: CellTone::Muted,
        };
        assert_eq!(pick_row_after_rebuild(&rows, Some(&prev_child)), Some(2));
        let collapsed_child = VisibleRow {
            kind: RowKind::BuiltIn(1),
            path: vec![0, 1],
            col2_tone: CellTone::Text,
            col3_tone: CellTone::Muted,
        };
        assert_eq!(
            pick_row_after_rebuild(&rows, Some(&collapsed_child)),
            Some(1)
        );
    }

    #[test]
    fn tristate_checkbox_and_work_area_and_pw_strength_work() {
        let mut c1 = TreeNode::leaf("k1", "a", "", 1);
        let mut c2 = TreeNode::leaf("k2", "b", "", 1);
        c1.checked = true;
        c2.checked = true;
        let mut root = TreeNode::leaf("r", "Root", "", 0);
        root.expandable = true;
        root.children_loaded = true;
        root.checked = true;
        root.children = vec![c1, c2];
        assert_eq!(compute_node_check_state(&root), 2);
        assert_eq!(compute_parent_check_state(true, Some(&root.children)), 2);

        root.children[1].checked = false;
        assert_eq!(compute_node_check_state(&root), 3);
        assert_eq!(compute_parent_check_state(true, Some(&root.children)), 3);

        root.checked = false;
        assert_eq!(compute_node_check_state(&root), 1);

        let small_work = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 728,
        };
        let (w, h) = clamp_rect_to_work_area(1440, 1020, small_work);
        assert!(w <= 1342 && h <= 704);

        assert_eq!(password_strength_level("12345"), 0);
        assert_eq!(password_strength_level("abcdefgh"), 0);
        assert_eq!(password_strength_level("Abcd1234"), 1);
        assert_eq!(password_strength_level("Abcdef1234"), 2);
        assert_eq!(password_strength_level("Abcdef!@#12345"), 3);
    }

    #[test]
    fn clamp_rect_handles_negative_multimonitor_and_tiny_screens() {
        let neg_monitor = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let (w, h) = clamp_rect_to_work_area(1120, 760, neg_monitor);
        assert_eq!((w, h), (1120, 760));

        let tiny = RECT {
            left: 0,
            top: 0,
            right: 640,
            bottom: 480,
        };
        let (tw, th) = clamp_rect_to_work_area(1400, 1000, tiny);
        assert!(tw <= 616 && th <= 456);
    }

    #[test]
    fn gdi_handle_leak_smoke_test() {
        #[link(name = "user32")]
        extern "system" {
            fn GetGuiResources(
                hprocess: windows_sys::Win32::Foundation::HANDLE,
                uiflags: u32,
            ) -> u32;
        }
        const GR_GDIOBJECTS: u32 = 0;

        unsafe {
            let proc_h = windows_sys::Win32::System::Threading::GetCurrentProcess();
            // Warm up once so any lazily loaded Win32 GDI/comctl tables settle before counting
            {
                let t = Theme::new(true);
                let iml = crate::theme::create_checkbox_imagelist(&t, 96);
                if iml != 0 {
                    windows_sys::Win32::UI::Controls::ImageList_Destroy(iml);
                }
            }
            let before = GetGuiResources(proc_h, GR_GDIOBJECTS);
            for i in 0..200u32 {
                let dark = i % 2 == 0;
                let dpi = match i % 4 {
                    0 => 96,
                    1 => 120,
                    2 => 144,
                    _ => 192,
                };
                let t = Theme::new(dark);
                let iml = crate::theme::create_checkbox_imagelist(&t, dpi);
                let riml = crate::theme::create_row_spacer_imagelist(dpi);
                assert_ne!(iml, 0);
                assert_ne!(riml, 0);
                windows_sys::Win32::UI::Controls::ImageList_Destroy(iml);
                windows_sys::Win32::UI::Controls::ImageList_Destroy(riml);
            }
            let after = GetGuiResources(proc_h, GR_GDIOBJECTS);
            let leaked = after.saturating_sub(before);
            assert!(
                leaked < 10,
                "GDI handle count grew unexpectedly across 200 Theme+ImageList cycles: before={before}, after={after}"
            );
        }
    }

    #[test]
    fn theme_palettes_and_dpi_scaling_and_tristate_unchecked() {
        let dark = Theme::new(true);
        let light = Theme::new(false);
        assert!(dark.dark);
        assert!(!light.dark);
        assert_ne!(dark.bg_main, light.bg_main);
        assert_ne!(dark.fg_text, light.fg_text);

        assert_eq!(super::win32::sc(100, 96), 100);
        assert_eq!(super::win32::sc(100, 120), 125);
        assert_eq!(super::win32::sc(100, 144), 150);

        let mut c1 = TreeNode::leaf("a", "A", "", 1);
        let mut c2 = TreeNode::leaf("b", "B", "", 1);
        c1.checked = false;
        c2.checked = false;
        assert_eq!(
            compute_parent_check_state(true, Some(&[c1.clone(), c2.clone()])),
            3
        );
        assert_eq!(compute_parent_check_state(false, Some(&[c1, c2])), 1);
    }

    #[test]
    fn sc_rounds_smoothly_and_has_floor() {
        assert_eq!(super::win32::sc(0, 144), 0);
        assert_eq!(super::win32::sc(1, 144), 2);
        assert_eq!(super::win32::sc(10, 120), 13);
    }

    #[test]
    fn defer_layout_repositions_controls_across_multiple_parents() {
        use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
        use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CHILD, WS_OVERLAPPEDWINDOW};

        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let static_cls = to_wide("STATIC");
            let empty = to_wide("");
            let root = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                empty.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                800,
                600,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            assert!(!root.is_null());

            let page_a =
                win32::create_ctrl(root, hinst, "STATIC", "", WS_CHILD, 1, std::ptr::null_mut());
            let page_b =
                win32::create_ctrl(root, hinst, "STATIC", "", WS_CHILD, 2, std::ptr::null_mut());
            let top_btn = win32::create_ctrl(
                root,
                hinst,
                "BUTTON",
                "Top",
                WS_CHILD,
                3,
                std::ptr::null_mut(),
            );
            let a_btn = win32::create_ctrl(
                page_a,
                hinst,
                "BUTTON",
                "A",
                WS_CHILD,
                4,
                std::ptr::null_mut(),
            );
            let b_btn = win32::create_ctrl(
                page_b,
                hinst,
                "BUTTON",
                "B",
                WS_CHILD,
                5,
                std::ptr::null_mut(),
            );
            let foot_btn = win32::create_ctrl(
                root,
                hinst,
                "BUTTON",
                "Foot",
                WS_CHILD,
                6,
                std::ptr::null_mut(),
            );
            assert!(!page_a.is_null() && !page_b.is_null());
            assert!(
                !top_btn.is_null() && !a_btn.is_null() && !b_btn.is_null() && !foot_btn.is_null()
            );

            let mut dl = win32::DeferLayout::new(2);
            dl.place(top_btn, 14, 14, 140, 28);
            dl.place(page_a, 20, 80, 740, 420);
            dl.place(page_b, 20, 80, 740, 420);
            dl.place(a_btn, 10, 12, 120, 30);
            dl.place(b_btn, 18, 22, 160, 32);
            dl.place(foot_btn, 14, 520, 110, 30);
            dl.commit();

            let check_rect = |child: HWND, parent: HWND, exp: (i32, i32, i32, i32)| {
                let mut rc: RECT = std::mem::zeroed();
                GetWindowRect(child, &mut rc);
                MapWindowPoints(
                    std::ptr::null_mut(),
                    parent,
                    (&mut rc as *mut RECT).cast(),
                    2,
                );
                assert_eq!(
                    (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
                    exp
                );
            };
            check_rect(top_btn, root, (14, 14, 140, 28));
            check_rect(page_a, root, (20, 80, 740, 420));
            check_rect(page_b, root, (20, 80, 740, 420));
            check_rect(a_btn, page_a, (10, 12, 120, 30));
            check_rect(b_btn, page_b, (18, 22, 160, 32));
            check_rect(foot_btn, root, (14, 520, 110, 30));

            DestroyWindow(root);
        }
    }
}
