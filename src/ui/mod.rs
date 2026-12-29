//! GPUI desktop application entrypoint, keyboard shortcuts, worker async relay, and lifecycle.

mod actions;
mod modals;
mod profiles;
mod state;
mod tree;
mod views;

use std::sync::{mpsc, Arc};

use anyhow::Result;
use gpui_kit::assets::AllAssets;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, Root, TitleBar, VirtualListScrollHandle, WindowExt as _};
use gpui_kit::gpui::{
    actions, point, px, size, App, AppContext as _, Bounds, Context, Image, ImageFormat,
    KeyBinding, Pixels, Window, WindowBounds, WindowOptions,
};

use crate::discovery::{clean_root_input, resolve_default_backup_root};
use crate::fs_ops::{probe_path, CACHE_DIR_EXCLUDES};
use crate::i18n::{detect_system_lang, load_ui_prefs, tr, Lang, K};
use crate::runner::{
    normalize_backup_target_root, spawn_appdata_scan_worker, CustomChoice, WorkerEvent,
};
use crate::theme::apply_gpui_theme;
use crate::win::is_admin;

use state::{AdvancedData, BackupData, RestoreData, RustRestoreApp, SelectOption};

actions!(
    rust_restore,
    [
        FocusSearch,
        SwitchTab1,
        SwitchTab2,
        SwitchTab3,
        RefreshTab,
        ToggleLogDrawer,
        ClearLogShortcut,
        CancelActiveOp,
        OpenHelp
    ]
);

impl RustRestoreApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = load_ui_prefs();
        let lang = Lang::from_code(&prefs.language).unwrap_or_else(detect_system_lang);
        let admin = is_admin();

        let (sync_tx, sync_rx) = mpsc::channel::<WorkerEvent>();
        let (async_tx, async_rx) = async_channel::unbounded::<WorkerEvent>();
        std::thread::Builder::new()
            .name("worker-relay".to_string())
            .spawn(move || {
                while let Ok(ev) = sync_rx.recv() {
                    if async_tx.send_blocking(ev).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn worker relay thread");

        let root_default = if prefs.last_root.trim().is_empty() {
            resolve_default_backup_root()
        } else {
            normalize_backup_target_root(clean_root_input(&prefs.last_root))
        };
        let root_str = root_default.to_string_lossy().to_string();

        let edit_root = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, K::RootCue))
                .default_value(root_str.clone())
        });
        let edit_bk_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, K::SearchCue)));
        let edit_rs_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, K::SearchCue)));
        let edit_adv_time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("22:00")
                .default_value("22:00")
        });

        let select_rs_snap = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SelectOption>::new()),
                None,
                window,
                cx,
            )
        });
        let select_adv_freq = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SelectOption>::new()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let select_adv_day = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SelectOption>::new()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let select_adv_amode = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SelectOption>::new()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let select_adv_keep = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SelectOption>::new()),
                Some(IndexPath::new(2)),
                window,
                cx,
            )
        });

        cx.subscribe_in(&edit_root, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.trigger_snapshots_refresh(cx);
            }
        })
        .detach();

        cx.subscribe_in(
            &edit_bk_search,
            window,
            |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.rebuild_backup_tree(cx);
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &edit_rs_search,
            window,
            |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.rebuild_restore_tree(cx);
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &select_rs_snap,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<SelectOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    if *idx < this.restore.snapshots.len() && this.restore.active != *idx {
                        this.restore.active = *idx;
                        this.load_active_snapshot_rows(cx);
                        cx.notify();
                    }
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &select_adv_freq,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<SelectOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    this.adv.freq_idx = *idx;
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &select_adv_day,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<SelectOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    this.adv.weekly_day = (*idx).min(6) as u8;
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &select_adv_amode,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<SelectOption>>, win, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    this.adv.amode_idx = (*idx).min(1);
                    this.adv.incremental = this.adv.amode_idx == 0;
                    if !this.adv.incremental {
                        this.adv.mirror = false;
                    }
                    this.refresh_backup_summary();
                    this.persist_ui_prefs(Some(win), cx);
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &select_adv_keep,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<SelectOption>>, _, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    this.adv.keep_idx = *idx;
                    cx.notify();
                }
            },
        )
        .detach();

        let custom_paths_to_probe: Vec<std::path::PathBuf> = prefs
            .saved_custom_paths
            .iter()
            .filter(|raw| !raw.trim().is_empty())
            .map(std::path::PathBuf::from)
            .collect();
        let custom: Vec<CustomChoice> = custom_paths_to_probe
            .iter()
            .cloned()
            .map(|path| CustomChoice {
                path,
                badge: "...".to_string(),
                checked: true,
                bytes: 0,
            })
            .collect();

        let mut backup = BackupData {
            hide_missing: prefs.hide_missing,
            pending_builtin_ids: prefs.selected_builtin_ids.clone(),
            pending_appdata: prefs.saved_appdata.clone(),
            pending_excluded_subkeys: prefs.excluded_subkeys.clone(),
            profiles: prefs.profiles.clone(),
            custom,
            ..Default::default()
        };
        let _ = &mut backup;

        let brand_icon = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!(concat!(env!("OUT_DIR"), "/app_brand_icon.png")).to_vec(),
        ));

        let mut app = Self {
            focus_handle: cx.focus_handle(),
            brand_icon,
            theme_dark: prefs.dark_theme,
            lang,
            is_admin: admin,
            active_tab: (prefs.active_tab as usize).min(2),
            log_drawer_open: prefs.log_drawer_open,
            has_unread_log_alert: false,
            busy: false,
            active_cancel: None,
            progress_pct: 0.0,
            progress_indeterminate: false,
            status_text: tr(lang, K::Ready).to_string(),
            cached_root_free: None,
            bk_summary_text: String::new(),
            bk_sync_summary: String::new(),
            bk_selected_count: 0,
            drag_over_backup: false,
            drag_over_root: false,
            edit_root,
            edit_bk_search,
            edit_rs_search,
            edit_adv_time,
            select_rs_snap,
            select_adv_freq,
            select_adv_day,
            select_adv_amode,
            select_adv_keep,
            bk_scroll: VirtualListScrollHandle::new(),
            rs_scroll: VirtualListScrollHandle::new(),
            log_scroll: VirtualListScrollHandle::new(),
            bk_selected_row: None,
            rs_selected_row: None,
            backup,
            restore: RestoreData::default(),
            adv: AdvancedData {
                incremental: prefs.incremental,
                mirror: prefs.incremental && prefs.mirror,
                encrypt_enabled: prefs.encrypt_enabled,
                amode_idx: if prefs.incremental { 0 } else { 1 },
                ..Default::default()
            },
            recent_roots: prefs.recent_roots,
            tx: sync_tx.clone(),
            log_lines: Vec::new(),
        };

        app.record_recent_root(&root_str);
        app.append_log(tr(lang, K::StartupLogTip));
        app.load_advanced_defaults(window, cx);
        app.trigger_backup_scan();
        spawn_appdata_scan_worker(0, sync_tx, false, None);
        app.trigger_snapshots_refresh(cx);
        app.refresh_tools_status();
        app.focus_handle.focus(window, cx);

        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                while let Ok(ev) = async_rx.recv().await {
                    let _ = cx.update(|win, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.handle_worker_event(ev, win, cx);
                        });
                    });
                }
            })
            .detach();

        if !custom_paths_to_probe.is_empty() {
            let (custom_tx, custom_rx) =
                async_channel::unbounded::<Vec<(std::path::PathBuf, Option<u64>)>>();
            let _ = std::thread::Builder::new()
                .name("custom-probe".to_string())
                .spawn(move || {
                    let results: Vec<(std::path::PathBuf, Option<u64>)> = custom_paths_to_probe
                        .into_iter()
                        .map(|p| {
                            if p.exists() {
                                let bytes = probe_path(&p, CACHE_DIR_EXCLUDES, 256).bytes;
                                (p, Some(bytes))
                            } else {
                                (p, None)
                            }
                        })
                        .collect();
                    let _ = custom_tx.send_blocking(results);
                });

            let entity_custom = cx.entity().downgrade();
            window
                .spawn(cx, async move |cx| {
                    if let Ok(results) = custom_rx.recv().await {
                        let _ = cx.update(|_, cx| {
                            let _ = entity_custom.update(cx, |this, cx| {
                                let lang = this.lang;
                                let mut changed = false;
                                this.backup.custom.retain_mut(|choice| {
                                    let Some((_, probed)) =
                                        results.iter().find(|(p, _)| p == &choice.path)
                                    else {
                                        return true;
                                    };
                                    match probed {
                                        Some(bytes) => {
                                            choice.bytes = *bytes;
                                            choice.badge = if *bytes > 0 {
                                                crate::fs_ops::format_bytes(*bytes)
                                            } else {
                                                tr(lang, K::BadgeReady).to_string()
                                            };
                                            changed = true;
                                            true
                                        }
                                        None => {
                                            changed = true;
                                            false
                                        }
                                    }
                                });
                                if changed {
                                    this.rebuild_backup_tree(cx);
                                    this.refresh_backup_summary();
                                    cx.notify();
                                }
                            });
                        });
                    }
                })
                .detach();
        }

        app
    }
}

pub fn clamp_saved_window_bounds(
    x: Option<i32>,
    y: Option<i32>,
    w: Option<i32>,
    h: Option<i32>,
    maximized: bool,
    screen: Bounds<Pixels>,
) -> WindowBounds {
    let default_w = 1120.0f32.min((f32::from(screen.size.width) - 48.0).max(880.0));
    let default_h = 740.0f32.min((f32::from(screen.size.height) - 48.0).max(580.0));
    let width = w
        .map(|v| (v as f32).clamp(880.0, f32::from(screen.size.width).max(880.0)))
        .unwrap_or(default_w);
    let height = h
        .map(|v| (v as f32).clamp(580.0, f32::from(screen.size.height).max(580.0)))
        .unwrap_or(default_h);

    let min_x = f32::from(screen.origin.x);
    let min_y = f32::from(screen.origin.y);
    let max_x = (min_x + f32::from(screen.size.width) - width).max(min_x);
    let max_y = (min_y + f32::from(screen.size.height) - height).max(min_y);

    let origin_x = x
        .map(|v| (v as f32).clamp(min_x, max_x))
        .unwrap_or_else(|| min_x + (f32::from(screen.size.width) - width) * 0.5);
    let origin_y = y
        .map(|v| (v as f32).clamp(min_y, max_y))
        .unwrap_or_else(|| min_y + (f32::from(screen.size.height) - height) * 0.5);

    let bounds = Bounds {
        origin: point(px(origin_x), px(origin_y)),
        size: size(px(width), px(height)),
    };
    if maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

pub fn run() -> Result<()> {
    gpui_kit::application()
        .with_assets(AllAssets)
        .run(|cx: &mut App| {
            gpui_kit::component::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-f", FocusSearch, None),
                KeyBinding::new("ctrl-1", SwitchTab1, None),
                KeyBinding::new("ctrl-2", SwitchTab2, None),
                KeyBinding::new("ctrl-3", SwitchTab3, None),
                KeyBinding::new("f5", RefreshTab, None),
                KeyBinding::new("ctrl-j", ToggleLogDrawer, None),
                KeyBinding::new("ctrl-l", ClearLogShortcut, None),
                KeyBinding::new("escape", CancelActiveOp, None),
                KeyBinding::new("f1", OpenHelp, None),
            ]);

            let prefs = load_ui_prefs();
            let lang = Lang::from_code(&prefs.language).unwrap_or_else(detect_system_lang);
            apply_gpui_theme(prefs.dark_theme, None, cx);

            let screen_bounds = cx
                .primary_display()
                .map(|d| d.bounds())
                .unwrap_or_else(|| Bounds::centered(None, size(px(1440.), px(900.)), cx));
            let win_bounds = clamp_saved_window_bounds(
                prefs.window_x,
                prefs.window_y,
                prefs.window_w,
                prefs.window_h,
                prefs.maximized,
                screen_bounds,
            );

            let options = WindowOptions {
                window_min_size: Some(size(px(880.), px(580.))),
                window_bounds: Some(win_bounds),
                app_id: Some("RustRestore".to_string()),
                ..TitleBar::window_options()
            };

            cx.open_window(options, move |window, cx| {
                window.set_window_title(tr(lang, K::MainWindowTitle));
                let view = cx.new(|cx| RustRestoreApp::new(window, cx));
                let weak = view.downgrade();

                window.on_window_should_close(cx, move |win, cx| {
                    let allow = weak
                        .update(cx, |this, cx| {
                            if this.busy {
                                win.push_notification(
                                    Notification::warning(tr(this.lang, K::OpRunningMsg))
                                        .title(tr(this.lang, K::MainWindowTitle)),
                                    cx,
                                );
                                return false;
                            }
                            this.persist_ui_prefs(Some(win), cx);
                            this.wipe_secrets();
                            true
                        })
                        .unwrap_or(true);
                    if allow {
                        cx.quit();
                    }
                    allow
                });

                window.activate_window();
                cx.activate(true);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
        });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clamp_saved_window_bounds;
    use gpui_kit::gpui::{point, px, size, Bounds, WindowBounds};

    #[test]
    fn clamps_saved_window_bounds_into_work_area() {
        let screen = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1920.), px(1080.)),
        };
        let wb =
            clamp_saved_window_bounds(Some(5000), Some(-200), Some(1200), Some(800), false, screen);
        let WindowBounds::Windowed(b) = wb else {
            panic!("expected Windowed");
        };
        assert_eq!(f32::from(b.size.width), 1200.0);
        assert_eq!(f32::from(b.size.height), 800.0);
        assert_eq!(f32::from(b.origin.x), 720.0);
        assert_eq!(f32::from(b.origin.y), 0.0);
    }
}
