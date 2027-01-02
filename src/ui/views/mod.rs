//! Main GPUI application render tree: title bar, root folder strip, segmented tabs,
//! virtualized Backup/Restore tree tables, Auto-Backup card view, Log drawer, and footer.

mod auto_backup;
mod backup;
mod restore;

use super::state::{RustRestoreApp, VisibleRow};
use super::{
    CancelActiveOp, ClearLogShortcut, FocusSearch, OpenHelp, RefreshTab, SwitchTab1, SwitchTab2,
    SwitchTab3, ToggleLogDrawer,
};
use crate::i18n::{tr, Lang, K};
use crate::theme::CellTone;
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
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
use std::rc::Rc;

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
