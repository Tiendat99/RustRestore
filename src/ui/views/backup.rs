use super::{format_backup_details, tone_text_color};
use crate::i18n::{tr, K};
use crate::ui::profiles::BuiltInPreset;
use crate::ui::state::{BackupFilter, BackupSelectMode, RustRestoreApp};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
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

impl RustRestoreApp {
    pub(super) fn render_backup_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_backup_row(&self, idx: usize, cx: &mut Context<Self>) -> impl IntoElement {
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
}
