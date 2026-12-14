//! Main window control creation, responsive multi-DPI layout, theming, and language switching.

use std::collections::HashMap;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, InvalidateRect, FW_BOLD, FW_NORMAL, HFONT};
use windows_sys::Win32::System::SystemServices::{SS_CENTER, SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    LVM_SETCOLUMNWIDTH, LVS_REPORT, LVS_SHAREIMAGELISTS, LVS_SHOWSELALWAYS, LVS_SINGLESEL,
    PBS_SMOOTH, TCIF_TEXT, TCITEMW, TCM_GETITEMRECT, TCM_INSERTITEMW, TCM_SETCURSEL,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetSystemMetrics, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    BS_OWNERDRAW, CBS_DROPDOWNLIST, CBS_HASSTRINGS, CBS_OWNERDRAWFIXED, CB_GETCURSEL,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_READONLY, GWLP_USERDATA,
    GWLP_WNDPROC, HWND_BOTTOM, SM_CXVSCROLL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOW, WM_SETFONT, WNDPROC, WS_TABSTOP, WS_VSCROLL,
};

use crate::discovery::resolve_default_backup_root;
use crate::fs_ops::probe_path;
use crate::i18n::{fmt_reinstall_btn, save_ui_lang, tr, weekday_label, Lang, UiPrefs, K};
use crate::runner::CustomChoice;
use crate::targets::{
    build_builtin_items, probe_all_lang, probe_item_children_lang, probe_restore_children_lang,
};
use crate::theme::{
    apply_listview_theme, apply_window_dark_mode, force_redraw_tree, set_window_theme,
};
use crate::win::to_wide;

use super::controls::{
    attach_fluent_combo, attach_fluent_edit, attach_fluent_progress, preferred_ui_font_name,
    InputFrame,
};
use super::state::*;
use super::tree::{collect_node_states, restore_node_states};
use super::win32::{
    add_combo_items, attach_hover_button, create_ctrl, create_tab_page, get_window_text,
    init_listview_columns, lv_set_column_titles, make_font, make_font_named, measure_text_width,
    sc, set_cue_banner, set_edit_margins, set_enabled, set_window_text, tab_set_titles,
    DeferLayout, EM_SETLIMITTEXT, TCM_SETITEMSIZE, TCM_SETPADDING,
};
use super::{lv_subclass_proc, tab_subclass_proc};

pub unsafe fn delete_fonts(state: &AppState) {
    // SAFETY: Frees GDI fonts created by `make_font_named`.
    unsafe {
        for font in [state.font_ui, state.font_bold, state.font_mono] {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
    }
}

pub unsafe fn update_tab_pill_sizes(tab: HWND, font_bold: HFONT, lang: Lang, dpi: u32) {
    // SAFETY: Queries text width for all 3 tabs and resizes segmented pills cleanly so labels never clip.
    unsafe {
        let max_w = [K::TabBackup, K::TabRestore, K::TabAutoBackup]
            .iter()
            .map(|&k| measure_text_width(tab, font_bold, tr(lang, k)))
            .max()
            .unwrap_or(110);
        let tab_w = (max_w + sc(38, dpi)).max(sc(116, dpi));
        SendMessageW(
            tab,
            TCM_SETITEMSIZE,
            0,
            (((sc(32, dpi) as isize) << 16) | (tab_w as isize)) as LPARAM,
        );
        SendMessageW(
            tab,
            TCM_SETPADDING,
            0,
            (((sc(6, dpi) as isize) << 16) | (sc(14, dpi) as isize)) as LPARAM,
        );
        InvalidateRect(tab, std::ptr::null(), 1);
    }
}

pub unsafe fn rebuild_fonts(state: &mut AppState) {
    // SAFETY: Rebuilds UI/bold/Consolas fonts for `state.dpi` and propagates `WM_SETFONT` to all live controls.
    unsafe {
        delete_fonts(state);
        let ui_font = preferred_ui_font_name();
        state.font_ui = make_font_named(ui_font, 9, FW_NORMAL, state.dpi);
        state.font_bold = make_font_named(ui_font, 10, FW_BOLD, state.dpi);
        state.font_mono = make_font("Consolas", 9, FW_NORMAL, state.dpi);

        let c = &state.ctrl;
        for h in c.all_text_controls() {
            if !h.is_null() {
                SendMessageW(h, WM_SETFONT, state.font_ui as WPARAM, 1);
            }
        }
        for h in [
            c.btn_bk_run,
            c.btn_rs_run,
            c.btn_adv_sched_save,
            c.lbl_adv_hdr,
            c.lbl_rs_empty_title,
        ] {
            if !h.is_null() {
                SendMessageW(h, WM_SETFONT, state.font_bold as WPARAM, 1);
            }
        }
        SendMessageW(c.edit_log, WM_SETFONT, state.font_mono as WPARAM, 1);
        for ed in [
            c.edit_root,
            c.edit_bk_search,
            c.edit_rs_search,
            c.edit_adv_time,
            c.edit_log,
        ] {
            set_edit_margins(ed, state.dpi);
        }
        update_tab_pill_sizes(c.tab, state.font_bold, state.lang, state.dpi);
    }
}

impl AppState {
    pub unsafe fn create_controls(&mut self, hwnd: HWND, initial_prefs: &UiPrefs) {
        self.hwnd = hwnd;
        // SAFETY: Called once inside `WM_CREATE` on the GUI thread.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            if dpi > 0 {
                self.dpi = dpi;
            }
            let ui_font = preferred_ui_font_name();
            self.font_ui = make_font_named(ui_font, 9, FW_NORMAL, self.dpi);
            self.font_bold = make_font_named(ui_font, 10, FW_BOLD, self.dpi);
            self.font_mono = make_font("Consolas", 9, FW_NORMAL, self.dpi);

            let fui = self.font_ui;
            let fbold = self.font_bold;
            let fmono = self.font_mono;
            let hinst = self.hinst;
            let lang = self.lang;
            let mut c: Controls = std::mem::zeroed();

            let mk = |parent: HWND, cls: &str, txt: &str, st: u32, id: i32, f: HFONT| {
                create_ctrl(parent, hinst, cls, txt, st, id, f)
            };
            let btn = |parent: HWND, txt: &str, id: i32| {
                mk(
                    parent,
                    "BUTTON",
                    txt,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    id,
                    fui,
                )
            };
            let lbl_mid = |parent: HWND, txt: &str, id: i32| {
                mk(
                    parent,
                    "STATIC",
                    txt,
                    SS_LEFT | SS_NOPREFIX | SS_CENTERIMAGE,
                    id,
                    fui,
                )
            };
            let edit_st = WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32;
            let cb_st = WS_TABSTOP
                | (CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_OWNERDRAWFIXED) as u32
                | WS_VSCROLL;
            let lv_st =
                WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL | LVS_SHAREIMAGELISTS;

            // Header row (minimal 1-row bar)
            let initial_root = if !initial_prefs.last_root.trim().is_empty() {
                initial_prefs.last_root.clone()
            } else {
                resolve_default_backup_root().to_string_lossy().to_string()
            };
            c.lbl_root = lbl_mid(hwnd, tr(lang, K::BackupFolderLabel), 0);
            c.edit_root = mk(hwnd, "EDIT", &initial_root, edit_st, ID_ROOT_EDIT, fui);
            set_cue_banner(c.edit_root, tr(lang, K::RootCue));
            c.btn_history = btn(hwnd, "▾", ID_ROOT_HISTORY);
            c.btn_browse = btn(hwnd, tr(lang, K::BrowseBtn), ID_ROOT_BROWSE);
            c.btn_open = btn(hwnd, tr(lang, K::OpenBtn), ID_ROOT_OPEN);
            c.btn_priv = btn(
                hwnd,
                tr(
                    lang,
                    if self.is_admin {
                        K::PrivAdmin
                    } else {
                        K::BtnRunAsAdmin
                    },
                ),
                ID_PRIV_BTN,
            );
            c.btn_help = btn(hwnd, "?", ID_HELP_BTN);
            c.btn_settings = btn(hwnd, tr(lang, K::BtnSettings), ID_SETTINGS_BTN);

            // Segmented Tab Control + 3 Pages
            c.tab = mk(
                hwnd,
                "SysTabControl32",
                "",
                WS_TABSTOP | windows_sys::Win32::UI::Controls::TCS_FIXEDWIDTH,
                ID_TAB_MODE,
                fbold,
            );
            let tabs = [
                tr(lang, K::TabBackup),
                tr(lang, K::TabRestore),
                tr(lang, K::TabAutoBackup),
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
            update_tab_pill_sizes(c.tab, fbold, lang, self.dpi);
            SendMessageW(c.tab, TCM_SETCURSEL, self.active_tab as WPARAM, 0);

            c.page_bk = create_tab_page(hwnd, hinst, self.active_tab == 0);
            c.page_rs = create_tab_page(hwnd, hinst, self.active_tab == 1);
            c.page_adv = create_tab_page(hwnd, hinst, self.active_tab == 2);

            // Tab 0: Backup (single clean toolbar + list + unified bottom bar)
            let pb = c.page_bk;
            c.edit_bk_search = mk(pb, "EDIT", "", edit_st, ID_BK_SEARCH, fui);
            set_cue_banner(c.edit_bk_search, tr(lang, K::SearchCue));
            c.btn_bk_flt = btn(pb, tr(lang, K::BtnFilterMenu), ID_BK_FLT_MENU);
            c.btn_bk_profiles = btn(pb, tr(lang, K::BtnProfiles), ID_BK_PROFILES);
            c.btn_bk_add = btn(pb, tr(lang, K::BtnAddTarget), ID_BK_ADD_MENU);
            c.btn_bk_more = btn(pb, tr(lang, K::BtnMore), ID_BK_MORE_MENU);
            c.lv_backup = mk(pb, "SysListView32", "", lv_st, ID_BK_LIST, fui);
            let bk_cols = [
                (tr(lang, K::ColBackupItem), 370),
                (tr(lang, K::ColCategory), 110),
                (tr(lang, K::ColDetectedOnC), 155),
                (tr(lang, K::ColRestoreInfoScope), 215),
            ];
            init_listview_columns(c.lv_backup, &bk_cols, self.dpi);
            c.lbl_bk_summary = lbl_mid(pb, "", ID_BK_SUMMARY);
            c.btn_bk_mode = btn(
                pb,
                &format!(
                    "{} ▾",
                    tr(
                        lang,
                        if self.adv.incremental {
                            K::SummaryModeInc
                        } else {
                            K::ModeLabelSnap
                        }
                    )
                ),
                ID_BK_MODE_MENU,
            );
            c.btn_bk_pw = btn(
                pb,
                tr(
                    lang,
                    if self.adv.encrypt_enabled {
                        K::BtnPwSet
                    } else {
                        K::BtnPwOff
                    },
                ),
                ID_BK_PW_BTN,
            );
            c.btn_bk_dry_run = btn(pb, tr(lang, K::BtnDryRun), ID_BK_DRY_RUN);
            c.btn_bk_run = mk(
                pb,
                "BUTTON",
                tr(lang, K::BtnStartBackup),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_BK_RUN,
                fbold,
            );

            // Tab 1: Restore
            let pr = c.page_rs;
            c.lbl_rs_snap = lbl_mid(pr, tr(lang, K::SnapshotLabel), 0);
            c.combo_rs_snap = mk(pr, "COMBOBOX", "", cb_st, ID_RS_COMBO, fui);
            c.btn_rs_refresh = btn(pr, tr(lang, K::BtnRefresh), ID_RS_REFRESH);
            c.btn_rs_snap_menu = btn(pr, tr(lang, K::BtnSnapshotMenu), ID_RS_SNAP_MENU);
            c.lbl_rs_snap_meta = lbl_mid(pr, "", 0);
            c.edit_rs_search = mk(pr, "EDIT", "", edit_st, ID_RS_SEARCH, fui);
            set_cue_banner(c.edit_rs_search, tr(lang, K::SearchCue));
            c.btn_rs_select = btn(pr, tr(lang, K::BtnSelectMenu), ID_RS_SELECT_MENU);
            c.btn_rs_winget = btn(pr, &fmt_reinstall_btn(lang, 0, 0), ID_RS_WINGET);
            ShowWindow(c.btn_rs_winget, SW_HIDE);
            c.lv_restore = mk(pr, "SysListView32", "", lv_st, ID_RS_LIST, fui);
            let rs_cols = [
                (tr(lang, K::ColRestoreItem), 370),
                (tr(lang, K::ColCategory), 110),
                (tr(lang, K::ColActionOnApply), 165),
                (tr(lang, K::ColTargetScope), 215),
            ];
            init_listview_columns(c.lv_restore, &rs_cols, self.dpi);
            c.lbl_rs_empty_title = mk(
                pr,
                "STATIC",
                tr(lang, K::NoSnapshotsFound),
                SS_CENTER | SS_NOPREFIX,
                0,
                fbold,
            );
            c.lbl_rs_empty_hint = mk(
                pr,
                "STATIC",
                tr(lang, K::EmptyRestoreHint),
                SS_CENTER | SS_NOPREFIX,
                0,
                fui,
            );
            c.lbl_rs_summary = lbl_mid(pr, tr(lang, K::NoSnapshotSelected), ID_RS_SUMMARY);
            c.btn_rs_run = mk(
                pr,
                "BUTTON",
                tr(lang, K::BtnRestoreSelected),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_RS_RUN,
                fbold,
            );

            // Tab 2: Auto-Backup (Single Calm Centered Card)
            let pa = c.page_adv;
            c.lbl_adv_hdr = mk(
                pa,
                "STATIC",
                tr(lang, K::CardAutoBackup),
                SS_LEFT | SS_NOPREFIX,
                0,
                fbold,
            );
            c.lbl_adv_sched_stat = lbl_mid(pa, tr(lang, K::SchedChecking), 0);
            c.lbl_adv_freq = lbl_mid(pa, tr(lang, K::FreqLabel), 0);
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
            c.lbl_adv_day = lbl_mid(pa, tr(lang, K::WeekdayLabel), 0);
            c.combo_adv_day = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_DAY, fui);
            let day_labels = [
                weekday_label(lang, 0),
                weekday_label(lang, 1),
                weekday_label(lang, 2),
                weekday_label(lang, 3),
                weekday_label(lang, 4),
                weekday_label(lang, 5),
                weekday_label(lang, 6),
            ];
            add_combo_items(c.combo_adv_day, &day_labels, 0);
            c.lbl_adv_time = lbl_mid(pa, tr(lang, K::TimeLabel), 0);
            c.edit_adv_time = mk(pa, "EDIT", "22:00", edit_st, ID_ADV_TIME, fui);
            SendMessageW(c.edit_adv_time, EM_SETLIMITTEXT, 5, 0);
            c.lbl_adv_amode = lbl_mid(pa, tr(lang, K::AutoModeLabel), 0);
            c.combo_adv_amode = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_AUTO_MODE, fui);
            add_combo_items(
                c.combo_adv_amode,
                &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
                0,
            );
            c.lbl_adv_keep = lbl_mid(pa, tr(lang, K::KeepLastLabel), 0);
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
            c.chk_adv_mirror = mk(
                pa,
                "BUTTON",
                tr(lang, K::ChkMirrorSync),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_ADV_MIRROR_CHK,
                fui,
            );
            c.chk_adv_enc = mk(
                pa,
                "BUTTON",
                tr(lang, K::ChkEncryptBackups),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_ADV_ENC_CHK,
                fui,
            );
            c.lbl_adv_pw_stat = lbl_mid(pa, tr(lang, K::PwStatOff), 0);
            c.lbl_adv_sync_info = lbl_mid(pa, "", 0);
            c.btn_adv_sync_sel = btn(pa, tr(lang, K::BtnSyncFromBackup), ID_ADV_SYNC_SEL);
            c.btn_adv_sched_save = mk(
                pa,
                "BUTTON",
                tr(lang, K::BtnSaveEnable),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_ADV_SCHED_SAVE,
                fbold,
            );
            c.btn_adv_sched_run = btn(pa, tr(lang, K::BtnRunNow), ID_ADV_SCHED_RUN);
            c.btn_adv_sched_del = btn(pa, tr(lang, K::BtnDisable), ID_ADV_SCHED_DEL);
            c.btn_adv_open_log = btn(pa, tr(lang, K::BtnOpenAutoLog), ID_ADV_OPEN_LOG);

            // Bottom Footer & Collapsible Log Drawer
            c.progress = mk(hwnd, "msctls_progress32", "", PBS_SMOOTH, ID_PROGRESS, fui);
            c.btn_cancel = btn(hwnd, tr(lang, K::BtnCancel), ID_CANCEL);
            c.lbl_status = lbl_mid(hwnd, tr(lang, K::Ready), ID_STATUS);
            c.btn_log_toggle = btn(hwnd, tr(lang, K::BtnLogShow), ID_LOG_TOGGLE);
            c.btn_log_copy = btn(hwnd, tr(lang, K::BtnCopyLog), ID_LOG_COPY);
            c.btn_log_clear = btn(hwnd, tr(lang, K::BtnClearLog), ID_LOG_CLEAR);
            c.btn_log_save = btn(hwnd, tr(lang, K::BtnSaveLog), ID_LOG_SAVE);
            c.edit_log = mk(
                hwnd,
                "EDIT",
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY | ES_LEFT) as u32,
                ID_LOG,
                fmono,
            );

            self.ctrl = c;
            set_enabled(self.ctrl.btn_cancel, false);
            for b in self.ctrl.hoverable_buttons() {
                attach_hover_button(b);
            }

            let state_ptr = self as *mut AppState as isize;
            for (ed, host) in [
                (c.edit_root, hwnd),
                (c.edit_bk_search, c.page_bk),
                (c.edit_rs_search, c.page_rs),
                (c.edit_adv_time, c.page_adv),
            ] {
                attach_fluent_edit(ed, host);
                set_edit_margins(ed, self.dpi);
            }
            attach_fluent_edit(c.edit_log, hwnd);
            set_edit_margins(c.edit_log, self.dpi);
            for cb in [
                c.combo_rs_snap,
                c.combo_adv_freq,
                c.combo_adv_day,
                c.combo_adv_amode,
                c.combo_adv_keep,
            ] {
                attach_fluent_combo(cb, state_ptr);
            }
            attach_fluent_progress(c.progress, state_ptr);

            SetWindowLongPtrW(c.tab, GWLP_USERDATA, state_ptr);
            let orig_tab = SetWindowLongPtrW(
                c.tab,
                GWLP_WNDPROC,
                tab_subclass_proc as *const () as usize as isize,
            );
            self.orig_tab_proc = std::mem::transmute::<isize, WNDPROC>(orig_tab);

            for (slot, lv) in [(0usize, c.lv_backup), (1usize, c.lv_restore)] {
                SetWindowLongPtrW(lv, GWLP_USERDATA, state_ptr);
                let orig = SetWindowLongPtrW(
                    lv,
                    GWLP_WNDPROC,
                    lv_subclass_proc as *const () as usize as isize,
                );
                self.orig_lv_procs[slot] = std::mem::transmute::<isize, WNDPROC>(orig);
            }
            for p in [c.page_bk, c.page_rs, c.page_adv] {
                SetWindowLongPtrW(p, GWLP_USERDATA, state_ptr);
            }

            self.backup.hide_missing = initial_prefs.hide_missing;
            self.backup.pending_builtin_ids = initial_prefs.selected_builtin_ids.clone();
            self.backup.pending_appdata = initial_prefs.saved_appdata.clone();
            for (k, list) in &initial_prefs.excluded_subkeys {
                self.backup
                    .pending_excluded_subkeys
                    .insert(k.clone(), list.to_vec());
            }
            self.backup.profiles = initial_prefs.profiles.clone();
            for raw in &initial_prefs.saved_custom_paths {
                let p = std::path::PathBuf::from(raw);
                if p.exists()
                    && !self
                        .backup
                        .custom
                        .iter()
                        .any(|c| c.path.to_string_lossy().eq_ignore_ascii_case(raw))
                {
                    let probe = probe_path(&p, &[], 400);
                    self.backup.custom.push(CustomChoice {
                        path: p,
                        badge: probe.format_badge_lang(lang),
                        checked: true,
                        bytes: probe.bytes,
                    });
                }
            }

            self.apply_theme();
            self.update_log_drawer_visibility();
            self.update_schedule_time_visibility();
            self.layout();
        }
    }

    pub unsafe fn apply_theme(&mut self) {
        let dark = self.theme.dark;
        let t = &self.theme;
        let c = self.ctrl;
        // SAFETY: Applies Fluent Dark/Light colors and ListView imagelist themes across live HWNDs.
        unsafe {
            apply_window_dark_mode(self.hwnd, t);
            set_window_theme(
                c.edit_log,
                Some(if dark {
                    "DarkMode_Explorer"
                } else {
                    "Explorer"
                }),
            );

            for (slot, lv) in [(0usize, c.lv_backup), (1usize, c.lv_restore)] {
                let mut chk = self.chk_imls[slot];
                let mut row = self.row_imls[slot];
                apply_listview_theme(lv, t, self.dpi, &mut chk, &mut row);
                self.chk_imls[slot] = chk;
                self.row_imls[slot] = row;
            }
            for cb in [
                c.combo_rs_snap,
                c.combo_adv_freq,
                c.combo_adv_day,
                c.combo_adv_amode,
                c.combo_adv_keep,
            ] {
                set_window_theme(cb, Some(if dark { "DarkMode_CFD" } else { "Explorer" }));
            }
            force_redraw_tree(self.hwnd);
        }
    }

    pub unsafe fn switch_language(&mut self, new_lang: Lang) {
        if self.lang == new_lang {
            return;
        }
        self.lang = new_lang;
        save_ui_lang(new_lang);

        // SAFETY: Updates all static labels/menus cleanly on GUI thread.
        unsafe {
            let lang = self.lang;
            let c = self.ctrl;
            set_window_text(self.hwnd, tr(lang, K::MainWindowTitle));
            set_window_text(c.lbl_root, tr(lang, K::BackupFolderLabel));
            set_window_text(c.btn_browse, tr(lang, K::BrowseBtn));
            set_window_text(c.btn_open, tr(lang, K::OpenBtn));
            set_window_text(
                c.btn_priv,
                tr(
                    lang,
                    if self.is_admin {
                        K::PrivAdmin
                    } else {
                        K::BtnRunAsAdmin
                    },
                ),
            );
            set_window_text(c.btn_settings, tr(lang, K::BtnSettings));
            tab_set_titles(
                c.tab,
                &[
                    tr(lang, K::TabBackup),
                    tr(lang, K::TabRestore),
                    tr(lang, K::TabAutoBackup),
                ],
            );
            update_tab_pill_sizes(c.tab, self.font_bold, lang, self.dpi);

            // Tab 0
            set_cue_banner(c.edit_bk_search, tr(lang, K::SearchCue));
            set_window_text(c.btn_bk_profiles, tr(lang, K::BtnProfiles));
            set_window_text(c.btn_bk_add, tr(lang, K::BtnAddTarget));
            set_window_text(c.btn_bk_more, tr(lang, K::BtnMore));
            set_window_text(c.btn_bk_dry_run, tr(lang, K::BtnDryRun));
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

            // Tab 1
            set_window_text(c.lbl_rs_snap, tr(lang, K::SnapshotLabel));
            set_window_text(c.btn_rs_refresh, tr(lang, K::BtnRefresh));
            set_window_text(c.btn_rs_snap_menu, tr(lang, K::BtnSnapshotMenu));
            set_cue_banner(c.edit_rs_search, tr(lang, K::SearchCue));
            set_window_text(c.btn_rs_select, tr(lang, K::BtnSelectMenu));
            set_window_text(c.lbl_rs_empty_title, tr(lang, K::NoSnapshotsFound));
            set_window_text(c.lbl_rs_empty_hint, tr(lang, K::EmptyRestoreHint));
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

            // Tab 2
            set_window_text(c.lbl_adv_hdr, tr(lang, K::CardAutoBackup));
            set_window_text(c.lbl_adv_freq, tr(lang, K::FreqLabel));
            let freq_sel = (SendMessageW(c.combo_adv_freq, CB_GETCURSEL, 0, 0) as usize).min(2);
            add_combo_items(
                c.combo_adv_freq,
                &[
                    tr(lang, K::FreqDaily),
                    tr(lang, K::FreqWeekly),
                    tr(lang, K::FreqOnLogon),
                ],
                freq_sel,
            );
            set_window_text(c.lbl_adv_day, tr(lang, K::WeekdayLabel));
            let day_sel = (SendMessageW(c.combo_adv_day, CB_GETCURSEL, 0, 0) as usize).min(6);
            add_combo_items(
                c.combo_adv_day,
                &[
                    weekday_label(lang, 0),
                    weekday_label(lang, 1),
                    weekday_label(lang, 2),
                    weekday_label(lang, 3),
                    weekday_label(lang, 4),
                    weekday_label(lang, 5),
                    weekday_label(lang, 6),
                ],
                day_sel,
            );
            set_window_text(c.lbl_adv_time, tr(lang, K::TimeLabel));
            set_window_text(c.lbl_adv_amode, tr(lang, K::AutoModeLabel));
            let am_sel = (SendMessageW(c.combo_adv_amode, CB_GETCURSEL, 0, 0) as usize).min(1);
            add_combo_items(
                c.combo_adv_amode,
                &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
                am_sel,
            );
            set_window_text(c.lbl_adv_keep, tr(lang, K::KeepLastLabel));
            let keep_sel = (SendMessageW(c.combo_adv_keep, CB_GETCURSEL, 0, 0) as usize).min(3);
            add_combo_items(
                c.combo_adv_keep,
                &[
                    tr(lang, K::KeepAll),
                    tr(lang, K::Keep3),
                    tr(lang, K::Keep5),
                    tr(lang, K::Keep10),
                ],
                keep_sel,
            );
            set_window_text(c.chk_adv_mirror, tr(lang, K::ChkMirrorSync));
            set_window_text(c.chk_adv_enc, tr(lang, K::ChkEncryptBackups));
            set_window_text(c.btn_adv_sync_sel, tr(lang, K::BtnSyncFromBackup));
            set_window_text(c.btn_adv_sched_save, tr(lang, K::BtnSaveEnable));
            set_window_text(c.btn_adv_sched_run, tr(lang, K::BtnRunNow));
            set_window_text(c.btn_adv_sched_del, tr(lang, K::BtnDisable));
            set_window_text(c.btn_adv_open_log, tr(lang, K::BtnOpenAutoLog));

            // Footer
            set_window_text(c.btn_cancel, tr(lang, K::BtnCancel));
            set_window_text(c.btn_log_copy, tr(lang, K::BtnCopyLog));
            set_window_text(c.btn_log_clear, tr(lang, K::BtnClearLog));
            set_window_text(c.btn_log_save, tr(lang, K::BtnSaveLog));
            if !self.busy {
                set_window_text(c.lbl_status, tr(lang, K::Ready));
            }
            self.update_log_drawer_visibility();

            // Rebuild localized dynamic badges/trees
            if !self.backup.probed.is_empty() {
                let mut prev_states: HashMap<String, (bool, bool)> = HashMap::new();
                for roots in self.backup.tree.values() {
                    collect_node_states(roots, &mut prev_states);
                }
                let raw_items: Vec<_> = self.backup.probed.iter().map(|p| p.item.clone()).collect();
                self.backup.probed = probe_all_lang(raw_items, lang);
                for (id, roots) in self.backup.tree.iter_mut() {
                    if let Some(item) = self.backup.probed.iter().find(|p| &p.item.id == id) {
                        let fresh = probe_item_children_lang(&item.item, lang);
                        if !fresh.is_empty() {
                            *roots = fresh;
                            restore_node_states(roots, &prev_states, lang);
                        }
                    }
                }
                let built = build_builtin_items();
                let _ = built;
                self.rebuild_backup_tree();
            }
            for (idx, ap) in self.backup.appdata.iter_mut().enumerate() {
                let _ = idx;
                let base = if ap.scope_roaming {
                    crate::win::appdata_roaming().join(&ap.folder)
                } else {
                    crate::win::appdata_local().join(&ap.folder)
                };
                ap.badge = probe_path(&base, crate::fs_ops::CACHE_DIR_EXCLUDES, 350)
                    .format_badge_lang(lang);
            }
            for cu in &mut self.backup.custom {
                cu.badge = probe_path(&cu.path, &[], 400).format_badge_lang(lang);
            }

            if !self.restore.snapshots.is_empty() {
                self.repopulate_snapshot_combo();
                if let Some(snap) = self.restore.snapshots.get(self.restore.active).cloned() {
                    for (entry_idx, entry) in snap.manifest.items.iter().enumerate() {
                        if let Some(roots) = self.restore.tree.get_mut(&entry.id) {
                            let mut prev_states = HashMap::new();
                            collect_node_states(roots, &mut prev_states);
                            let sub_dir = snap.snapshot_dir.join(&entry.subdir);
                            let fresh = probe_restore_children_lang(entry, &sub_dir, lang);
                            if !fresh.is_empty() {
                                *roots = fresh;
                                restore_node_states(roots, &prev_states, lang);
                            }
                        }
                        let _ = entry_idx;
                    }
                }
                self.rebuild_restore_tree();
            }

            self.update_backup_summary();
            self.update_restore_summary();
            self.update_advanced_buttons();
            self.trigger_schedule_status_refresh();
            self.layout();
            force_redraw_tree(self.hwnd);
        }
    }

    pub unsafe fn layout(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: Repositions all responsive multi-DPI controls inside `self.hwnd` using batched `DeferLayout`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let w = (rc.right - rc.left).max(sc(640, self.dpi));
            let h = (rc.bottom - rc.top).max(sc(460, self.dpi));
            let d = self.dpi;
            let c = self.ctrl;

            let pad = sc(12, d);
            let gap = sc(6, d);
            let btn_h = sc(28, d);
            let ed_in_h = sc(18, d);
            let ed_y_off = ((btn_h - ed_in_h) / 2).max(2);

            let btn_w = |hwnd_ctl: HWND, min_dp: i32| -> i32 {
                let txt = get_window_text(hwnd_ctl);
                let txt_clean = txt.replace("&&", "&");
                let mw = measure_text_width(hwnd_ctl, self.font_ui, &txt_clean);
                (mw + sc(22, d)).max(sc(min_dp, d))
            };
            let lbl_w = |hwnd_ctl: HWND, min_dp: i32| -> i32 {
                let txt = get_window_text(hwnd_ctl);
                (measure_text_width(hwnd_ctl, self.font_ui, &txt) + sc(6, d)).max(sc(min_dp, d))
            };

            let mut dl = DeferLayout::new(64);
            self.main_input_frames.clear();
            self.bk_input_frames.clear();
            self.rs_input_frames.clear();
            self.adv_input_frames.clear();

            // ─── Header row (single airy bar) ───
            let y_hdr = pad;
            let w_set = btn_w(c.btn_settings, 86);
            let w_hlp = sc(30, d);
            let w_adm = btn_w(c.btn_priv, 88).min(sc(185, d));
            let mut rx = w - pad;
            rx -= w_set;
            dl.place(c.btn_settings, rx, y_hdr, w_set, btn_h);
            rx -= gap + w_hlp;
            dl.place(c.btn_help, rx, y_hdr, w_hlp, btn_h);
            rx -= gap + w_adm;
            dl.place(c.btn_priv, rx, y_hdr, w_adm, btn_h);

            let right_lim = rx - sc(10, d);
            let w_root_lbl = lbl_w(c.lbl_root, 78);
            let w_browse = btn_w(c.btn_browse, 74);
            let w_open = btn_w(c.btn_open, 56);
            let x_root_ed = pad + w_root_lbl + gap;
            let root_box_w =
                (right_lim - x_root_ed - gap - w_browse - gap - w_open).max(sc(180, d));
            let hist_w = sc(22, d);

            dl.place(c.lbl_root, pad, y_hdr + sc(4, d), w_root_lbl, sc(20, d));
            self.main_input_frames.push(InputFrame {
                edit: c.edit_root,
                rect: RECT {
                    left: x_root_ed,
                    top: y_hdr,
                    right: x_root_ed + root_box_w,
                    bottom: y_hdr + btn_h,
                },
                is_search: false,
            });
            dl.place(
                c.edit_root,
                x_root_ed + sc(6, d),
                y_hdr + ed_y_off,
                (root_box_w - hist_w - sc(10, d)).max(80),
                ed_in_h,
            );
            dl.place(
                c.btn_history,
                x_root_ed + root_box_w - hist_w - sc(2, d),
                y_hdr + sc(2, d),
                hist_w,
                btn_h - sc(4, d),
            );
            let mut bx = x_root_ed + root_box_w + gap;
            dl.place(c.btn_browse, bx, y_hdr, w_browse, btn_h);
            bx += w_browse + gap;
            dl.place(c.btn_open, bx, y_hdr, w_open, btn_h);

            // ─── Footer + Log Drawer (clamped for 860x580 min size!) ───
            let y_tab = y_hdr + btn_h + sc(8, d);
            let log_hb = if self.log_drawer_open {
                sc(108, d).min((h / 4).max(sc(76, d)))
            } else {
                0
            };
            let log_btn_h = if self.log_drawer_open { sc(24, d) } else { 0 };
            let log_gap = if self.log_drawer_open { sc(6, d) } else { 0 };
            let footer_h = sc(38, d)
                + log_gap
                + log_btn_h
                + if self.log_drawer_open {
                    log_gap + log_hb
                } else {
                    0
                };
            let tab_h = (h - y_tab - footer_h - pad).max(sc(180, d));

            dl.place(c.tab, pad, y_tab, w - pad * 2, tab_h);

            let mut tab_irc: RECT = std::mem::zeroed();
            let strip_h =
                if SendMessageW(c.tab, TCM_GETITEMRECT, 0, &mut tab_irc as *mut _ as LPARAM) != 0 {
                    (tab_irc.bottom + sc(6, d)).max(sc(38, d))
                } else {
                    sc(38, d)
                };
            let px = pad + sc(10, d);
            let py = y_tab + strip_h + sc(6, d);
            let pw = (w - pad * 2 - sc(20, d)).max(240);
            let ph = (tab_h - strip_h - sc(16, d)).max(120);
            for p in [c.page_bk, c.page_rs, c.page_adv] {
                dl.place(p, px, py, pw, ph);
            }

            // ─── Page 0: Backup ───
            {
                let p_pad = sc(4, d);
                let top_y = p_pad;
                let w_more = btn_w(c.btn_bk_more, 74);
                let w_add = btn_w(c.btn_bk_add, 76);
                let w_prof = btn_w(c.btn_bk_profiles, 88);
                let w_flt = btn_w(c.btn_bk_flt, 76);

                let right_cluster = w_flt + gap + w_prof + gap + w_add + gap + w_more;
                let search_w = (pw - p_pad * 2 - right_cluster - gap).clamp(sc(150, d), sc(320, d));
                self.bk_input_frames.push(InputFrame {
                    edit: c.edit_bk_search,
                    rect: RECT {
                        left: p_pad,
                        top: top_y,
                        right: p_pad + search_w,
                        bottom: top_y + btn_h,
                    },
                    is_search: true,
                });
                dl.place(
                    c.edit_bk_search,
                    p_pad + sc(24, d),
                    top_y + ed_y_off,
                    (search_w - sc(46, d)).max(60),
                    ed_in_h,
                );
                let mut tx = p_pad + search_w + gap;
                dl.place(c.btn_bk_flt, tx, top_y, w_flt, btn_h);
                tx += w_flt + gap;
                dl.place(c.btn_bk_profiles, tx, top_y, w_prof, btn_h);
                tx += w_prof + gap;
                dl.place(c.btn_bk_add, tx, top_y, w_add, btn_h);
                dl.place(c.btn_bk_more, pw - p_pad - w_more, top_y, w_more, btn_h);

                let bot_h = sc(32, d);
                let lv_y = top_y + btn_h + sc(8, d);
                let lv_w = (pw - p_pad * 2).max(160);
                let lv_h = (ph - lv_y - bot_h - p_pad - sc(8, d)).max(80);
                dl.place(c.lv_backup, p_pad, lv_y, lv_w, lv_h);

                let vscroll_w = GetSystemMetrics(SM_CXVSCROLL).max(sc(18, d));
                let usable = (lv_w - vscroll_w - sc(6, d)).max(240);
                let c1 = (usable * 14 / 100).clamp(sc(76, d), sc(130, d));
                let c2 = (usable * 17 / 100).clamp(sc(100, d), sc(165, d));
                let c3 = (usable * 23 / 100).clamp(sc(125, d), sc(240, d));
                let c0 = (usable - c1 - c2 - c3).max(sc(180, d));
                SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, 0, c0 as LPARAM);
                SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, 1, c1 as LPARAM);
                SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, 2, c2 as LPARAM);
                SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, 3, c3 as LPARAM);

                let y_bot = lv_y + lv_h + sc(8, d);
                let w_run = btn_w(c.btn_bk_run, 118);
                let w_dry = btn_w(c.btn_bk_dry_run, 78);
                let w_pw = btn_w(c.btn_bk_pw, 96);
                let w_mode = btn_w(c.btn_bk_mode, 92);
                let mut rx = pw - p_pad;
                rx -= w_run;
                dl.place(c.btn_bk_run, rx, y_bot, w_run, bot_h);
                rx -= gap + w_dry;
                dl.place(c.btn_bk_dry_run, rx, y_bot + sc(2, d), w_dry, btn_h);
                rx -= gap + w_pw;
                dl.place(c.btn_bk_pw, rx, y_bot + sc(2, d), w_pw, btn_h);
                rx -= gap + w_mode;
                dl.place(c.btn_bk_mode, rx, y_bot + sc(2, d), w_mode, btn_h);
                dl.place(
                    c.lbl_bk_summary,
                    p_pad,
                    y_bot + sc(6, d),
                    (rx - p_pad - sc(10, d)).max(120),
                    sc(20, d),
                );
            }

            // ─── Page 1: Restore ───
            {
                let p_pad = sc(4, d);
                let y1 = p_pad;
                let w_sn_lbl = lbl_w(c.lbl_rs_snap, 64);
                let w_ref = btn_w(c.btn_rs_refresh, 74);
                let w_smenu = btn_w(c.btn_rs_snap_menu, 96);
                let cb_x = p_pad + w_sn_lbl + gap;
                let cb_w = (pw - p_pad - cb_x - gap - w_ref - gap - w_smenu).max(160);
                dl.place(c.lbl_rs_snap, p_pad, y1 + sc(4, d), w_sn_lbl, sc(20, d));
                dl.place(c.combo_rs_snap, cb_x, y1 + sc(1, d), cb_w, btn_h);
                dl.place(c.btn_rs_refresh, cb_x + cb_w + gap, y1, w_ref, btn_h);
                dl.place(c.btn_rs_snap_menu, pw - p_pad - w_smenu, y1, w_smenu, btn_h);

                let y_meta = y1 + btn_h + sc(4, d);
                dl.place(
                    c.lbl_rs_snap_meta,
                    p_pad,
                    y_meta,
                    (pw - p_pad * 2).max(160),
                    sc(18, d),
                );

                let y2 = y_meta + sc(22, d);
                let w_sel = btn_w(c.btn_rs_select, 84);
                let w_wg = btn_w(c.btn_rs_winget, 130);
                let search_w =
                    (pw - p_pad * 2 - w_sel - w_wg - gap * 2).clamp(sc(150, d), sc(300, d));
                self.rs_input_frames.push(InputFrame {
                    edit: c.edit_rs_search,
                    rect: RECT {
                        left: p_pad,
                        top: y2,
                        right: p_pad + search_w,
                        bottom: y2 + btn_h,
                    },
                    is_search: true,
                });
                dl.place(
                    c.edit_rs_search,
                    p_pad + sc(24, d),
                    y2 + ed_y_off,
                    (search_w - sc(46, d)).max(60),
                    ed_in_h,
                );
                dl.place(c.btn_rs_select, p_pad + search_w + gap, y2, w_sel, btn_h);
                dl.place(c.btn_rs_winget, pw - p_pad - w_wg, y2, w_wg, btn_h);

                let bot_h = sc(32, d);
                let lv_y = y2 + btn_h + sc(8, d);
                let lv_w = (pw - p_pad * 2).max(160);
                let lv_h = (ph - lv_y - bot_h - p_pad - sc(8, d)).max(80);
                dl.place(c.lv_restore, p_pad, lv_y, lv_w, lv_h);

                let empty_w = (lv_w - sc(48, d)).max(200);
                let empty_x = p_pad + (lv_w - empty_w) / 2;
                let empty_y = lv_y + (lv_h - sc(54, d)) / 2;
                dl.place(c.lbl_rs_empty_title, empty_x, empty_y, empty_w, sc(24, d));
                dl.place(
                    c.lbl_rs_empty_hint,
                    empty_x,
                    empty_y + sc(28, d),
                    empty_w,
                    sc(28, d),
                );

                let vscroll_w = GetSystemMetrics(SM_CXVSCROLL).max(sc(18, d));
                let usable = (lv_w - vscroll_w - sc(6, d)).max(240);
                let c1 = (usable * 14 / 100).clamp(sc(76, d), sc(130, d));
                let c2 = (usable * 20 / 100).clamp(sc(110, d), sc(190, d));
                let c3 = (usable * 22 / 100).clamp(sc(125, d), sc(240, d));
                let c0 = (usable - c1 - c2 - c3).max(sc(180, d));
                SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, 0, c0 as LPARAM);
                SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, 1, c1 as LPARAM);
                SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, 2, c2 as LPARAM);
                SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, 3, c3 as LPARAM);

                let y_bot = lv_y + lv_h + sc(8, d);
                let w_run = btn_w(c.btn_rs_run, 134);
                dl.place(c.btn_rs_run, pw - p_pad - w_run, y_bot, w_run, bot_h);
                dl.place(
                    c.lbl_rs_summary,
                    p_pad,
                    y_bot + sc(6, d),
                    (pw - p_pad * 2 - w_run - sc(12, d)).max(120),
                    sc(20, d),
                );
            }

            // ─── Page 2: Auto-Backup (Single Calm Centered Card) ───
            {
                let card_w = (pw - sc(24, d)).min(sc(680, d)).max(sc(420, d));
                let card_x = ((pw - card_w) / 2).max(sc(8, d));
                let card_y = sc(10, d);
                let card_pad = sc(20, d);
                let iw = (card_w - card_pad * 2).max(320);
                let lx = card_x + card_pad;
                let row_h = sc(30, d);
                let row_gap = sc(12, d);

                let mut cy = card_y + sc(18, d);
                dl.place(c.lbl_adv_hdr, lx, cy, iw, sc(22, d));
                cy += sc(26, d);
                dl.place(c.lbl_adv_sched_stat, lx, cy, iw, sc(20, d));
                cy += sc(28, d);

                // Row 1: Frequency + optional Day + Time
                let freq_idx = SendMessageW(c.combo_adv_freq, CB_GETCURSEL, 0, 0);
                let is_weekly = freq_idx == 1;
                let is_logon = freq_idx == 2;
                let wf = lbl_w(c.lbl_adv_freq, 68);
                let w_freq_cb = sc(145, d);
                dl.place(c.lbl_adv_freq, lx, cy + sc(4, d), wf, sc(20, d));
                dl.place(
                    c.combo_adv_freq,
                    lx + wf + gap,
                    cy + sc(1, d),
                    w_freq_cb,
                    btn_h,
                );
                let mut rx1 = lx + wf + gap + w_freq_cb + sc(14, d);

                if is_weekly {
                    let wd = lbl_w(c.lbl_adv_day, 34);
                    let w_day_cb = sc(115, d);
                    dl.place(c.lbl_adv_day, rx1, cy + sc(4, d), wd, sc(20, d));
                    dl.place(
                        c.combo_adv_day,
                        rx1 + wd + gap,
                        cy + sc(1, d),
                        w_day_cb,
                        btn_h,
                    );
                    rx1 += wd + gap + w_day_cb + sc(14, d);
                }
                if !is_logon {
                    let wt = lbl_w(c.lbl_adv_time, 66);
                    let w_tm = sc(68, d);
                    dl.place(c.lbl_adv_time, rx1, cy + sc(4, d), wt, sc(20, d));
                    let tx_box = rx1 + wt + gap;
                    self.adv_input_frames.push(InputFrame {
                        edit: c.edit_adv_time,
                        rect: RECT {
                            left: tx_box,
                            top: cy,
                            right: tx_box + w_tm,
                            bottom: cy + btn_h,
                        },
                        is_search: false,
                    });
                    dl.place(
                        c.edit_adv_time,
                        tx_box + sc(6, d),
                        cy + ed_y_off,
                        w_tm - sc(12, d),
                        ed_in_h,
                    );
                }
                cy += row_h + row_gap;

                // Row 2: Auto Mode + Keep Last
                let wm = lbl_w(c.lbl_adv_amode, 74);
                let wk = lbl_w(c.lbl_adv_keep, 68);
                let w_keep_cb = sc(124, d);
                let w_am_cb = (iw - wm - wk - w_keep_cb - gap * 3 - sc(8, d)).max(sc(160, d));
                dl.place(c.lbl_adv_amode, lx, cy + sc(4, d), wm, sc(20, d));
                dl.place(
                    c.combo_adv_amode,
                    lx + wm + gap,
                    cy + sc(1, d),
                    w_am_cb,
                    btn_h,
                );
                let kx = lx + wm + gap + w_am_cb + sc(12, d);
                dl.place(c.lbl_adv_keep, kx, cy + sc(4, d), wk, sc(20, d));
                dl.place(
                    c.combo_adv_keep,
                    kx + wk + gap,
                    cy + sc(1, d),
                    w_keep_cb,
                    btn_h,
                );
                cy += row_h + row_gap;

                // Row 3: Mirror toggle + Encrypt toggle
                dl.place(c.chk_adv_mirror, lx, cy, iw, sc(24, d));
                cy += sc(28, d);

                let pw_stat_w = lbl_w(c.lbl_adv_pw_stat, 145).min(iw / 2);
                dl.place(c.chk_adv_enc, lx, cy, iw - pw_stat_w - gap, sc(24, d));
                dl.place(
                    c.lbl_adv_pw_stat,
                    lx + iw - pw_stat_w,
                    cy + sc(2, d),
                    pw_stat_w,
                    sc(20, d),
                );
                cy += sc(32, d);

                // Row 4: Sync live targets strip
                let w_sync = btn_w(c.btn_adv_sync_sel, 146);
                dl.place(
                    c.lbl_adv_sync_info,
                    lx,
                    cy + sc(4, d),
                    (iw - w_sync - gap).max(120),
                    sc(20, d),
                );
                dl.place(c.btn_adv_sync_sel, lx + iw - w_sync, cy, w_sync, btn_h);
                cy += row_h + sc(14, d);

                // Row 5: Action buttons
                let w_save = btn_w(c.btn_adv_sched_save, 122);
                let w_run = btn_w(c.btn_adv_sched_run, 88);
                let w_dis = btn_w(c.btn_adv_sched_del, 84);
                let w_log = btn_w(c.btn_adv_open_log, 112);
                let mut bx = lx;
                dl.place(c.btn_adv_sched_save, bx, cy, w_save, sc(30, d));
                bx += w_save + gap;
                dl.place(c.btn_adv_sched_run, bx, cy + 1, w_run, btn_h);
                bx += w_run + gap;
                dl.place(c.btn_adv_sched_del, bx, cy + 1, w_dis, btn_h);
                dl.place(c.btn_adv_open_log, lx + iw - w_log, cy + 1, w_log, btn_h);

                self.adv_card = RECT {
                    left: card_x,
                    top: card_y,
                    right: card_x + card_w,
                    bottom: (cy + sc(30, d) + sc(18, d)).min(ph - sc(8, d)),
                };
            }

            // ─── Footer & Collapsible Log Drawer ───
            let y_ft = y_tab + tab_h + sc(8, d);
            let pb_h = sc(8, d);
            dl.place(c.progress, pad, y_ft, (w - pad * 2).max(120), pb_h);

            let y_st = y_ft + pb_h + sc(6, d);
            let w_cancel = btn_w(c.btn_cancel, 72);
            let w_log_tog = btn_w(c.btn_log_toggle, 98);
            dl.place(c.btn_cancel, pad, y_st, w_cancel, sc(24, d));
            dl.place(
                c.btn_log_toggle,
                w - pad - w_log_tog,
                y_st,
                w_log_tog,
                sc(24, d),
            );
            dl.place(
                c.lbl_status,
                pad + w_cancel + sc(10, d),
                y_st + sc(2, d),
                (w - pad * 2 - w_cancel - w_log_tog - sc(20, d)).max(100),
                sc(20, d),
            );

            if self.log_drawer_open {
                let y_tools = y_st + sc(24, d) + log_gap;
                let w_cp = btn_w(c.btn_log_copy, 74);
                let w_cl = btn_w(c.btn_log_clear, 74);
                let w_sv = btn_w(c.btn_log_save, 84);
                let mut lx = pad;
                dl.place(c.btn_log_copy, lx, y_tools, w_cp, log_btn_h);
                lx += w_cp + gap;
                dl.place(c.btn_log_clear, lx, y_tools, w_cl, log_btn_h);
                lx += w_cl + gap;
                dl.place(c.btn_log_save, lx, y_tools, w_sv, log_btn_h);

                let y_log = y_tools + log_btn_h + log_gap;
                self.log_card_rect = RECT {
                    left: pad,
                    top: y_log,
                    right: w - pad,
                    bottom: y_log + log_hb,
                };
                dl.place(
                    c.edit_log,
                    pad + sc(6, d),
                    y_log + sc(6, d),
                    (w - pad * 2 - sc(12, d)).max(120),
                    (log_hb - sc(12, d)).max(36),
                );
            } else {
                self.log_card_rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
            }

            dl.commit();
            SetWindowPos(
                c.tab,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
            InvalidateRect(c.page_bk, std::ptr::null(), 0);
            InvalidateRect(c.page_rs, std::ptr::null(), 0);
            InvalidateRect(c.page_adv, std::ptr::null(), 0);
        }
    }

    pub unsafe fn update_schedule_time_visibility(&self) {
        let c = self.ctrl;
        // SAFETY: Toggles Day dropdown (Weekly only) and Time box (Daily/Weekly) cleanly on GUI thread.
        unsafe {
            let freq_idx = SendMessageW(c.combo_adv_freq, CB_GETCURSEL, 0, 0);
            let show_day = if freq_idx == 1 { SW_SHOW } else { SW_HIDE };
            let show_time = if freq_idx != 2 { SW_SHOW } else { SW_HIDE };
            ShowWindow(c.lbl_adv_day, show_day);
            ShowWindow(c.combo_adv_day, show_day);
            ShowWindow(c.lbl_adv_time, show_time);
            ShowWindow(c.edit_adv_time, show_time);
            set_enabled(c.edit_adv_time, !self.busy && freq_idx != 2);
            let am_idx = SendMessageW(c.combo_adv_amode, CB_GETCURSEL, 0, 0);
            set_enabled(c.chk_adv_mirror, !self.busy && am_idx == 0);
        }
    }

    pub unsafe fn update_log_drawer_visibility(&self) {
        let cmd = if self.log_drawer_open {
            SW_SHOW
        } else {
            SW_HIDE
        };
        let c = &self.ctrl;
        // SAFETY: Shows/hides Activity Log controls cleanly on the GUI thread.
        unsafe {
            for ctl in [c.btn_log_copy, c.btn_log_clear, c.btn_log_save, c.edit_log] {
                ShowWindow(ctl, cmd);
            }
            set_window_text(
                c.btn_log_toggle,
                tr(
                    self.lang,
                    if self.log_drawer_open {
                        K::BtnLogHide
                    } else {
                        K::BtnLogShow
                    },
                ),
            );
        }
    }

    pub unsafe fn update_tab_visibility(&self) {
        let c = &self.ctrl;
        // SAFETY: Toggles visibility of the 3 tab container pages on the GUI thread.
        unsafe {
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
        }
    }
}
