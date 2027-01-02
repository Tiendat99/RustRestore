//! Main GPUI application render tree: title bar, root folder strip, segmented tabs,
//! virtualized Backup/Restore tree tables, Auto-Backup card view, Log drawer, and footer.

use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, v_virtual_list, ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    Sizable as _, StyledExt as _, TitleBar,
};
use gpui_kit::gpui::{
    div, img, prelude::FluentBuilder as _, px, size, Anchor, AnyElement, ClickEvent, Context,
    ExternalPaths, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::i18n::{fmt_reinstall_btn, tr, Lang, K};
use crate::theme::CellTone;
use crate::updater::CURRENT_VERSION;

use super::profiles::BuiltInPreset;
use super::state::{
    BackupFilter, BackupSelectMode, RestoreSelectMode, RowKind, RustRestoreApp, VisibleRow,
};
use super::{
    CancelActiveOp, ClearLogShortcut, FocusSearch, OpenHelp, RefreshTab, SwitchTab1, SwitchTab2,
    SwitchTab3, ToggleLogDrawer,
};

fn category_icon(category_id: &str) -> LucideIcon {
    match category_id {
        "Browsers" => LucideIcon::Globe,
        "Dev" => LucideIcon::Code,
        "Gaming" => LucideIcon::Gamepad2,
        "Network" => LucideIcon::Wifi,
        "Packages" => LucideIcon::Package,
        "AppData" | "Custom" => LucideIcon::Folder,
        "System" => LucideIcon::Terminal,
        _ => LucideIcon::Shield,
    }
}

fn category_icon_color(category_id: &str, cx: &gpui_kit::gpui::App) -> Hsla {
    match category_id {
        "Browsers" | "Network" => cx.theme().info,
        "Dev" | "System" => cx.theme().primary,
        "Packages" | "AppData" | "Custom" => cx.theme().warning,
        "Gaming" => cx.theme().success,
        _ => cx.theme().info,
    }
}

fn tone_text_color(tone: CellTone, cx: &gpui_kit::gpui::App) -> Hsla {
    match tone {
        CellTone::Green => cx.theme().success,
        CellTone::Amber => cx.theme().warning,
        CellTone::Muted => cx.theme().muted_foreground,
        CellTone::Text => cx.theme().foreground,
    }
}

/// Strip standalone localized `"copy back"` boilerplate from Backup tab Details
/// while preserving actionable notes (browser close, Admin, DPAPI, reinstall picker,
/// reference-only) and `[picked/total ...]` sub-item scope prefixes.
fn format_backup_details(details: &str) -> &str {
    const BOILERPLATE_NOTES: [&str; 8] = [
        "copy back",
        "chép trả lại",
        "复制恢复",
        "書き戻し",
        "복사 복원",
        "copiar de vuelta",
        "recopier",
        "zurückkopieren",
    ];
    let trimmed = details.trim();
    if BOILERPLATE_NOTES.contains(&trimmed) {
        return "";
    }
    if let Some((prefix, _)) = trimmed
        .split_once(']')
        .filter(|(p, r)| p.starts_with('[') && BOILERPLATE_NOTES.contains(&r.trim()))
    {
        return &trimmed[..=prefix.len()];
    }
    details
}

fn log_line_color(line: &str, cx: &gpui_kit::gpui::App) -> Hsla {
    let t = line.trim_start();
    if t.starts_with("[ERR]") || t.starts_with("[ERROR]") {
        cx.theme().danger
    } else if t.starts_with("[WARN]") {
        cx.theme().warning
    } else if t.starts_with("[OK]") {
        cx.theme().success
    } else if t.starts_with("[INFO]") {
        cx.theme().info
    } else if line.contains("[ERR]")
        || line.contains("[ERROR]")
        || line.contains("ERROR")
        || line.contains("FAILED")
    {
        cx.theme().danger
    } else if line.contains("[WARN]") || line.contains("WARN") || line.contains("Skipped") {
        cx.theme().warning
    } else if line.contains("[OK]") || line.contains("Complete") || line.contains("SUCCESS") {
        cx.theme().success
    } else {
        cx.theme().foreground
    }
}

impl Render for RustRestoreApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("rust-restore-root")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FocusSearch, win, cx| {
                if this.active_tab == 0 {
                    this.edit_bk_search.update(cx, |inp, cx| inp.focus(win, cx));
                } else if this.active_tab == 1 {
                    this.edit_rs_search.update(cx, |inp, cx| inp.focus(win, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &SwitchTab1, win, cx| {
                this.switch_tab(0, win, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab2, win, cx| {
                this.switch_tab(1, win, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchTab3, win, cx| {
                this.switch_tab(2, win, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshTab, _, cx| {
                if this.active_tab == 0 {
                    this.trigger_backup_scan();
                } else if this.active_tab == 1 {
                    this.trigger_snapshots_refresh(cx);
                } else {
                    this.refresh_schedule_status();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleLogDrawer, win, cx| {
                this.toggle_log_drawer(win, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearLogShortcut, _, cx| {
                this.clear_log();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CancelActiveOp, _, cx| {
                if this.busy {
                    this.cancel_active_operation(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenHelp, win, cx| {
                this.show_help_about(win, cx);
            }))
            .child(self.render_title_bar(cx))
            .child(self.render_header_strip(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(match self.active_tab {
                        0 => self.render_backup_tab(cx).into_any_element(),
                        1 => self.render_restore_tab(cx).into_any_element(),
                        _ => self.render_auto_tab(cx).into_any_element(),
                    }),
            )
            .when(self.log_drawer_open, |root| {
                root.child(self.render_log_drawer(cx))
            })
            .child(self.render_footer(cx))
    }
}

impl RustRestoreApp {
    pub fn switch_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab == idx {
            return;
        }
        self.active_tab = idx.min(2);
        if self.active_tab == 1 && self.restore.snapshots.is_empty() {
            self.trigger_snapshots_refresh(cx);
        } else if self.active_tab == 2 {
            self.refresh_schedule_status();
        }
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        let is_admin = self.is_admin;
        let current_lang = self.lang;
        let busy = self.busy;
        let theme_dark = self.theme_dark;

        TitleBar::new().px_3().child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pr_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            img(self.brand_icon.clone())
                                .w(px(18.))
                                .h(px(18.))
                                .rounded(px(4.)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, K::MainWindowTitle)),
                        )
                        .child(
                            Tag::secondary()
                                .small()
                                .rounded_full()
                                .child(format!("v{CURRENT_VERSION}")),
                        )
                        .when(is_admin, |row| {
                            row.child(
                                Tag::success()
                                    .small()
                                    .rounded_full()
                                    .child(tr(lang, K::PrivAdmin)),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .on_mouse_down(gpui_kit::gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            Button::new("titlebar-theme")
                                .ghost()
                                .small()
                                .compact()
                                .icon(if theme_dark {
                                    LucideIcon::Sun
                                } else {
                                    LucideIcon::Moon
                                })
                                .tooltip(tr(
                                    lang,
                                    if theme_dark {
                                        K::ThemeLight
                                    } else {
                                        K::ThemeDark
                                    },
                                ))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.toggle_theme(win, cx);
                                })),
                        )
                        .child(
                            Button::new("title-readiness")
                                .ghost()
                                .small()
                                .compact()
                                .icon(LucideIcon::ShieldCheck)
                                .tooltip("Pre-Format Readiness Checklist")
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.show_readiness_checklist(win, cx);
                                })),
                        )
                        .child(
                            Button::new("titlebar-help")
                                .ghost()
                                .small()
                                .compact()
                                .icon(LucideIcon::Info)
                                .tooltip(tr(lang, K::TitleHelpAbout))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.show_help_about(win, cx);
                                })),
                        )
                        .child(
                            Button::new("titlebar-settings")
                                .ghost()
                                .small()
                                .compact()
                                .icon(LucideIcon::Settings)
                                .tooltip(tr(lang, K::BtnSettings))
                                .dropdown_menu_with_anchor(
                                    Anchor::TopRight,
                                    move |mut menu, win, cx| {
                                        let ent_lang = entity.clone();
                                        menu = menu.submenu_with_icon(
                                            Some(Icon::new(LucideIcon::Globe)),
                                            tr(lang, K::MenuLanguage),
                                            win,
                                            cx,
                                            move |mut sub, _, _| {
                                                for l in Lang::ALL {
                                                    let e = ent_lang.clone();
                                                    sub = sub.item(
                                                        PopupMenuItem::new(l.native_name())
                                                            .checked(l == current_lang)
                                                            .on_click(move |_, win, cx| {
                                                                let _ = e.update(cx, |this, cx| {
                                                                    this.switch_language(
                                                                        l, win, cx,
                                                                    );
                                                                });
                                                            }),
                                                    );
                                                }
                                                sub
                                            },
                                        );

                                        if !is_admin {
                                            let e = entity.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(tr(lang, K::BtnRunAsAdmin))
                                                    .icon(LucideIcon::Shield)
                                                    .disabled(busy)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e.update(cx, |this, cx| {
                                                            this.prompt_relaunch_admin(win, cx);
                                                        });
                                                    }),
                                            );
                                        }

                                        let e_tools = entity.clone();
                                        let e_upd = entity.clone();
                                        let e_help = entity.clone();
                                        menu.separator()
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::MenuPackageTools))
                                                    .icon(LucideIcon::Package)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_tools.update(cx, |this, cx| {
                                                            this.show_cli_tools_dialog(win, cx);
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::BtnCheckUpdate))
                                                    .icon(LucideIcon::RefreshCw)
                                                    .disabled(busy)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e_upd.update(cx, |this, cx| {
                                                            this.check_for_updates(cx);
                                                        });
                                                    }),
                                            )
                                            .separator()
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::TitleHelpAbout))
                                                    .icon(LucideIcon::Info)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_help.update(cx, |this, cx| {
                                                            this.show_help_about(win, cx);
                                                        });
                                                    }),
                                            )
                                    },
                                ),
                        ),
                ),
        )
    }

    fn render_header_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let busy = self.busy;
        let recent_roots = self.recent_roots.clone();
        let entity = cx.entity().downgrade();

        h_flex()
            .w_full()
            .px_4()
            .py_2p5()
            .gap_3()
            .items_center()
            .justify_between()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .id("root-drop-zone")
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .rounded(cx.theme().radius)
                    .when(self.drag_over_root, |row| row.bg(cx.theme().list_active))
                    .on_drop::<ExternalPaths>(cx.listener(
                        |this, paths: &ExternalPaths, win, cx| {
                            this.drag_over_root = false;
                            if let Some(dir) = paths.paths().iter().find(|p| p.is_dir()) {
                                this.set_root_path(dir.clone(), win, cx);
                            }
                        },
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .whitespace_nowrap()
                            .child(tr(lang, K::BackupFolderLabel)),
                    )
                    .child(
                        div().flex_1().min_w(px(220.)).child(
                            Input::new(&self.edit_root)
                                .small()
                                .cleanable(true)
                                .disabled(busy),
                        ),
                    )
                    .child(
                        Button::new("root-recent")
                            .outline()
                            .small()
                            .compact()
                            .disabled(busy)
                            .icon(LucideIcon::Clock)
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                                if recent_roots.is_empty() {
                                    return menu.label(tr(lang, K::NoRecentRoots));
                                }
                                for root in &recent_roots {
                                    let p = std::path::PathBuf::from(root);
                                    let e = entity.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(root.clone())
                                            .icon(LucideIcon::Folder)
                                            .on_click(move |_, win, cx| {
                                                let _ = e.update(cx, |this, cx| {
                                                    this.set_root_path(p.clone(), win, cx);
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    )
                    .child(
                        Button::new("root-browse")
                            .outline()
                            .small()
                            .disabled(busy)
                            .icon(LucideIcon::FolderOpen)
                            .label(tr(lang, K::BrowseBtn))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.browse_backup_root(win, cx);
                            })),
                    )
                    .child(
                        Button::new("root-open")
                            .ghost()
                            .small()
                            .compact()
                            .icon(LucideIcon::ExternalLink)
                            .tooltip(tr(lang, K::OpenBtn))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.open_backup_root(win, cx);
                            })),
                    ),
            )
            .child(
                TabBar::new("main-tabs")
                    .segmented()
                    .small()
                    .flex_shrink_0()
                    .selected_index(self.active_tab)
                    .on_click(cx.listener(|this, idx: &usize, win, cx| {
                        this.switch_tab(*idx, win, cx);
                    }))
                    .children([
                        Tab::new().child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .justify_center()
                                .px_1()
                                .child(Icon::new(LucideIcon::Archive).size(px(13.)).text_color(
                                    if self.active_tab == 0 {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    },
                                ))
                                .child(tr(lang, K::TabBackup)),
                        ),
                        Tab::new().child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .justify_center()
                                .px_1()
                                .child(
                                    Icon::new(LucideIcon::ArchiveRestore)
                                        .size(px(13.))
                                        .text_color(if self.active_tab == 1 {
                                            cx.theme().warning
                                        } else {
                                            cx.theme().muted_foreground
                                        }),
                                )
                                .child(tr(lang, K::TabRestore)),
                        ),
                        Tab::new().child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .justify_center()
                                .px_1()
                                .child(Icon::new(LucideIcon::Clock).size(px(13.)).text_color(
                                    if self.active_tab == 2 {
                                        cx.theme().info
                                    } else {
                                        cx.theme().muted_foreground
                                    },
                                ))
                                .child(tr(lang, K::TabAutoBackup)),
                        ),
                    ]),
            )
    }

    fn render_backup_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let busy = self.busy;
        let cur_filter = self.backup.filter;
        let hide_missing = self.backup.hide_missing;
        let saved_profiles = self.backup.profiles.clone();
        let enc_on = self.adv.encrypt_enabled;
        let enc_has_pw = self.adv.password.is_some();
        let entity = cx.entity().downgrade();
        let entity_sel = entity.clone();
        let entity_prof = entity.clone();
        let entity_add = entity.clone();

        let item_sizes: Rc<Vec<Size<gpui_kit::gpui::Pixels>>> = Rc::new(
            self.backup
                .rows
                .iter()
                .map(|_| size(px(800.), px(34.)))
                .collect(),
        );

        v_flex()
            .id("backup-tab-drop")
            .size_full()
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, win, cx| {
                this.drag_over_backup = false;
                this.add_dropped_custom_paths(paths.paths(), win, cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("bk-filter-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .icon(LucideIcon::ListFilter)
                                    .label(if cur_filter == BackupFilter::All {
                                        SharedString::from(tr(lang, K::BtnFilterMenu))
                                    } else {
                                        SharedString::from(tr(lang, cur_filter.label_key()))
                                    })
                                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                                        for f in BackupFilter::ALL {
                                            let e = entity.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(tr(lang, f.label_key()))
                                                    .checked(cur_filter == f)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e.update(cx, |this, cx| {
                                                            this.set_backup_filter(f, cx);
                                                        });
                                                    }),
                                            );
                                        }
                                        let e_hm = entity.clone();
                                        menu.separator().item(
                                            PopupMenuItem::new(tr(lang, K::BtnHideMissing))
                                                .checked(hide_missing)
                                                .on_click(move |_, win, cx| {
                                                    let _ = e_hm.update(cx, |this, cx| {
                                                        this.toggle_hide_missing(win, cx);
                                                    });
                                                }),
                                        )
                                    }),
                            )
                            .child({
                                let active_sel = self.active_backup_select_mode();
                                Button::new("bk-select-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .icon(LucideIcon::SquareCheck)
                                    .label(tr(lang, K::BtnSelectMenu))
                                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                                        let e0 = entity_sel.clone();
                                        let e1 = entity_sel.clone();
                                        let e2 = entity_sel.clone();
                                        menu.item(
                                            PopupMenuItem::new(tr(lang, K::BtnRecommended))
                                                .checked(
                                                    active_sel
                                                        == Some(BackupSelectMode::Recommended),
                                                )
                                                .on_click(move |_, _, cx| {
                                                    let _ = e0.update(cx, |this, cx| {
                                                        this.set_all_backup_checks(
                                                            BackupSelectMode::Recommended,
                                                            cx,
                                                        );
                                                        cx.notify();
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr(lang, K::BtnAll))
                                                .checked(active_sel == Some(BackupSelectMode::All))
                                                .on_click(move |_, _, cx| {
                                                    let _ = e1.update(cx, |this, cx| {
                                                        this.set_all_backup_checks(
                                                            BackupSelectMode::All,
                                                            cx,
                                                        );
                                                        cx.notify();
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr(lang, K::BtnNone))
                                                .checked(active_sel == Some(BackupSelectMode::None))
                                                .on_click(move |_, _, cx| {
                                                    let _ = e2.update(cx, |this, cx| {
                                                        this.set_all_backup_checks(
                                                            BackupSelectMode::None,
                                                            cx,
                                                        );
                                                        cx.notify();
                                                    });
                                                }),
                                        )
                                    })
                            })
                            .child(
                                Button::new("bk-expand-all")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .icon(LucideIcon::ChevronsUpDown)
                                    .label(tr(lang, K::BtnExpandCollapseAll))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_all_backup_expand(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("bk-profiles-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .icon(LucideIcon::SlidersHorizontal)
                                    .label(tr(lang, K::BtnProfiles))
                                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, win, cx| {
                                        for preset in BuiltInPreset::ALL {
                                            let e = entity_prof.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(tr(lang, preset.label_key())).on_click(
                                                    move |_, _, cx| {
                                                        let _ = e.update(cx, |this, cx| {
                                                            this.apply_preset(preset, cx);
                                                            cx.notify();
                                                        });
                                                    },
                                                ),
                                            );
                                        }
                                        if !saved_profiles.is_empty() {
                                            menu = menu.separator();
                                            for (idx, prof) in saved_profiles.iter().enumerate() {
                                                let e = entity_prof.clone();
                                                let prof_c = prof.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(prof.name.clone()).on_click(
                                                        move |_, _, cx| {
                                                            let _ = e.update(cx, |this, cx| {
                                                                this.apply_backup_profile(&prof_c, cx);
                                                                cx.notify();
                                                            });
                                                        },
                                                    ),
                                                );
                                                let _ = idx;
                                            }
                                            let profs_del = saved_profiles.clone();
                                            let e_del = entity_prof.clone();
                                            menu = menu.submenu(
                                                tr(lang, K::MenuDeleteSavedProfile),
                                                win,
                                                cx,
                                                move |mut sub, _, _| {
                                                    for (i, p) in profs_del.iter().enumerate() {
                                                        let e = e_del.clone();
                                                        sub = sub.item(
                                                            PopupMenuItem::new(p.name.clone())
                                                                .danger()
                                                                .on_click(move |_, win, cx| {
                                                                    let _ = e.update(cx, |this, cx| {
                                                                        if i < this.backup.profiles.len() {
                                                                            this.backup.profiles.remove(i);
                                                                            this.persist_ui_prefs(Some(win), cx);
                                                                            cx.notify();
                                                                        }
                                                                    });
                                                                }),
                                                        );
                                                    }
                                                    sub
                                                },
                                            );
                                        }
                                        let e_save = entity_prof.clone();
                                        let e_exp = entity_prof.clone();
                                        let e_imp = entity_prof.clone();
                                        menu.separator()
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::MenuSaveProfile))
                                                    .icon(LucideIcon::Save)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_save.update(cx, |this, cx| {
                                                            this.prompt_save_profile(win, cx);
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::MenuExportProfile))
                                                    .icon(LucideIcon::Upload)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_exp.update(cx, |this, cx| {
                                                            this.export_current_profile(win, cx);
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::MenuImportProfile))
                                                    .icon(LucideIcon::Download)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_imp.update(cx, |this, cx| {
                                                            this.import_profile_from_file(win, cx);
                                                        });
                                                    }),
                                            )
                                    }),
                            )
                            .child(
                                Button::new("bk-add-target-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .icon(LucideIcon::FolderPlus)
                                    .label(tr(lang, K::BtnAddTarget))
                                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                                        let e_ap = entity_add.clone();
                                        let e_cu = entity_add.clone();
                                        menu.item(
                                            PopupMenuItem::new(tr(lang, K::TitleAppDataPicker))
                                                .icon(LucideIcon::FolderSync)
                                                .on_click(move |_, win, cx| {
                                                    let _ = e_ap.update(cx, |this, cx| {
                                                        this.open_appdata_picker(win, cx);
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr(lang, K::TitleCustomPicker))
                                                .icon(LucideIcon::FolderPlus)
                                                .on_click(move |_, win, cx| {
                                                    let _ = e_cu.update(cx, |this, cx| {
                                                        this.open_custom_paths_picker(win, cx);
                                                    });
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("bk-rescan")
                                    .ghost()
                                    .small()
                                    .compact()
                                    .disabled(busy)
                                    .icon(LucideIcon::RefreshCw)
                                    .tooltip(tr(lang, K::BtnRescan))
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.trigger_backup_scan();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("bk-pw-pill")
                                    .outline()
                                    .small()
                                    .selected(enc_on)
                                    .disabled(busy)
                                    .icon(if enc_on {
                                        LucideIcon::Lock
                                    } else {
                                        LucideIcon::LockOpen
                                    })
                                    .label(if enc_on && enc_has_pw {
                                        tr(lang, K::BtnPwSet)
                                    } else if enc_on {
                                        tr(lang, K::PwStatPrompt)
                                    } else {
                                        tr(lang, K::BtnPwOff)
                                    })
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        if this.adv.encrypt_enabled && this.adv.password.is_some() {
                                            this.adv.encrypt_enabled = false;
                                            this.wipe_secrets();
                                            this.refresh_backup_summary();
                                            this.persist_ui_prefs(Some(win), cx);
                                            cx.notify();
                                        } else {
                                            this.toggle_or_set_backup_password(true, win, cx);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(170.))
                                    .child(Input::new(&self.edit_bk_search).small().cleanable(true)),
                            )
                            .child(
                                Button::new("bk-dry-run")
                                    .outline()
                                    .small()
                                    .disabled(busy || self.bk_selected_count == 0)
                                    .icon(LucideIcon::Eye)
                                    .label(tr(lang, K::BtnDryRun))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.run_dry_run_preview(win, cx);
                                    })),
                            )
                            .child(
                                Button::new("bk-start")
                                    .primary()
                                    .small()
                                    .disabled(busy || self.bk_selected_count == 0)
                                    .icon(LucideIcon::Play)
                                    .label(tr(lang, K::BtnStartBackup))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.start_backup(None, win, cx);
                                    })),
                            ),
                    ),
            )
            .child(self.render_table_header(
                tr(lang, K::ColBackupItem),
                tr(lang, K::ColCategory),
                tr(lang, K::ColDetectedOnC),
                tr(lang, K::ColRestoreInfoScope),
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_virtual_list(
                            cx.entity(),
                            "bk-tree",
                            item_sizes,
                            |this, range, _, cx| {
                                range
                                    .map(|idx| this.render_backup_row(idx, cx).into_any_element())
                                    .collect()
                            },
                        )
                        .track_scroll(&self.bk_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.bk_scroll),
            )
    }

    fn render_restore_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let busy = self.busy;
        let has_snap = !self.restore.snapshots.is_empty();
        let active_snap = self.restore.snapshots.get(self.restore.active);
        let snap_encrypted = active_snap.is_some_and(|s| s.encrypted);
        let snap_can_compare = self.restore.snapshots.len() >= 2;
        let pkgs = active_snap.map(|s| s.all_packages()).unwrap_or_default();
        let pkg_total = pkgs.len();
        let pkg_sel = self.restore.package_keys.len();
        let has_checked_entries = self.restore.checked.iter().any(|&c| c);
        let entity = cx.entity().downgrade();
        let entity_sel = entity.clone();

        let item_sizes: Rc<Vec<Size<gpui_kit::gpui::Pixels>>> = Rc::new(
            self.restore
                .rows
                .iter()
                .map(|_| size(px(800.), px(34.)))
                .collect(),
        );

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_nowrap()
                                    .child(tr(lang, K::SnapshotLabel)),
                            )
                            .child(
                                div().flex_1().max_w(px(360.)).min_w(px(200.)).child(
                                    Select::new(&self.select_rs_snap)
                                        .small()
                                        .disabled(busy || !has_snap),
                                ),
                            )
                            .child(
                                Button::new("rs-snap-actions")
                                    .outline()
                                    .small()
                                    .compact()
                                    .disabled(busy || !has_snap)
                                    .icon(LucideIcon::Ellipsis)
                                    .tooltip(tr(lang, K::BtnSnapshotMenu))
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopLeft,
                                        move |menu, _, _| {
                                            let e_v = entity.clone();
                                            let e_c = entity.clone();
                                            let e_enc = entity.clone();
                                            let e_del = entity.clone();
                                            menu.item(
                                                PopupMenuItem::new(tr(lang, K::BtnVerifySnap))
                                                    .icon(LucideIcon::ShieldCheck)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_v.update(cx, |this, cx| {
                                                            this.verify_selected_snapshot(win, cx);
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::BtnCompareSnap))
                                                    .icon(LucideIcon::GitCompare)
                                                    .disabled(!snap_can_compare)
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_c.update(cx, |this, cx| {
                                                            this.compare_snapshots(win, cx);
                                                        });
                                                    }),
                                            )
                                            .separator()
                                            .item(
                                                PopupMenuItem::new(tr(
                                                    lang,
                                                    if snap_encrypted {
                                                        K::BtnDecryptSnap
                                                    } else {
                                                        K::BtnEncryptSnap
                                                    },
                                                ))
                                                .icon(if snap_encrypted {
                                                    LucideIcon::LockOpen
                                                } else {
                                                    LucideIcon::Lock
                                                })
                                                .on_click(move |_, win, cx| {
                                                    let _ = e_enc.update(cx, |this, cx| {
                                                        this.encrypt_or_unlock_selected_snapshot(
                                                            !snap_encrypted,
                                                            win,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::BtnDeleteSnap))
                                                    .icon(LucideIcon::Trash)
                                                    .danger()
                                                    .on_click(move |_, win, cx| {
                                                        let _ = e_del.update(cx, |this, cx| {
                                                            this.delete_selected_snapshot(win, cx);
                                                        });
                                                    }),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                Button::new("rs-refresh")
                                    .ghost()
                                    .small()
                                    .compact()
                                    .disabled(busy)
                                    .icon(LucideIcon::RefreshCw)
                                    .tooltip(tr(lang, K::BtnRefresh))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_snapshots_refresh(cx);
                                    })),
                            )
                            .when(pkg_total > 0, |row| {
                                row.child(
                                    Button::new("rs-packages")
                                        .outline()
                                        .small()
                                        .disabled(busy)
                                        .icon(LucideIcon::Package)
                                        .label(fmt_reinstall_btn(lang, pkg_sel, pkg_total))
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            this.open_packages_picker(win, cx);
                                        })),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child({
                                let active_rs_sel = self.active_restore_select_mode();
                                Button::new("rs-select-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy || !has_snap)
                                    .icon(LucideIcon::SquareCheck)
                                    .label(tr(lang, K::BtnSelectMenu))
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopLeft,
                                        move |menu, _, _| {
                                            let e0 = entity_sel.clone();
                                            let e1 = entity_sel.clone();
                                            let e2 = entity_sel.clone();
                                            menu.item(
                                                PopupMenuItem::new(tr(lang, K::BtnRestorable))
                                                    .checked(
                                                        active_rs_sel
                                                            == Some(RestoreSelectMode::Restorable),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e0.update(cx, |this, cx| {
                                                            this.set_all_restore_checks(
                                                                RestoreSelectMode::Restorable,
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::BtnAll))
                                                    .checked(
                                                        active_rs_sel
                                                            == Some(RestoreSelectMode::All),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e1.update(cx, |this, cx| {
                                                            this.set_all_restore_checks(
                                                                RestoreSelectMode::All,
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr(lang, K::BtnNone))
                                                    .checked(
                                                        active_rs_sel
                                                            == Some(RestoreSelectMode::None),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e2.update(cx, |this, cx| {
                                                            this.set_all_restore_checks(
                                                                RestoreSelectMode::None,
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        });
                                                    }),
                                            )
                                        },
                                    )
                            })
                            .child(
                                Button::new("rs-expand-all")
                                    .outline()
                                    .small()
                                    .compact()
                                    .disabled(busy || !has_snap)
                                    .icon(LucideIcon::ChevronsUpDown)
                                    .tooltip(tr(lang, K::BtnExpandCollapseAll))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_all_restore_expand(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div().w(px(170.)).child(
                                    Input::new(&self.edit_rs_search).small().cleanable(true),
                                ),
                            )
                            .child(
                                Button::new("rs-start")
                                    .primary()
                                    .small()
                                    .disabled(busy || !has_snap || !has_checked_entries)
                                    .icon(LucideIcon::ArchiveRestore)
                                    .label(tr(lang, K::BtnRestoreSelected))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.start_restore(None, win, cx);
                                    })),
                            ),
                    ),
            )
            .when(has_snap && !self.restore.snap_meta.is_empty(), |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .bg(cx.theme().secondary)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(self.restore.snap_meta.clone()),
                        )
                        .when(snap_encrypted, |row| {
                            row.child(Tag::warning().small().child(tr(lang, K::EncryptedTag)))
                        }),
                )
            })
            .child(self.render_table_header(
                tr(lang, K::ColRestoreItem),
                tr(lang, K::ColCategory),
                tr(lang, K::ColActionOnApply),
                tr(lang, K::ColTargetScope),
                cx,
            ))
            .child(if !has_snap {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_8()
                    .child(
                        Empty::new().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new().child(
                                        Icon::new(LucideIcon::ArchiveRestore)
                                            .size(px(32.))
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                                )
                                .title(EmptyTitle::new().child(tr(lang, K::NoSnapshotsFound)))
                                .description(
                                    EmptyDescription::new().child(tr(lang, K::EmptyRestoreHint)),
                                ),
                        ),
                    )
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_virtual_list(cx.entity(), "rs-tree", item_sizes, |this, range, _, cx| {
                            range
                                .map(|idx| this.render_restore_row(idx, cx).into_any_element())
                                .collect()
                        })
                        .track_scroll(&self.rs_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.rs_scroll)
                    .into_any_element()
            })
    }

    fn render_table_header(
        &self,
        col0: &str,
        col1: &str,
        col2: &str,
        col3: &str,
        cx: &gpui_kit::gpui::App,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .h(px(30.))
            .px_4()
            .gap_3()
            .items_center()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .child(div().w(px(410.)).truncate().child(col0.to_string()))
            .child(div().w(px(110.)).truncate().child(col1.to_string()))
            .child(div().w(px(170.)).truncate().child(col2.to_string()))
            .child(div().flex_1().min_w_0().truncate().child(col3.to_string()))
    }

    fn render_backup_row(&self, idx: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(row) = self.backup.rows.get(idx).cloned() else {
            return div().h(px(34.)).into_any_element();
        };
        let is_selected = self.bk_selected_row == Some(idx);
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        let can_expand = row.expandable;
        let row_for_ctx = row.clone();

        h_flex()
            .id(("bk-row", idx))
            .relative()
            .w_full()
            .h(px(34.))
            .px_4()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(is_selected, |el| {
                el.bg(cx.theme().list_active).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(cx.theme().info),
                )
            })
            .hover(|s| s.bg(cx.theme().list_hover))
            .on_click(cx.listener(move |this, ev: &ClickEvent, win, cx| {
                this.bk_selected_row = Some(idx);
                this.focus_handle.focus(win, cx);
                if ev.click_count() >= 2 && can_expand {
                    this.toggle_backup_expand(idx, cx);
                } else {
                    cx.notify();
                }
            }))
            .context_menu(move |menu, _, _| {
                let e_chk = entity.clone();
                let e_exp = entity.clone();
                let e_run = entity.clone();
                let e_open = entity.clone();
                let is_chk = row_for_ctx.checked;
                let is_exp = row_for_ctx.expanded;
                let expandable = row_for_ctx.expandable;
                let kind = row_for_ctx.kind;

                menu.item(
                    PopupMenuItem::new(tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }))
                        .on_click(move |_, _, cx| {
                            let _ = e_chk.update(cx, |this, cx| {
                                this.on_backup_row_checked(idx, !is_chk, cx);
                                cx.notify();
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(tr(
                        lang,
                        if is_exp { K::CtxCollapse } else { K::CtxExpand },
                    ))
                    .disabled(!expandable)
                    .on_click(move |_, _, cx| {
                        let _ = e_exp.update(cx, |this, cx| {
                            this.toggle_backup_expand(idx, cx);
                            cx.notify();
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(tr(lang, K::CtxBackupOne))
                        .icon(LucideIcon::Play)
                        .on_click(move |_, win, cx| {
                            let _ = e_run.update(cx, |this, cx| {
                                this.start_backup(Some(kind), win, cx);
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr(lang, K::CtxOpenSource))
                        .icon(LucideIcon::FolderOpen)
                        .on_click(move |_, win, cx| {
                            let _ = e_open.update(cx, |this, cx| {
                                this.open_backup_item_source(idx, win, cx);
                            });
                        }),
                )
            })
            .child(self.render_tree_label_cell("bk", idx, &row, cx))
            .child(
                h_flex()
                    .w(px(110.))
                    .items_center()
                    .child(Tag::secondary().small().child(row.category.clone())),
            )
            .child(
                div()
                    .w(px(170.))
                    .text_xs()
                    .font_medium()
                    .text_color(tone_text_color(row.status_tone, cx))
                    .truncate()
                    .child(row.status.clone()),
            )
            .child({
                let details_text: SharedString = match format_backup_details(row.details.as_ref()) {
                    "" => SharedString::from(""),
                    s if s.len() == row.details.len() => row.details.clone(),
                    s => SharedString::from(s.to_string()),
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(tone_text_color(row.details_tone, cx))
                    .truncate()
                    .child(details_text)
            })
            .into_any_element()
    }

    fn render_restore_row(&self, idx: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(row) = self.restore.rows.get(idx).cloned() else {
            return div().h(px(34.)).into_any_element();
        };
        let is_selected = self.rs_selected_row == Some(idx);
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        let can_expand = row.expandable;
        let row_for_ctx = row.clone();
        let snap_encrypted = self
            .restore
            .snapshots
            .get(self.restore.active)
            .is_some_and(|s| s.encrypted);
        let is_custom_root = if row.path.is_empty() {
            if let RowKind::BuiltIn(ei) = row.kind {
                self.restore
                    .snapshots
                    .get(self.restore.active)
                    .and_then(|s| s.manifest.items.get(ei))
                    .is_some_and(|e| e.kind == crate::targets::EntryKind::CustomPath)
            } else {
                false
            }
        } else {
            false
        };

        h_flex()
            .id(("rs-row", idx))
            .relative()
            .w_full()
            .h(px(34.))
            .px_4()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(is_selected, |el| {
                el.bg(cx.theme().list_active).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(cx.theme().info),
                )
            })
            .hover(|s| s.bg(cx.theme().list_hover))
            .on_click(cx.listener(move |this, ev: &ClickEvent, win, cx| {
                this.rs_selected_row = Some(idx);
                this.focus_handle.focus(win, cx);
                if ev.click_count() >= 2 && can_expand {
                    this.toggle_restore_expand(idx, cx);
                } else {
                    cx.notify();
                }
            }))
            .context_menu(move |menu, _, _| {
                let e_chk = entity.clone();
                let e_exp = entity.clone();
                let e_run = entity.clone();
                let e_bak = entity.clone();
                let e_dst = entity.clone();
                let e_edt = entity.clone();
                let e_del = entity.clone();
                let is_chk = row_for_ctx.checked;
                let is_exp = row_for_ctx.expanded;
                let expandable = row_for_ctx.expandable;
                let entry_idx = match row_for_ctx.kind {
                    RowKind::BuiltIn(i) | RowKind::AppData(i) | RowKind::Custom(i) => i,
                };

                menu.item(
                    PopupMenuItem::new(tr(lang, if is_chk { K::CtxUncheck } else { K::CtxCheck }))
                        .on_click(move |_, _, cx| {
                            let _ = e_chk.update(cx, |this, cx| {
                                this.on_restore_row_checked(idx, !is_chk, cx);
                                cx.notify();
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(tr(
                        lang,
                        if is_exp { K::CtxCollapse } else { K::CtxExpand },
                    ))
                    .disabled(!expandable)
                    .on_click(move |_, _, cx| {
                        let _ = e_exp.update(cx, |this, cx| {
                            this.toggle_restore_expand(idx, cx);
                            cx.notify();
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(tr(lang, K::CtxRestoreOne))
                        .icon(LucideIcon::ArchiveRestore)
                        .on_click(move |_, win, cx| {
                            let _ = e_run.update(cx, |this, cx| {
                                this.start_restore(Some(entry_idx), win, cx);
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr(lang, K::CtxOpenBackupSub))
                        .icon(LucideIcon::Folder)
                        .disabled(snap_encrypted)
                        .on_click(move |_, _, cx| {
                            let _ = e_bak.update(cx, |this, _| {
                                this.open_restore_item_backup_folder(idx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(tr(lang, K::CtxOpenTarget))
                        .icon(LucideIcon::FolderOpen)
                        .on_click(move |_, win, cx| {
                            let _ = e_dst.update(cx, |this, cx| {
                                this.open_restore_item_target(entry_idx, win, cx);
                            });
                        }),
                )
                .when(is_custom_root, |m| {
                    m.item(
                        PopupMenuItem::new(tr(lang, K::CtxEditCustomPath))
                            .icon(LucideIcon::Pencil)
                            .on_click(move |_, win, cx| {
                                let _ = e_edt.update(cx, |this, cx| {
                                    this.edit_restore_custom_target(entry_idx, win, cx);
                                });
                            }),
                    )
                })
                .when(!snap_encrypted, |m| {
                    m.separator().item(
                        PopupMenuItem::new(tr(lang, K::CtxDeleteFromSnap))
                            .icon(LucideIcon::Trash)
                            .danger()
                            .on_click(move |_, win, cx| {
                                let _ = e_del.update(cx, |this, cx| {
                                    this.delete_restore_snapshot_entry(entry_idx, win, cx);
                                });
                            }),
                    )
                })
            })
            .child(self.render_tree_label_cell("rs", idx, &row, cx))
            .child(
                h_flex()
                    .w(px(110.))
                    .items_center()
                    .child(Tag::secondary().small().child(row.category.clone())),
            )
            .child(
                div()
                    .w(px(170.))
                    .text_xs()
                    .text_color(tone_text_color(row.status_tone, cx))
                    .truncate()
                    .child(row.status.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(tone_text_color(row.details_tone, cx))
                    .truncate()
                    .child(row.details.clone()),
            )
            .into_any_element()
    }

    fn render_tree_label_cell(
        &self,
        ns: &'static str,
        idx: usize,
        row: &VisibleRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let indent = px((row.depth as f32) * 18.0);
        let is_backup = ns == "bk";
        let expandable = row.expandable;
        let expanded = row.expanded;
        let checked = row.checked;
        let indeterminate = row.indeterminate;
        let label = row.label.clone();
        let mut cat_id_match = row.category_id.clone();
        let _ = &mut cat_id_match;
        let icon = category_icon(row.category_id.as_ref());
        let muted = row.status_tone == CellTone::Muted;

        h_flex()
            .w(px(410.))
            .min_w_0()
            .gap_1p5()
            .items_center()
            .pl(indent)
            .child(if expandable {
                Button::new((ns, idx * 2))
                    .ghost()
                    .xsmall()
                    .compact()
                    .icon(if expanded {
                        LucideIcon::ChevronDown
                    } else {
                        LucideIcon::ChevronRight
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_backup {
                            this.toggle_backup_expand(idx, cx);
                        } else {
                            this.toggle_restore_expand(idx, cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                div().w(px(20.)).flex_shrink_0().into_any_element()
            })
            .child(
                Checkbox::new((ns, idx * 2 + 1))
                    .checked(checked)
                    .indeterminate(indeterminate)
                    .on_click(cx.listener(move |this, next, _, cx| {
                        if is_backup {
                            this.on_backup_row_checked(idx, *next, cx);
                        } else {
                            this.on_restore_row_checked(idx, *next, cx);
                        }
                        cx.notify();
                    })),
            )
            .when(row.depth == 0, |r| {
                r.child(Icon::new(icon).size(px(14.)).text_color(if muted {
                    cx.theme().muted_foreground
                } else {
                    category_icon_color(row.category_id.as_ref(), cx)
                }))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .when(row.depth == 0 && !muted, |t| t.font_medium())
                    .text_color(if muted {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().foreground
                    })
                    .truncate()
                    .child(label),
            )
            .into_any_element()
    }

    fn render_auto_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let busy = self.busy;
        let is_weekly = self.adv.freq_idx == 1;
        let is_on_logon = self.adv.freq_idx == 2;
        let pw_status_text = if self.adv.password.is_some() || self.adv.dpapi_saved {
            tr(lang, K::PwStatSet)
        } else {
            tr(lang, K::PwStatOff)
        };
        let active_mode_title = tr(
            lang,
            if self.adv.incremental && self.adv.encrypt_enabled {
                K::ModeLabelEncInc
            } else if self.adv.incremental {
                K::ModeLabelInc
            } else if self.adv.encrypt_enabled {
                K::ModeLabelEncSnap
            } else {
                K::ModeLabelSnap
            },
        );

        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .px_6()
                    .py_4()
                    .gap_3()
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(cx.theme().radius_lg)
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Icon::new(LucideIcon::Shield)
                                            .size(px(16.))
                                            .text_color(cx.theme().primary),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .child(active_mode_title),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_3()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(if self.adv.incremental {
                                                        cx.theme().foreground
                                                    } else {
                                                        cx.theme().muted_foreground
                                                    })
                                                    .child(tr(lang, K::ChkMirrorSync)),
                                            )
                                            .child(
                                                Switch::new("adv-mirror")
                                                    .checked(self.adv.mirror)
                                                    .disabled(busy || !self.adv.incremental)
                                                    .on_change(cx.listener(|this, next, win, cx| {
                                                        this.adv.mirror = *next;
                                                        this.persist_ui_prefs(Some(win), cx);
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .child(tr(lang, K::ChkEncryptBackups)),
                                                    )
                                                    .child(
                                                        Tag::secondary()
                                                            .small()
                                                            .child(pw_status_text),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        Button::new("adv-set-pw")
                                                            .outline()
                                                            .small()
                                                            .disabled(busy)
                                                            .icon(LucideIcon::Lock)
                                                            .label(tr(lang, K::BtnSetPassword))
                                                            .on_click(cx.listener(|this, _, win, cx| {
                                                                this.toggle_or_set_backup_password(true, win, cx);
                                                            })),
                                                    )
                                                    .child(
                                                        Switch::new("adv-encrypt")
                                                            .checked(self.adv.encrypt_enabled)
                                                            .disabled(busy)
                                                            .on_change(cx.listener(|this, next, win, cx| {
                                                                this.adv.encrypt_enabled = *next;
                                                                if !*next {
                                                                    this.wipe_secrets();
                                                                    this.refresh_backup_summary();
                                                                    this.persist_ui_prefs(Some(win), cx);
                                                                    cx.notify();
                                                                } else {
                                                                    this.toggle_or_set_backup_password(true, win, cx);
                                                                }
                                                            })),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .pt_1()
                                    .justify_end()
                                    .child(
                                        Button::new("adv-sync-backup")
                                            .outline()
                                            .small()
                                            .disabled(busy)
                                            .icon(LucideIcon::FolderSync)
                                            .label(tr(lang, K::BtnSyncFromBackup))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.sync_auto_backup_from_tab(win, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(cx.theme().radius_lg)
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                Icon::new(LucideIcon::Clock)
                                                    .size(px(16.))
                                                    .text_color(cx.theme().info),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .child(tr(lang, K::CardAutoBackup)),
                                            ),
                                    )
                                    .child(
                                        Tag::secondary()
                                            .outline()
                                            .small()
                                            .child(self.adv.sched_status.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr(lang, K::FreqLabel)),
                                            )
                                            .child(Select::new(&self.select_adv_freq).small().disabled(busy)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr(lang, K::WeekdayLabel)),
                                            )
                                            .child(
                                                Select::new(&self.select_adv_day)
                                                    .small()
                                                    .disabled(busy || !is_weekly),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(120.))
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr(lang, K::TimeLabel)),
                                            )
                                            .child(
                                                Input::new(&self.edit_adv_time)
                                                    .small()
                                                    .disabled(busy || is_on_logon),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr(lang, K::AutoModeLabel)),
                                            )
                                            .child(Select::new(&self.select_adv_amode).small().disabled(busy)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr(lang, K::KeepLastLabel)),
                                            )
                                            .child(Select::new(&self.select_adv_keep).small().disabled(busy)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .pt_2()
                                    .gap_2()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        Button::new("adv-open-log")
                                            .ghost()
                                            .small()
                                            .icon(LucideIcon::FileText)
                                            .label(tr(lang, K::BtnOpenAutoLog))
                                            .on_click(cx.listener(|this, _, win, cx| {
                                                this.open_auto_backup_log(win, cx);
                                            })),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Button::new("adv-disable")
                                                    .outline()
                                                    .small()
                                                    .disabled(busy)
                                                    .label(tr(lang, K::BtnDisable))
                                                    .on_click(cx.listener(|this, _, win, cx| {
                                                        this.disable_schedule(win, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("adv-run-now")
                                                    .outline()
                                                    .small()
                                                    .disabled(busy)
                                                    .icon(LucideIcon::Play)
                                                    .label(tr(lang, K::BtnRunNow))
                                                    .on_click(cx.listener(|this, _, win, cx| {
                                                        this.run_auto_backup_now(win, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("adv-save-enable")
                                                    .primary()
                                                    .small()
                                                    .disabled(busy)
                                                    .icon(LucideIcon::Check)
                                                    .label(tr(lang, K::BtnSaveEnable))
                                                    .on_click(cx.listener(|this, _, win, cx| {
                                                        this.save_and_enable_schedule(win, cx);
                                                    })),
                                            ),
                                    ),
                            ),
                    ),
            )
    }

    fn render_log_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let line_count = self.log_lines.len();
        let item_sizes: Rc<Vec<Size<gpui_kit::gpui::Pixels>>> = Rc::new(
            self.log_lines
                .iter()
                .map(|_| size(px(800.), px(20.)))
                .collect(),
        );

        v_flex()
            .w_full()
            .h(px(176.))
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_4()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(LucideIcon::Terminal)
                                    .size(px(13.))
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(tr(lang, K::BtnLogShow)),
                            )
                            .child(Tag::secondary().small().child(format!("{line_count}"))),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("log-copy")
                                    .ghost()
                                    .xsmall()
                                    .icon(LucideIcon::Copy)
                                    .label(tr(lang, K::BtnCopyLog))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.copy_log_to_clipboard(win, cx);
                                    })),
                            )
                            .child(
                                Button::new("log-save")
                                    .ghost()
                                    .xsmall()
                                    .icon(LucideIcon::Save)
                                    .label(tr(lang, K::BtnSaveLog))
                                    .on_click(cx.listener(|this, _, win, cx| {
                                        this.save_log_to_file(win, cx);
                                    })),
                            )
                            .child(
                                Button::new("log-clear")
                                    .ghost()
                                    .xsmall()
                                    .icon(LucideIcon::Trash)
                                    .label(tr(lang, K::BtnClearLog))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_log();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_virtual_list(
                            cx.entity(),
                            "log-list",
                            item_sizes,
                            |this, range, _, cx| {
                                range
                                    .map(|idx| {
                                        let line =
                                            this.log_lines.get(idx).cloned().unwrap_or_default();
                                        let color = log_line_color(&line, cx);
                                        div()
                                            .id(("log-line", idx))
                                            .w_full()
                                            .h(px(20.))
                                            .px_4()
                                            .flex()
                                            .items_center()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_xs()
                                            .text_color(color)
                                            .truncate()
                                            .child(line)
                                            .into_any_element()
                                    })
                                    .collect()
                            },
                        )
                        .track_scroll(&self.log_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.log_scroll),
            )
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let busy = self.busy;
        let summary = match self.active_tab {
            0 => self.bk_summary_text.clone(),
            1 => self.restore.summary_text.clone(),
            _ => self.bk_sync_summary.clone(),
        };

        h_flex()
            .w_full()
            .h(px(40.))
            .px_4()
            .gap_3()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div().w(px(140.)).child(
                            Progress::new("footer-progress")
                                .value(self.progress_pct)
                                .loading(busy && self.progress_indeterminate),
                        ),
                    )
                    .child(
                        div()
                            .max_w(px(280.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(self.status_text.clone()),
                    )
                    .when(busy, |row| {
                        row.child(
                            Button::new("footer-cancel")
                                .danger()
                                .xsmall()
                                .icon(LucideIcon::X)
                                .label(tr(lang, K::BtnCancel))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_active_operation(cx);
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(summary),
                    )
                    .child(
                        Button::new("footer-log-toggle")
                            .outline()
                            .xsmall()
                            .selected(self.log_drawer_open)
                            .icon(if self.has_unread_log_alert && !self.log_drawer_open {
                                LucideIcon::TriangleAlert
                            } else {
                                LucideIcon::Terminal
                            })
                            .label(tr(
                                lang,
                                if self.log_drawer_open {
                                    K::BtnLogHide
                                } else {
                                    K::BtnLogShow
                                },
                            ))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.toggle_log_drawer(win, cx);
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::format_backup_details;

    #[test]
    fn format_backup_details_strips_only_boilerplate() {
        assert_eq!(format_backup_details("copy back"), "");
        assert_eq!(format_backup_details("chép trả lại"), "");
        assert_eq!(format_backup_details("复制恢复"), "");
        assert_eq!(format_backup_details("書き戻し"), "");
        assert_eq!(format_backup_details("복사 복원"), "");
        assert_eq!(format_backup_details("copiar de vuelta"), "");
        assert_eq!(format_backup_details("recopier"), "");
        assert_eq!(format_backup_details("zurückkopieren"), "");
        assert_eq!(
            format_backup_details("[2/5 sub-items] copy back"),
            "[2/5 sub-items]"
        );
        assert_eq!(
            format_backup_details("[partial sub-items] chép trả lại"),
            "[partial sub-items]"
        );
        assert_eq!(
            format_backup_details("copy back (close browser first)"),
            "copy back (close browser first)"
        );
        assert_eq!(
            format_backup_details("[1/3 sub-items] copy back (close browser first)"),
            "[1/3 sub-items] copy back (close browser first)"
        );
        assert_eq!(
            format_backup_details("copy back (needs Admin)"),
            "copy back (needs Admin)"
        );
        assert_eq!(
            format_backup_details("package reinstall picker"),
            "package reinstall picker"
        );
        assert_eq!(format_backup_details("reference only"), "reference only");
        assert_eq!(format_backup_details(""), "");
        assert_eq!(format_backup_details("] copy back"), "] copy back");
    }
}
