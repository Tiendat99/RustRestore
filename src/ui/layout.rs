//! Main window control creation, responsive multi-DPI layout, theming, and language switching.

use std::collections::HashMap;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, InvalidateRect, FW_BOLD, FW_NORMAL, HFONT};
use windows_sys::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX};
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
use crate::i18n::{
    fmt_appdata_btn, fmt_custom_btn, fmt_reinstall_btn, save_ui_lang, tr, Lang, UiPrefs, K,
};
use crate::runner::CustomChoice;
use crate::targets::{
    build_builtin_items, probe_all_lang, probe_item_children_lang, probe_restore_children_lang,
};
use crate::theme::{
    apply_listview_theme, apply_progress_theme, apply_window_dark_mode, force_redraw_tree,
    set_window_theme,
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
    // SAFETY: Frees GDI fonts created by `make_font`.
    unsafe {
        for font in [state.font_ui, state.font_bold, state.font_mono] {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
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
        let extra = [
            c.btn_priv,
            c.btn_help,
            c.btn_update,
            c.btn_theme,
            c.combo_lang,
            c.lbl_root,
            c.edit_root,
            c.btn_history,
            c.btn_browse,
            c.btn_open,
            c.tab,
            c.btn_cancel,
            c.lbl_status,
            c.btn_log_toggle,
            c.btn_log_copy,
            c.btn_log_clear,
            c.btn_log_save,
            c.btn_bk_search_clr,
            c.btn_rs_search_clr,
            c.lv_backup,
            c.lbl_bk_summary,
            c.lbl_rs_snap,
            c.lbl_rs_snap_meta,
            c.combo_rs_snap,
            c.lv_restore,
            c.lbl_rs_summary,
            c.lbl_adv_sync_info,
        ];
        for h in extra
            .into_iter()
            .chain(c.bk_buttons())
            .chain(c.bk_filter_controls())
            .chain(c.rs_buttons())
            .chain(c.adv_controls())
            .chain(c.adv_footer_controls())
            .chain(c.phase3_buttons())
        {
            if !h.is_null() {
                SendMessageW(h, WM_SETFONT, state.font_ui as WPARAM, 1);
            }
        }
        for h in [c.btn_bk_run, c.btn_rs_run]
            .into_iter()
            .chain(c.adv_headers())
        {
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
        SendMessageW(
            c.tab,
            TCM_SETITEMSIZE,
            0,
            (((sc(32, state.dpi) as isize) << 16) | (sc(190, state.dpi) as isize)) as LPARAM,
        );
        SendMessageW(
            c.tab,
            TCM_SETPADDING,
            0,
            (((sc(6, state.dpi) as isize) << 16) | (sc(14, state.dpi) as isize)) as LPARAM,
        );
        InvalidateRect(c.tab, std::ptr::null(), 1);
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

            let lang = self.lang;
            let self_ptr = (self as *mut AppState) as isize;
            let default_root = if !initial_prefs.last_root.trim().is_empty() {
                std::path::PathBuf::from(&initial_prefs.last_root)
            } else {
                resolve_default_backup_root()
            };
            self.backup.hide_missing = initial_prefs.hide_missing;
            self.backup.pending_builtin_ids = initial_prefs.selected_builtin_ids.clone();
            self.backup.pending_appdata = initial_prefs.saved_appdata.clone();
            self.backup.pending_excluded_subkeys = initial_prefs.excluded_subkeys.clone();
            self.backup.profiles = initial_prefs.profiles.clone();
            for p_str in &initial_prefs.saved_custom_paths {
                let p = std::path::PathBuf::from(p_str);
                let limit = if p.is_dir() { 200 } else { 10 };
                let probe = probe_path(&p, &[], limit);
                let badge = probe.format_badge_lang(lang);
                self.backup.custom.push(CustomChoice {
                    path: p,
                    badge,
                    checked: true,
                    bytes: probe.bytes,
                });
            }
            if !default_root.to_string_lossy().starts_with(r"\\") {
                self.cached_root_free = crate::win::disk_free_bytes(&default_root);
            }
            let default_root_str = default_root.to_string_lossy();
            let (hinst, fui, fbold) = (self.hinst, self.font_ui, self.font_bold);
            let mk =
                |parent, cls, txt, st, id, font| create_ctrl(parent, hinst, cls, txt, st, id, font);
            let btn = |p, txt, id| mk(p, "BUTTON", txt, WS_TABSTOP | BS_OWNERDRAW as u32, id, fui);
            let lbl = |p, txt, id| {
                mk(
                    p,
                    "STATIC",
                    txt,
                    SS_LEFT | SS_CENTERIMAGE | SS_NOPREFIX,
                    id,
                    fui,
                )
            };
            let hdr_lbl = |p, txt| {
                mk(
                    p,
                    "STATIC",
                    txt,
                    SS_LEFT | SS_CENTERIMAGE | SS_NOPREFIX,
                    0,
                    fbold,
                )
            };
            let lv_st =
                WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL | LVS_SHAREIMAGELISTS;
            let edit_st = WS_TABSTOP | (ES_LEFT | ES_AUTOHSCROLL) as u32;
            let cb_st = WS_TABSTOP
                | (CBS_OWNERDRAWFIXED | CBS_DROPDOWNLIST | CBS_HASSTRINGS) as u32
                | WS_VSCROLL;
            let log_st =
                WS_VSCROLL | (ES_LEFT | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32;
            let priv_text = tr(
                lang,
                if self.is_admin {
                    K::PrivAdmin
                } else {
                    K::BtnRunAsAdmin
                },
            );

            let c = &mut self.ctrl;
            // Header Row 1
            c.btn_priv = btn(hwnd, priv_text, ID_PRIV_BTN);
            c.btn_help = btn(hwnd, tr(lang, K::BtnHelp), ID_HELP_BTN);
            c.btn_update = btn(hwnd, tr(lang, K::BtnCheckUpdate), ID_UPDATE_CHECK);
            c.btn_theme = btn(hwnd, tr(lang, K::ThemeDark), ID_THEME_TOGGLE);
            c.combo_lang = mk(hwnd, "COMBOBOX", "", cb_st, ID_LANG_COMBO, fui);
            let lang_names: Vec<&str> = Lang::ALL.iter().map(|l| l.native_name()).collect();
            add_combo_items(c.combo_lang, &lang_names, lang.index());

            // Header Row 2
            c.lbl_root = lbl(hwnd, tr(lang, K::BackupFolderLabel), 0);
            c.edit_root = mk(hwnd, "EDIT", &default_root_str, edit_st, ID_ROOT_EDIT, fui);
            set_cue_banner(c.edit_root, tr(lang, K::RootCue));
            c.btn_history = btn(hwnd, tr(lang, K::BtnHistory), ID_ROOT_HISTORY);
            c.btn_browse = btn(hwnd, tr(lang, K::BrowseBtn), ID_ROOT_BROWSE);
            c.btn_open = btn(hwnd, tr(lang, K::OpenBtn), ID_ROOT_OPEN);
            c.tab = mk(hwnd, "SysTabControl32", "", WS_TABSTOP, ID_TAB_MODE, fui);
            SendMessageW(
                c.tab,
                TCM_SETITEMSIZE,
                0,
                (((sc(32, self.dpi) as isize) << 16) | (sc(190, self.dpi) as isize)) as LPARAM,
            );
            SendMessageW(
                c.tab,
                TCM_SETPADDING,
                0,
                (((sc(6, self.dpi) as isize) << 16) | (sc(14, self.dpi) as isize)) as LPARAM,
            );

            let tabs = [
                tr(lang, K::TabBackup),
                tr(lang, K::TabRestore),
                tr(lang, K::TabAdvanced),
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
            let init_tab = initial_prefs.active_tab.clamp(0, 2);
            self.active_tab = init_tab;
            SendMessageW(c.tab, TCM_SETCURSEL, init_tab as WPARAM, 0);

            c.page_bk = create_tab_page(hwnd, hinst, init_tab == 0);
            c.page_rs = create_tab_page(hwnd, hinst, init_tab == 1);
            c.page_adv = create_tab_page(hwnd, hinst, init_tab == 2);
            SetWindowLongPtrW(c.page_bk, GWLP_USERDATA, self_ptr);
            SetWindowLongPtrW(c.page_rs, GWLP_USERDATA, self_ptr);
            SetWindowLongPtrW(c.page_adv, GWLP_USERDATA, self_ptr);
            SetWindowLongPtrW(c.tab, GWLP_USERDATA, self_ptr);
            let orig = SetWindowLongPtrW(
                c.tab,
                GWLP_WNDPROC,
                tab_subclass_proc as *const () as usize as isize,
            );
            self.orig_tab_proc = std::mem::transmute::<isize, WNDPROC>(orig);
            let c = &mut self.ctrl;

            // Tab 0: Backup
            let pb = c.page_bk;
            c.btn_bk_rec = btn(pb, tr(lang, K::BtnRecommended), ID_BK_REC);
            c.btn_bk_all = btn(pb, tr(lang, K::BtnAll), ID_BK_ALL);
            c.btn_bk_none = btn(pb, tr(lang, K::BtnNone), ID_BK_NONE);
            c.btn_bk_rescan = btn(pb, tr(lang, K::BtnRescan), ID_BK_RESCAN);
            c.btn_bk_expand = btn(pb, tr(lang, K::BtnExpandCollapseAll), ID_BK_EXPAND);
            c.edit_bk_search = mk(pb, "EDIT", "", edit_st, ID_BK_SEARCH, fui);
            set_cue_banner(c.edit_bk_search, tr(lang, K::SearchCue));
            c.btn_bk_search_clr = btn(pb, "×", ID_BK_SEARCH_CLR);
            ShowWindow(c.btn_bk_search_clr, SW_HIDE);
            c.btn_bk_flt_all = btn(pb, tr(lang, K::FilterAll), ID_BK_FLT_ALL);
            c.btn_bk_flt_found = btn(pb, tr(lang, K::FilterFound), ID_BK_FLT_FOUND);
            c.btn_bk_flt_selected = btn(pb, tr(lang, K::FilterSelected), ID_BK_FLT_SELECTED);
            c.btn_bk_flt_browsers = btn(pb, tr(lang, K::FilterBrowsers), ID_BK_FLT_BROWSERS);
            c.btn_bk_flt_dev = btn(pb, tr(lang, K::FilterDev), ID_BK_FLT_DEV);
            c.btn_bk_flt_system = btn(pb, tr(lang, K::FilterSystem), ID_BK_FLT_SYSTEM);
            c.btn_bk_flt_extra = btn(pb, tr(lang, K::FilterExtra), ID_BK_FLT_EXTRA);
            c.btn_bk_hide_missing = btn(pb, tr(lang, K::BtnHideMissing), ID_BK_HIDE_MISSING);
            let app_txt = fmt_appdata_btn(lang, 0);
            let cus_txt = fmt_custom_btn(lang, 0);
            c.btn_bk_profiles = btn(pb, tr(lang, K::BtnProfiles), ID_BK_PROFILES);
            c.btn_bk_appdata = btn(pb, &app_txt, ID_BK_APPDATA);
            c.btn_bk_custom = btn(pb, &cus_txt, ID_BK_CUSTOM);
            c.lv_backup = mk(pb, "SysListView32", "", lv_st, ID_BK_LIST, fui);
            let bk_cols = [
                (tr(lang, K::ColBackupItem), 370),
                (tr(lang, K::ColCategory), 110),
                (tr(lang, K::ColDetectedOnC), 165),
                (tr(lang, K::ColRestoreInfoScope), 215),
            ];
            init_listview_columns(c.lv_backup, &bk_cols, self.dpi);
            c.lbl_bk_summary = lbl(pb, "", ID_BK_SUMMARY);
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
            c.lbl_rs_snap = lbl(pr, tr(lang, K::SnapshotLabel), 0);
            c.combo_rs_snap = mk(pr, "COMBOBOX", "", cb_st, ID_RS_COMBO, fui);
            c.edit_rs_search = mk(pr, "EDIT", "", edit_st, ID_RS_SEARCH, fui);
            set_cue_banner(c.edit_rs_search, tr(lang, K::SearchCue));
            c.btn_rs_search_clr = btn(pr, "×", ID_RS_SEARCH_CLR);
            ShowWindow(c.btn_rs_search_clr, SW_HIDE);
            c.btn_rs_refresh = btn(pr, tr(lang, K::BtnRefresh), ID_RS_REFRESH);
            c.lbl_rs_snap_meta = lbl(pr, "", 0);
            c.btn_rs_open_snap = btn(pr, tr(lang, K::BtnOpenFolder), ID_RS_OPEN_SNAP);
            c.btn_rs_enc_dec = btn(pr, tr(lang, K::BtnEncryptSnap), ID_RS_ENC_DEC);
            c.btn_rs_pre_backup = btn(pr, tr(lang, K::BtnPreBackup), ID_RS_PRE_BACKUP);
            c.btn_rs_restorable = btn(pr, tr(lang, K::BtnRestorable), ID_RS_RESTORABLE);
            c.btn_rs_all = btn(pr, tr(lang, K::BtnAll), ID_RS_ALL);
            c.btn_rs_none = btn(pr, tr(lang, K::BtnNone), ID_RS_NONE);
            c.btn_rs_expand = btn(pr, tr(lang, K::BtnExpandCollapseAll), ID_RS_EXPAND);
            c.btn_rs_verify = btn(pr, tr(lang, K::BtnVerifySnap), ID_RS_VERIFY);
            c.btn_rs_compare = btn(pr, tr(lang, K::BtnCompareSnap), ID_RS_COMPARE);
            let wg_txt = fmt_reinstall_btn(lang, 0, 0);
            c.btn_rs_winget = btn(pr, &wg_txt, ID_RS_WINGET);
            c.lv_restore = mk(pr, "SysListView32", "", lv_st, ID_RS_LIST, fui);
            let rs_cols = [
                (tr(lang, K::ColRestoreItem), 370),
                (tr(lang, K::ColCategory), 110),
                (tr(lang, K::ColActionOnApply), 175),
                (tr(lang, K::ColTargetScope), 215),
            ];
            init_listview_columns(c.lv_restore, &rs_cols, self.dpi);
            c.lbl_rs_summary = lbl(pr, "", ID_RS_SUMMARY);
            c.btn_rs_run = mk(
                pr,
                "BUTTON",
                tr(lang, K::BtnRestoreSelected),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                ID_RS_RUN,
                fbold,
            );

            // Tab 2: Advanced
            let pa = c.page_adv;
            c.lbl_adv_hdr_sec = hdr_lbl(pa, tr(lang, K::AdvHdrSecurity));
            c.lbl_adv_mode = lbl(pa, tr(lang, K::BackupModeLabel), 0);
            c.combo_adv_mode = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_MODE, fui);
            add_combo_items(
                c.combo_adv_mode,
                &[tr(lang, K::ModeTimestamped), tr(lang, K::ModeIncremental)],
                usize::from(initial_prefs.incremental),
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
            c.btn_adv_set_pw = btn(pa, tr(lang, K::BtnSetPassword), ID_ADV_SET_PW);
            c.lbl_adv_pw_stat = lbl(pa, tr(lang, K::PwStatOff), 0);
            c.btn_adv_enc_snap = btn(pa, tr(lang, K::BtnEncryptSnap), ID_ADV_ENC_SNAP);
            c.btn_adv_dec_snap = btn(pa, tr(lang, K::BtnDecryptSnap), ID_ADV_DEC_SNAP);
            c.btn_adv_del_snap = btn(pa, tr(lang, K::BtnDeleteSnap), ID_ADV_DEL_SNAP);

            c.lbl_adv_hdr_sched = hdr_lbl(pa, tr(lang, K::AdvHdrSchedule));
            c.lbl_adv_freq = lbl(pa, tr(lang, K::FreqLabel), 0);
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
            c.lbl_adv_time = lbl(pa, tr(lang, K::TimeLabel), 0);
            c.edit_adv_time = mk(pa, "EDIT", "22:00", edit_st, ID_ADV_TIME, fui);
            c.lbl_adv_amode = lbl(pa, tr(lang, K::AutoModeLabel), 0);
            c.combo_adv_amode = mk(pa, "COMBOBOX", "", cb_st, ID_ADV_AUTO_MODE, fui);
            add_combo_items(
                c.combo_adv_amode,
                &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
                0,
            );
            c.lbl_adv_keep = lbl(pa, tr(lang, K::KeepLastLabel), 0);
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
            c.btn_adv_sched_save = btn(pa, tr(lang, K::BtnSaveEnable), ID_ADV_SCHED_SAVE);
            c.btn_adv_sched_run = btn(pa, tr(lang, K::BtnRunNow), ID_ADV_SCHED_RUN);
            c.btn_adv_sched_del = btn(pa, tr(lang, K::BtnDisable), ID_ADV_SCHED_DEL);
            c.lbl_adv_sched_stat = lbl(pa, tr(lang, K::SchedChecking), 0);
            c.lbl_adv_sync_info = lbl(pa, "", 0);
            c.btn_adv_sync_sel = btn(pa, tr(lang, K::BtnSyncFromBackup), ID_ADV_SYNC_SEL);

            c.lbl_adv_hdr_tools = hdr_lbl(pa, tr(lang, K::AdvHdrTools));
            c.lbl_adv_tools = lbl(pa, tr(lang, K::ToolsChecking), 0);
            c.btn_adv_tools_ref = btn(pa, tr(lang, K::BtnRefreshTools), ID_ADV_TOOLS_REF);
            c.btn_adv_open_log = btn(pa, tr(lang, K::BtnOpenAutoLog), ID_ADV_OPEN_LOG);

            // Footer & Collapsible Activity Log Drawer
            c.progress = mk(hwnd, "msctls_progress32", "", PBS_SMOOTH, ID_PROGRESS, fui);
            attach_fluent_progress(c.progress, self_ptr);
            c.btn_cancel = btn(hwnd, tr(lang, K::BtnCancel), ID_CANCEL);
            set_enabled(c.btn_cancel, false);
            c.lbl_status = lbl(hwnd, tr(lang, K::Ready), ID_STATUS);
            c.btn_log_toggle = btn(
                hwnd,
                tr(
                    lang,
                    if self.log_drawer_open {
                        K::BtnLogHide
                    } else {
                        K::BtnLogShow
                    },
                ),
                ID_LOG_TOGGLE,
            );
            c.btn_log_copy = btn(hwnd, tr(lang, K::BtnCopyLog), ID_LOG_COPY);
            c.btn_log_clear = btn(hwnd, tr(lang, K::BtnClearLog), ID_LOG_CLEAR);
            c.btn_log_save = btn(hwnd, tr(lang, K::BtnSaveLog), ID_LOG_SAVE);
            c.edit_log = mk(hwnd, "EDIT", "", log_st, ID_LOG, self.font_mono);
            SendMessageW(c.edit_log, EM_SETLIMITTEXT, 4_000_000, 0);

            attach_fluent_edit(c.edit_root, hwnd);
            attach_fluent_edit(c.edit_bk_search, pb);
            attach_fluent_edit(c.edit_rs_search, pr);
            attach_fluent_edit(c.edit_adv_time, pa);
            attach_fluent_edit(c.edit_log, hwnd);

            for cb in [
                c.combo_lang,
                c.combo_rs_snap,
                c.combo_adv_mode,
                c.combo_adv_freq,
                c.combo_adv_amode,
                c.combo_adv_keep,
            ] {
                attach_fluent_combo(cb, self_ptr);
            }
            for ed in [
                c.edit_root,
                c.edit_bk_search,
                c.edit_rs_search,
                c.edit_adv_time,
                c.edit_log,
            ] {
                set_edit_margins(ed, self.dpi);
            }
            for b in c
                .push_buttons()
                .into_iter()
                .chain(c.bk_filter_controls())
                .chain(c.extra_push_buttons())
                .chain(c.phase3_buttons())
                .chain([c.btn_adv_open_log])
            {
                attach_hover_button(b);
            }
            SetWindowLongPtrW(c.lv_backup, GWLP_USERDATA, self_ptr);
            let obk = SetWindowLongPtrW(
                c.lv_backup,
                GWLP_WNDPROC,
                lv_subclass_proc as *const () as usize as isize,
            );
            SetWindowLongPtrW(c.lv_restore, GWLP_USERDATA, self_ptr);
            let ors = SetWindowLongPtrW(
                c.lv_restore,
                GWLP_WNDPROC,
                lv_subclass_proc as *const () as usize as isize,
            );
            self.orig_lv_procs = [
                std::mem::transmute::<isize, WNDPROC>(obk),
                std::mem::transmute::<isize, WNDPROC>(ors),
            ];
            self.layout();
            self.update_log_drawer_visibility();
            self.apply_theme();
        }
    }

    pub unsafe fn apply_theme(&mut self) {
        let c = &self.ctrl;
        // SAFETY: Applies dark/light DWM attributes and control themes across owned handles.
        unsafe {
            apply_window_dark_mode(self.hwnd, &self.theme);
            set_window_text(
                c.btn_theme,
                tr(
                    self.lang,
                    if self.theme.dark {
                        K::ThemeDark
                    } else {
                        K::ThemeLight
                    },
                ),
            );
            let (lv_bk, lv_rs, pb) = (c.lv_backup, c.lv_restore, c.progress);
            let cbs = [
                c.combo_lang,
                c.combo_rs_snap,
                c.combo_adv_mode,
                c.combo_adv_freq,
                c.combo_adv_amode,
                c.combo_adv_keep,
            ];
            let eds = [
                c.edit_root,
                c.edit_bk_search,
                c.edit_rs_search,
                c.edit_adv_time,
                c.edit_log,
            ];

            let mut iml0 = self.chk_imls[0];
            let mut riml0 = self.row_imls[0];
            apply_listview_theme(lv_bk, &self.theme, self.dpi, &mut iml0, &mut riml0);
            self.chk_imls[0] = iml0;
            self.row_imls[0] = riml0;
            let mut iml1 = self.chk_imls[1];
            let mut riml1 = self.row_imls[1];
            apply_listview_theme(lv_rs, &self.theme, self.dpi, &mut iml1, &mut riml1);
            self.chk_imls[1] = iml1;
            self.row_imls[1] = riml1;

            apply_progress_theme(pb, &self.theme);

            let cb_theme = if self.theme.dark {
                "DarkMode_CFD"
            } else {
                "CFD"
            };
            for cb in cbs {
                set_window_theme(cb, Some(cb_theme));
            }
            let ed_theme = if self.theme.dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            };
            for ed in eds {
                set_window_theme(ed, Some(ed_theme));
            }
            force_redraw_tree(self.hwnd);
        }
    }

    pub unsafe fn switch_language(&mut self, new_lang: Lang) {
        self.lang = new_lang;
        save_ui_lang(new_lang);

        let lang = new_lang;
        let c = &self.ctrl;
        // SAFETY: Updates window/child text and re-translates cached tree nodes cleanly on GUI thread.
        unsafe {
            set_window_text(self.hwnd, tr(lang, K::MainWindowTitle));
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
            set_window_text(c.btn_help, tr(lang, K::BtnHelp));
            set_window_text(c.btn_update, tr(lang, K::BtnCheckUpdate));
            set_window_text(
                c.btn_theme,
                tr(
                    lang,
                    if self.theme.dark {
                        K::ThemeDark
                    } else {
                        K::ThemeLight
                    },
                ),
            );
            set_window_text(c.lbl_root, tr(lang, K::BackupFolderLabel));
            set_cue_banner(c.edit_root, tr(lang, K::RootCue));
            set_window_text(c.btn_history, tr(lang, K::BtnHistory));
            set_window_text(c.btn_browse, tr(lang, K::BrowseBtn));
            set_window_text(c.btn_open, tr(lang, K::OpenBtn));
            tab_set_titles(
                c.tab,
                &[
                    tr(lang, K::TabBackup),
                    tr(lang, K::TabRestore),
                    tr(lang, K::TabAdvanced),
                ],
            );

            // Tab 0
            set_window_text(c.btn_bk_rec, tr(lang, K::BtnRecommended));
            set_window_text(c.btn_bk_all, tr(lang, K::BtnAll));
            set_window_text(c.btn_bk_none, tr(lang, K::BtnNone));
            set_window_text(c.btn_bk_rescan, tr(lang, K::BtnRescan));
            set_window_text(c.btn_bk_expand, tr(lang, K::BtnExpandCollapseAll));
            set_cue_banner(c.edit_bk_search, tr(lang, K::SearchCue));
            set_window_text(c.btn_bk_flt_all, tr(lang, K::FilterAll));
            set_window_text(c.btn_bk_flt_found, tr(lang, K::FilterFound));
            set_window_text(c.btn_bk_flt_selected, tr(lang, K::FilterSelected));
            set_window_text(c.btn_bk_flt_browsers, tr(lang, K::FilterBrowsers));
            set_window_text(c.btn_bk_flt_dev, tr(lang, K::FilterDev));
            set_window_text(c.btn_bk_flt_system, tr(lang, K::FilterSystem));
            set_window_text(c.btn_bk_flt_extra, tr(lang, K::FilterExtra));
            set_window_text(c.btn_bk_hide_missing, tr(lang, K::BtnHideMissing));
            set_window_text(c.btn_bk_profiles, tr(lang, K::BtnProfiles));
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
            set_cue_banner(c.edit_rs_search, tr(lang, K::SearchCue));
            set_window_text(c.btn_rs_refresh, tr(lang, K::BtnRefresh));
            set_window_text(c.btn_rs_open_snap, tr(lang, K::BtnOpenFolder));
            set_window_text(c.btn_rs_pre_backup, tr(lang, K::BtnPreBackup));
            set_window_text(c.btn_rs_restorable, tr(lang, K::BtnRestorable));
            set_window_text(c.btn_rs_all, tr(lang, K::BtnAll));
            set_window_text(c.btn_rs_none, tr(lang, K::BtnNone));
            set_window_text(c.btn_rs_expand, tr(lang, K::BtnExpandCollapseAll));
            set_window_text(c.btn_rs_verify, tr(lang, K::BtnVerifySnap));
            set_window_text(c.btn_rs_compare, tr(lang, K::BtnCompareSnap));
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
            set_window_text(c.lbl_adv_hdr_sec, tr(lang, K::AdvHdrSecurity));
            set_window_text(c.lbl_adv_mode, tr(lang, K::BackupModeLabel));
            let adv_mode_idx = SendMessageW(c.combo_adv_mode, CB_GETCURSEL, 0, 0).max(0) as usize;
            add_combo_items(
                c.combo_adv_mode,
                &[tr(lang, K::ModeTimestamped), tr(lang, K::ModeIncremental)],
                adv_mode_idx,
            );
            set_window_text(c.chk_adv_mirror, tr(lang, K::ChkMirrorSync));
            set_window_text(c.chk_adv_enc, tr(lang, K::ChkEncryptBackups));
            set_window_text(c.btn_adv_set_pw, tr(lang, K::BtnSetPassword));
            set_window_text(c.btn_adv_enc_snap, tr(lang, K::BtnEncryptSnap));
            set_window_text(c.btn_adv_dec_snap, tr(lang, K::BtnDecryptSnap));
            set_window_text(c.btn_adv_del_snap, tr(lang, K::BtnDeleteSnap));

            set_window_text(c.lbl_adv_hdr_sched, tr(lang, K::AdvHdrSchedule));
            set_window_text(c.lbl_adv_freq, tr(lang, K::FreqLabel));
            let freq_idx = SendMessageW(c.combo_adv_freq, CB_GETCURSEL, 0, 0).max(0) as usize;
            add_combo_items(
                c.combo_adv_freq,
                &[
                    tr(lang, K::FreqDaily),
                    tr(lang, K::FreqWeekly),
                    tr(lang, K::FreqOnLogon),
                ],
                freq_idx,
            );
            set_window_text(c.lbl_adv_time, tr(lang, K::TimeLabel));
            set_window_text(c.lbl_adv_amode, tr(lang, K::AutoModeLabel));
            let amode_idx = SendMessageW(c.combo_adv_amode, CB_GETCURSEL, 0, 0).max(0) as usize;
            add_combo_items(
                c.combo_adv_amode,
                &[tr(lang, K::AutoIncRec), tr(lang, K::AutoSnapshot)],
                amode_idx,
            );
            set_window_text(c.lbl_adv_keep, tr(lang, K::KeepLastLabel));
            let keep_idx = SendMessageW(c.combo_adv_keep, CB_GETCURSEL, 0, 0).max(0) as usize;
            add_combo_items(
                c.combo_adv_keep,
                &[
                    tr(lang, K::KeepAll),
                    tr(lang, K::Keep3),
                    tr(lang, K::Keep5),
                    tr(lang, K::Keep10),
                ],
                keep_idx,
            );
            set_window_text(c.btn_adv_sched_save, tr(lang, K::BtnSaveEnable));
            set_window_text(c.btn_adv_sched_run, tr(lang, K::BtnRunNow));
            set_window_text(c.btn_adv_sched_del, tr(lang, K::BtnDisable));
            set_window_text(c.btn_adv_sync_sel, tr(lang, K::BtnSyncFromBackup));
            set_window_text(c.lbl_adv_hdr_tools, tr(lang, K::AdvHdrTools));
            set_window_text(c.btn_adv_tools_ref, tr(lang, K::BtnRefreshTools));
            set_window_text(c.btn_adv_open_log, tr(lang, K::BtnOpenAutoLog));
            set_window_text(c.btn_cancel, tr(lang, K::BtnCancel));
            set_window_text(
                c.btn_log_toggle,
                tr(
                    lang,
                    if self.log_drawer_open {
                        K::BtnLogHide
                    } else {
                        K::BtnLogShow
                    },
                ),
            );
            set_window_text(c.btn_log_copy, tr(lang, K::BtnCopyLog));
            set_window_text(c.btn_log_clear, tr(lang, K::BtnClearLog));
            set_window_text(c.btn_log_save, tr(lang, K::BtnSaveLog));

            if let Some((wg, sc_ok, ch)) = self.adv.tools_status {
                self.set_tools_status_label(wg, sc_ok, ch);
            } else {
                set_window_text(c.lbl_adv_tools, tr(lang, K::ToolsChecking));
            }
            self.trigger_schedule_status_refresh();
            if !self.busy {
                set_window_text(self.ctrl.lbl_status, tr(lang, K::Ready));
            }

            let updated_probed = probe_all_lang(build_builtin_items(), lang);
            if updated_probed.len() == self.backup.probed.len() {
                self.backup.probed = updated_probed;
            }
            let mut bk_new_tree = HashMap::new();
            for p in &self.backup.probed {
                if let Some(old_roots) = self.backup.tree.get(&p.item.id) {
                    let mut states = HashMap::new();
                    collect_node_states(old_roots, &mut states);
                    let mut new_roots = probe_item_children_lang(&p.item, lang);
                    restore_node_states(&mut new_roots, &states, lang);
                    bk_new_tree.insert(p.item.id.clone(), new_roots);
                }
            }
            if !bk_new_tree.is_empty() {
                self.backup.tree = bk_new_tree;
            }
            self.rebuild_backup_tree();

            self.repopulate_snapshot_combo();
            if let Some(snap) = self.restore.snapshots.get(self.restore.active) {
                let mut rs_new_tree = HashMap::new();
                for entry in &snap.manifest.items {
                    if let Some(old_roots) = self.restore.tree.get(&entry.id) {
                        let mut states = HashMap::new();
                        collect_node_states(old_roots, &mut states);
                        let mut new_roots = probe_restore_children_lang(
                            entry,
                            &snap.snapshot_dir.join(&entry.subdir),
                            lang,
                        );
                        restore_node_states(&mut new_roots, &states, lang);
                        rs_new_tree.insert(entry.id.clone(), new_roots);
                    }
                }
                if !rs_new_tree.is_empty() {
                    self.restore.tree = rs_new_tree;
                }
            }
            self.rebuild_restore_tree();

            self.update_advanced_buttons();
            self.layout();
            force_redraw_tree(self.hwnd);
            InvalidateRect(self.ctrl.tab, std::ptr::null(), 1);
        }
    }

    pub unsafe fn layout(&mut self) {
        // SAFETY: Computes proportional coordinates inside live `self.hwnd` and applies them atomically via `DeferLayout`.
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let (w, h, d) = (
                (rc.right - rc.left).max(540),
                (rc.bottom - rc.top).max(460),
                self.dpi,
            );
            let c = &self.ctrl;
            let mut dl = DeferLayout::new(96);
            let fit_w = |ctl: HWND, font: HFONT, min_px: i32, pad_px: i32| -> i32 {
                let txt = get_window_text(ctl);
                (measure_text_width(ctl, font, &txt) + sc(pad_px, d)).max(sc(min_px, d))
            };
            let place_row_dl = |dl: &mut DeferLayout,
                                items: &[(HWND, i32)],
                                mut x: i32,
                                y: i32,
                                h: i32,
                                gap: i32| {
                for &(ctl, bw) in items {
                    dl.place(ctl, x, y, bw, h);
                    x += bw + gap;
                }
            };

            let (pad, row_h, btn_h, gap) = (sc(14, d), sc(28, d), sc(28, d), sc(8, d));
            let b_gap = sc(6, d);
            let ed_inner_h = sc(18, d);
            let ed_y_off = ((row_h - ed_inner_h) / 2).max(2);

            self.main_input_frames.clear();
            self.bk_input_frames.clear();
            self.rs_input_frames.clear();
            self.adv_input_frames.clear();

            // Header Row 1: Clickable Privilege Pill left | Help + Update + Theme + Lang right
            let priv_w = fit_w(c.btn_priv, self.font_ui, 118, 22);
            let help_w = fit_w(c.btn_help, self.font_ui, 68, 20);
            let update_w = fit_w(c.btn_update, self.font_ui, 92, 20);
            let theme_w = fit_w(c.btn_theme, self.font_ui, 98, 20);
            let lang_w = sc(124, d);
            let mut rx = w - pad - lang_w;
            dl.place(c.combo_lang, rx, pad, lang_w, sc(240, d));
            rx -= b_gap + theme_w;
            dl.place(c.btn_theme, rx, pad, theme_w, row_h);
            rx -= b_gap + update_w;
            dl.place(c.btn_update, rx, pad, update_w, row_h);
            rx -= b_gap + help_w;
            dl.place(c.btn_help, rx, pad, help_w, row_h);
            dl.place(
                c.btn_priv,
                pad,
                pad + sc(1, d),
                priv_w.min((rx - pad - gap).max(110)),
                row_h - sc(2, d),
            );

            // Header Row 2: Backup Folder + Fluent Rounded Edit + History + Browse + Open
            let y_r2 = pad + row_h + sc(8, d);
            let lbl_rw = fit_w(c.lbl_root, self.font_ui, 90, 8);
            let hist_w = fit_w(c.btn_history, self.font_ui, 82, 20);
            let browse_w = fit_w(c.btn_browse, self.font_ui, 80, 20);
            let open_w = fit_w(c.btn_open, self.font_ui, 58, 20);
            let edit_rw = (w - pad * 2 - lbl_rw - hist_w - browse_w - open_w - b_gap * 3 - gap)
                .max(sc(160, d));
            let x_er = pad + lbl_rw + gap;
            let x_hs = x_er + edit_rw + b_gap;
            let x_br = x_hs + hist_w + b_gap;
            let x_op = x_br + browse_w + b_gap;
            dl.place(c.lbl_root, pad, y_r2, lbl_rw, row_h);
            self.main_input_frames.push(InputFrame {
                edit: c.edit_root,
                rect: RECT {
                    left: x_er,
                    top: y_r2,
                    right: x_er + edit_rw,
                    bottom: y_r2 + row_h,
                },
                is_search: false,
            });
            dl.place(
                c.edit_root,
                x_er + sc(6, d),
                y_r2 + ed_y_off,
                (edit_rw - sc(12, d)).max(80),
                ed_inner_h,
            );
            dl.place(c.btn_history, x_hs, y_r2, hist_w, row_h);
            dl.place(c.btn_browse, x_br, y_r2, browse_w, row_h);
            dl.place(c.btn_open, x_op, y_r2, open_w, row_h);

            // Footer sizing (collapsible Activity Log Drawer)
            let y_tab = y_r2 + row_h + sc(10, d);
            let bar_h = sc(30, d);
            let log_tb_h = sc(26, d);
            let log_h = sc(116, d);
            let footer_h = if self.log_drawer_open {
                bar_h + sc(8, d) + log_tb_h + sc(4, d) + log_h + sc(8, d)
            } else {
                bar_h + sc(6, d)
            };
            let tab_h = (h - y_tab - footer_h - pad).max(sc(260, d));
            dl.place(c.tab, pad, y_tab, w - pad * 2, tab_h);
            SetWindowPos(
                c.tab,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );

            let mut item0_rc: RECT = std::mem::zeroed();
            let strip_bottom = if SendMessageW(
                c.tab,
                TCM_GETITEMRECT,
                0,
                &mut item0_rc as *mut _ as LPARAM,
            ) != 0
            {
                item0_rc.bottom.max(sc(34, d))
            } else {
                sc(34, d)
            };
            let px = pad + sc(6, d);
            let py = y_tab + strip_bottom + sc(10, d);
            let pw = (w - pad * 2 - sc(12, d)).max(460);
            let ph = (y_tab + tab_h - py - sc(6, d)).max(200);
            for pg in [c.page_bk, c.page_rs, c.page_adv] {
                dl.place(pg, px, py, pw, ph);
            }

            // Tab 0: Backup page
            let m = sc(10, d);
            let iw = pw - m * 2;
            let right = m + iw;
            let act_h = sc(34, d);
            let bk_bar = [
                (c.btn_bk_rec, fit_w(c.btn_bk_rec, self.font_ui, 82, 18)),
                (c.btn_bk_all, fit_w(c.btn_bk_all, self.font_ui, 44, 18)),
                (c.btn_bk_none, fit_w(c.btn_bk_none, self.font_ui, 52, 18)),
                (
                    c.btn_bk_rescan,
                    fit_w(c.btn_bk_rescan, self.font_ui, 80, 18),
                ),
                (
                    c.btn_bk_expand,
                    fit_w(c.btn_bk_expand, self.font_ui, 118, 18),
                ),
            ];
            let left_bk_w: i32 =
                bk_bar.iter().map(|(_, bw)| *bw).sum::<i32>() + b_gap * (bk_bar.len() as i32 - 1);
            let prof_w = fit_w(c.btn_bk_profiles, self.font_ui, 92, 18);
            let custom_w = fit_w(c.btn_bk_custom, self.font_ui, 128, 18);
            let appdata_w = fit_w(c.btn_bk_appdata, self.font_ui, 114, 18);
            let right_bk_w = prof_w + b_gap + custom_w + b_gap + appdata_w;

            place_row_dl(&mut dl, &bk_bar, m, m, btn_h, b_gap);
            dl.place(c.btn_bk_custom, right - custom_w, m, custom_w, btn_h);
            dl.place(
                c.btn_bk_appdata,
                right - custom_w - b_gap - appdata_w,
                m,
                appdata_w,
                btn_h,
            );
            dl.place(
                c.btn_bk_profiles,
                right - custom_w - b_gap - appdata_w - b_gap - prof_w,
                m,
                prof_w,
                btn_h,
            );

            let inline_search_space = iw - left_bk_w - right_bk_w - b_gap * 2;
            let clr_sz = sc(22, d);
            let (srch_x, srch_y, srch_w, y_chips) = if inline_search_space >= sc(145, d) {
                (
                    m + left_bk_w + b_gap,
                    m,
                    inline_search_space,
                    m + btn_h + sc(6, d),
                )
            } else {
                let ys = m + btn_h + sc(6, d);
                (m, ys, iw, ys + btn_h + sc(6, d))
            };
            self.bk_input_frames.push(InputFrame {
                edit: c.edit_bk_search,
                rect: RECT {
                    left: srch_x,
                    top: srch_y,
                    right: srch_x + srch_w,
                    bottom: srch_y + btn_h,
                },
                is_search: true,
            });
            dl.place(
                c.edit_bk_search,
                srch_x + sc(24, d),
                srch_y + ed_y_off,
                (srch_w - sc(26, d) - clr_sz - sc(4, d)).max(60),
                ed_inner_h,
            );
            dl.place(
                c.btn_bk_search_clr,
                srch_x + srch_w - clr_sz - sc(3, d),
                srch_y + ((btn_h - clr_sz) / 2),
                clr_sz,
                clr_sz,
            );

            let chip_h = sc(24, d);
            let chips = [
                (
                    c.btn_bk_flt_all,
                    fit_w(c.btn_bk_flt_all, self.font_ui, 42, 16),
                ),
                (
                    c.btn_bk_flt_found,
                    fit_w(c.btn_bk_flt_found, self.font_ui, 56, 16),
                ),
                (
                    c.btn_bk_flt_selected,
                    fit_w(c.btn_bk_flt_selected, self.font_ui, 64, 16),
                ),
                (
                    c.btn_bk_flt_browsers,
                    fit_w(c.btn_bk_flt_browsers, self.font_ui, 68, 16),
                ),
                (
                    c.btn_bk_flt_dev,
                    fit_w(c.btn_bk_flt_dev, self.font_ui, 44, 16),
                ),
                (
                    c.btn_bk_flt_system,
                    fit_w(c.btn_bk_flt_system, self.font_ui, 58, 16),
                ),
                (
                    c.btn_bk_flt_extra,
                    fit_w(c.btn_bk_flt_extra, self.font_ui, 80, 16),
                ),
            ];
            place_row_dl(&mut dl, &chips, m, y_chips, chip_h, sc(5, d));
            let hide_w = fit_w(c.btn_bk_hide_missing, self.font_ui, 102, 18);
            dl.place(
                c.btn_bk_hide_missing,
                right - hide_w,
                y_chips,
                hide_w,
                chip_h,
            );
            let y_lv_bk = y_chips + chip_h + sc(6, d);

            let lv_bk_h = (ph - m - act_h - sc(8, d) - y_lv_bk).max(100);
            let y_act_bk = y_lv_bk + lv_bk_h + sc(8, d);
            let run_w = fit_w(c.btn_bk_run, self.font_bold, 152, 28);
            let dry_w = fit_w(c.btn_bk_dry_run, self.font_ui, 120, 22);
            dl.place(c.lv_backup, m, y_lv_bk, iw, lv_bk_h);
            dl.place(
                c.lbl_bk_summary,
                m,
                y_act_bk,
                (iw - run_w - dry_w - gap * 2).max(120),
                act_h,
            );
            dl.place(
                c.btn_bk_dry_run,
                right - run_w - b_gap - dry_w,
                y_act_bk + sc(3, d),
                dry_w,
                btn_h,
            );
            dl.place(c.btn_bk_run, right - run_w, y_act_bk, run_w, act_h);

            // Tab 1: Restore page
            let snap_lbl_w = fit_w(c.lbl_rs_snap, self.font_ui, 72, 8);
            let ref_w = fit_w(c.btn_rs_refresh, self.font_ui, 76, 18);
            let rs_search_w = (iw / 4).clamp(sc(150, d), sc(250, d));
            let combo_w = (iw - snap_lbl_w - ref_w - rs_search_w - gap - b_gap * 2).max(160);
            dl.place(c.lbl_rs_snap, m, m, snap_lbl_w, row_h);
            dl.place(
                c.combo_rs_snap,
                m + snap_lbl_w + gap,
                m,
                combo_w,
                sc(220, d),
            );
            let rs_sx = right - ref_w - b_gap - rs_search_w;
            self.rs_input_frames.push(InputFrame {
                edit: c.edit_rs_search,
                rect: RECT {
                    left: rs_sx,
                    top: m,
                    right: rs_sx + rs_search_w,
                    bottom: m + row_h,
                },
                is_search: true,
            });
            dl.place(
                c.edit_rs_search,
                rs_sx + sc(24, d),
                m + ed_y_off,
                (rs_search_w - sc(26, d) - clr_sz - sc(4, d)).max(60),
                ed_inner_h,
            );
            dl.place(
                c.btn_rs_search_clr,
                rs_sx + rs_search_w - clr_sz - sc(3, d),
                m + ((row_h - clr_sz) / 2),
                clr_sz,
                clr_sz,
            );
            dl.place(c.btn_rs_refresh, right - ref_w, m, ref_w, row_h);

            let y_meta = m + row_h + sc(6, d);
            let meta_btn_h = sc(24, d);
            let open_snap_w = fit_w(c.btn_rs_open_snap, self.font_ui, 92, 18);
            let enc_dec_w = fit_w(c.btn_rs_enc_dec, self.font_ui, 114, 18);
            let pre_bak_w = fit_w(c.btn_rs_pre_backup, self.font_ui, 102, 18);
            let right_meta_w = open_snap_w + b_gap + enc_dec_w + b_gap + pre_bak_w;
            dl.place(
                c.lbl_rs_snap_meta,
                m,
                y_meta,
                (iw - right_meta_w - gap).max(160),
                meta_btn_h,
            );
            dl.place(
                c.btn_rs_open_snap,
                right - right_meta_w,
                y_meta,
                open_snap_w,
                meta_btn_h,
            );
            dl.place(
                c.btn_rs_enc_dec,
                right - enc_dec_w - b_gap - pre_bak_w,
                y_meta,
                enc_dec_w,
                meta_btn_h,
            );
            dl.place(
                c.btn_rs_pre_backup,
                right - pre_bak_w,
                y_meta,
                pre_bak_w,
                meta_btn_h,
            );

            let y_rs_bar = y_meta + meta_btn_h + sc(6, d);
            let rs_bar = [
                (
                    c.btn_rs_restorable,
                    fit_w(c.btn_rs_restorable, self.font_ui, 86, 18),
                ),
                (c.btn_rs_all, fit_w(c.btn_rs_all, self.font_ui, 44, 18)),
                (c.btn_rs_none, fit_w(c.btn_rs_none, self.font_ui, 52, 18)),
                (
                    c.btn_rs_expand,
                    fit_w(c.btn_rs_expand, self.font_ui, 118, 18),
                ),
            ];
            place_row_dl(&mut dl, &rs_bar, m, y_rs_bar, btn_h, b_gap);
            let winget_w = fit_w(c.btn_rs_winget, self.font_ui, 168, 20);
            let cmp_w = fit_w(c.btn_rs_compare, self.font_ui, 84, 18);
            let ver_w = fit_w(c.btn_rs_verify, self.font_ui, 78, 18);
            dl.place(c.btn_rs_winget, right - winget_w, y_rs_bar, winget_w, btn_h);
            dl.place(
                c.btn_rs_compare,
                right - winget_w - b_gap - cmp_w,
                y_rs_bar,
                cmp_w,
                btn_h,
            );
            dl.place(
                c.btn_rs_verify,
                right - winget_w - b_gap * 2 - cmp_w - ver_w,
                y_rs_bar,
                ver_w,
                btn_h,
            );

            let y_lv_rs = y_rs_bar + btn_h + sc(8, d);
            let lv_rs_h = (ph - m - act_h - sc(8, d) - y_lv_rs).max(100);
            let y_act_rs = y_lv_rs + lv_rs_h + sc(8, d);
            let apply_w = fit_w(c.btn_rs_run, self.font_bold, 166, 28);
            dl.place(c.lv_restore, m, y_lv_rs, iw, lv_rs_h);
            dl.place(
                c.lbl_rs_summary,
                m,
                y_act_rs,
                (iw - apply_w - gap).max(140),
                act_h,
            );
            dl.place(c.btn_rs_run, right - apply_w, y_act_rs, apply_w, act_h);

            // Tab 2: Advanced (3 Fluent cards)
            let gpad = sc(14, d);
            let gx = m + gpad;
            let gw = iw - gpad * 2;
            let card_gap = sc(10, d);

            let g1_y = 0;
            let g1_h = sc(142, d);
            let r_hdr = g1_y + sc(10, d);
            dl.place(c.lbl_adv_hdr_sec, gx, r_hdr, gw, sc(22, d));
            let r1 = r_hdr + sc(26, d);
            let adv_mode_lw = fit_w(c.lbl_adv_mode, self.font_ui, 92, 8);
            let mirror_w =
                fit_w(c.chk_adv_mirror, self.font_ui, 210, 44).min((gw / 2).max(sc(210, d)));
            let mode_cb_w = (gw - adv_mode_lw - gap * 2 - mirror_w).max(sc(160, d));
            dl.place(c.lbl_adv_mode, gx, r1, adv_mode_lw, row_h);
            dl.place(
                c.combo_adv_mode,
                gx + adv_mode_lw + gap,
                r1,
                mode_cb_w,
                sc(140, d),
            );
            dl.place(
                c.chk_adv_mirror,
                gx + adv_mode_lw + gap * 2 + mode_cb_w,
                r1,
                mirror_w,
                row_h,
            );

            let r2 = r1 + row_h + sc(8, d);
            let pw_btn_w = fit_w(c.btn_adv_set_pw, self.font_ui, 124, 22);
            let chk_w = fit_w(c.chk_adv_enc, self.font_ui, 320, 44)
                .min((gw - pw_btn_w - sc(160, d)).max(sc(310, d)));
            dl.place(c.chk_adv_enc, gx, r2, chk_w, btn_h);
            dl.place(c.btn_adv_set_pw, gx + chk_w + gap, r2, pw_btn_w, btn_h);
            dl.place(
                c.lbl_adv_pw_stat,
                gx + chk_w + pw_btn_w + gap * 2,
                r2,
                (gw - chk_w - pw_btn_w - gap * 2).max(100),
                btn_h,
            );
            let r3 = r2 + btn_h + sc(8, d);
            let snap_bw = ((gw - gap * 2) / 3).min(sc(280, d));
            place_row_dl(
                &mut dl,
                &[
                    (c.btn_adv_enc_snap, snap_bw),
                    (c.btn_adv_dec_snap, snap_bw),
                    (c.btn_adv_del_snap, snap_bw),
                ],
                gx,
                r3,
                btn_h,
                gap,
            );

            let g2_y = g1_y + g1_h + card_gap;
            let g2_h = sc(160, d);
            let s_hdr = g2_y + sc(10, d);
            dl.place(c.lbl_adv_hdr_sched, gx, s_hdr, gw, sc(22, d));
            let s1 = s_hdr + sc(26, d);
            let freq_lw = fit_w(c.lbl_adv_freq, self.font_ui, 72, 8);
            let time_lw = fit_w(c.lbl_adv_time, self.font_ui, 78, 8);
            let keep_lw = fit_w(c.lbl_adv_keep, self.font_ui, 72, 8);
            let freq_cb_w = sc(180, d);
            let time_ed_w = sc(68, d);
            let mut sx = gx;
            dl.place(c.lbl_adv_freq, sx, s1, freq_lw, row_h);
            sx += freq_lw + b_gap;
            dl.place(c.combo_adv_freq, sx, s1, freq_cb_w, sc(140, d));
            sx += freq_cb_w + gap * 2;
            dl.place(c.lbl_adv_time, sx, s1, time_lw, row_h);
            sx += time_lw + b_gap;
            self.adv_input_frames.push(InputFrame {
                edit: c.edit_adv_time,
                rect: RECT {
                    left: sx,
                    top: s1,
                    right: sx + time_ed_w,
                    bottom: s1 + row_h,
                },
                is_search: false,
            });
            dl.place(
                c.edit_adv_time,
                sx + sc(6, d),
                s1 + ed_y_off,
                (time_ed_w - sc(12, d)).max(40),
                ed_inner_h,
            );
            sx += time_ed_w + gap * 2;
            dl.place(c.lbl_adv_keep, sx, s1, keep_lw, row_h);
            sx += keep_lw + b_gap;
            dl.place(
                c.combo_adv_keep,
                sx,
                s1,
                (gx + gw - sx).clamp(sc(104, d), sc(180, d)),
                sc(140, d),
            );

            let s2 = s1 + row_h + sc(8, d);
            let amode_lw = fit_w(c.lbl_adv_amode, self.font_ui, 72, 8);
            let save_w = fit_w(c.btn_adv_sched_save, self.font_ui, 122, 22);
            let run_sched_w = fit_w(c.btn_adv_sched_run, self.font_ui, 88, 18);
            let del_sched_w = fit_w(c.btn_adv_sched_del, self.font_ui, 88, 18);
            let amode_cb_w = (gw - amode_lw - save_w - run_sched_w - del_sched_w - gap * 5)
                .clamp(sc(170, d), sc(280, d));
            dl.place(c.lbl_adv_amode, gx, s2, amode_lw, row_h);
            dl.place(
                c.combo_adv_amode,
                gx + amode_lw + b_gap,
                s2,
                amode_cb_w,
                sc(140, d),
            );
            let bx = gx + amode_lw + b_gap + amode_cb_w + gap * 2;
            place_row_dl(
                &mut dl,
                &[
                    (c.btn_adv_sched_save, save_w),
                    (c.btn_adv_sched_run, run_sched_w),
                    (c.btn_adv_sched_del, del_sched_w),
                ],
                bx,
                s2,
                btn_h,
                b_gap,
            );
            let s3 = s2 + btn_h + sc(8, d);
            dl.place(c.lbl_adv_sched_stat, gx, s3, gw, sc(20, d));
            let s4 = s3 + sc(22, d);
            let sync_w = fit_w(c.btn_adv_sync_sel, self.font_ui, 152, 18);
            dl.place(
                c.lbl_adv_sync_info,
                gx,
                s4 + sc(2, d),
                (gw - sync_w - gap).max(160),
                sc(20, d),
            );
            dl.place(
                c.btn_adv_sync_sel,
                gx + gw - sync_w,
                s4 - sc(2, d),
                sync_w,
                sc(24, d),
            );

            let g3_y = g2_y + g2_h + card_gap;
            let g3_h = (ph - g3_y).max(sc(96, d));
            let t_hdr = g3_y + sc(10, d);
            dl.place(c.lbl_adv_hdr_tools, gx, t_hdr, gw, sc(22, d));
            let t1 = t_hdr + sc(24, d);
            dl.place(c.lbl_adv_tools, gx, t1, gw, sc(20, d));
            let t2 = t1 + sc(24, d);
            place_row_dl(
                &mut dl,
                &[
                    (
                        c.btn_adv_tools_ref,
                        fit_w(c.btn_adv_tools_ref, self.font_ui, 144, 20),
                    ),
                    (
                        c.btn_adv_open_log,
                        fit_w(c.btn_adv_open_log, self.font_ui, 162, 20),
                    ),
                ],
                gx,
                t2,
                btn_h,
                gap,
            );

            // ListView proportional column sizing
            let sb_w = GetSystemMetrics(SM_CXVSCROLL) + sc(2, d);
            let (bk_c1, bk_c2, bk_c3) = (sc(110, d), sc(260, d), sc(210, d));
            let bk_c0 = (iw - bk_c1 - bk_c2 - bk_c3 - sb_w).max(sc(200, d));
            for (idx, cw) in [bk_c0, bk_c1, bk_c2, bk_c3].into_iter().enumerate() {
                SendMessageW(c.lv_backup, LVM_SETCOLUMNWIDTH, idx, cw as LPARAM);
            }

            let (rs_c1, rs_c2, rs_c3) = (sc(110, d), sc(260, d), sc(210, d));
            let rs_c0 = (iw - rs_c1 - rs_c2 - rs_c3 - sb_w).max(sc(200, d));
            for (idx, cw) in [rs_c0, rs_c1, rs_c2, rs_c3].into_iter().enumerate() {
                SendMessageW(c.lv_restore, LVM_SETCOLUMNWIDTH, idx, cw as LPARAM);
            }

            // Bottom Activity Bar: Progress + Cancel + Status + Log Drawer Toggle
            let y_prog = y_tab + tab_h + sc(8, d);
            let prog_w = sc(190, d);
            let cancel_w = fit_w(c.btn_cancel, self.font_ui, 76, 20);
            let log_tog_w = fit_w(c.btn_log_toggle, self.font_ui, 108, 22);
            let x_cancel = pad + prog_w + b_gap;
            let x_stat = x_cancel + cancel_w + gap;
            let x_log_tog = w - pad - log_tog_w;
            let stat_w = (x_log_tog - gap - x_stat).max(100);
            dl.place(c.progress, pad, y_prog + sc(6, d), prog_w, sc(16, d));
            dl.place(c.btn_cancel, x_cancel, y_prog, cancel_w, bar_h);
            dl.place(
                c.lbl_status,
                x_stat,
                y_prog + sc(3, d),
                stat_w,
                bar_h - sc(6, d),
            );
            dl.place(c.btn_log_toggle, x_log_tog, y_prog, log_tog_w, bar_h);

            // Collapsible Activity Log Drawer
            if self.log_drawer_open {
                let y_log_tb = y_prog + bar_h + sc(8, d);
                let save_lw = fit_w(c.btn_log_save, self.font_ui, 82, 18);
                let clr_lw = fit_w(c.btn_log_clear, self.font_ui, 64, 18);
                let copy_lw = fit_w(c.btn_log_copy, self.font_ui, 82, 18);
                let mut lbx = w - pad - save_lw;
                dl.place(c.btn_log_save, lbx, y_log_tb, save_lw, log_tb_h);
                lbx -= b_gap + clr_lw;
                dl.place(c.btn_log_clear, lbx, y_log_tb, clr_lw, log_tb_h);
                lbx -= b_gap + copy_lw;
                dl.place(c.btn_log_copy, lbx, y_log_tb, copy_lw, log_tb_h);

                let y_log = y_log_tb + log_tb_h + sc(4, d);
                let log_hb = (h - y_log - pad).max(48);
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

            self.adv_cards = [
                RECT {
                    left: m,
                    top: g1_y,
                    right: m + iw,
                    bottom: g1_y + g1_h,
                },
                RECT {
                    left: m,
                    top: g2_y,
                    right: m + iw,
                    bottom: g2_y + g2_h,
                },
                RECT {
                    left: m,
                    top: g3_y,
                    right: m + iw,
                    bottom: g3_y + g3_h,
                },
            ];
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
            InvalidateRect(c.page_bk, std::ptr::null(), 0);
            InvalidateRect(c.page_rs, std::ptr::null(), 0);
            InvalidateRect(c.page_adv, std::ptr::null(), 0);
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

    pub unsafe fn update_search_clear_buttons(&self) {
        // SAFETY: Toggles inline `x` clear buttons when search box has text.
        unsafe {
            let bk_has = !get_window_text(self.ctrl.edit_bk_search).trim().is_empty();
            ShowWindow(
                self.ctrl.btn_bk_search_clr,
                if bk_has { SW_SHOW } else { SW_HIDE },
            );
            let rs_has = !get_window_text(self.ctrl.edit_rs_search).trim().is_empty();
            ShowWindow(
                self.ctrl.btn_rs_search_clr,
                if rs_has { SW_SHOW } else { SW_HIDE },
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
