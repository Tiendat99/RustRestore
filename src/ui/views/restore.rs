use super::tone_text_color;
use crate::i18n::{fmt_reinstall_btn, tr, K};
use crate::ui::state::{RestoreSelectMode, RowKind, RustRestoreApp};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::Select;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, v_virtual_list, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    StyledExt as _, TitleBar,
};
use gpui_kit::gpui::{
    div, img, prelude::FluentBuilder as _, px, size, Anchor, AnyElement, ClickEvent, Context,
    ExternalPaths, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, Window,
};
use std::rc::Rc;

impl RustRestoreApp {
    pub(super) fn render_restore_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_restore_row(
        &self,
        idx: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
}
