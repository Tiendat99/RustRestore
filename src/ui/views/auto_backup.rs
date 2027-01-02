use crate::i18n::{tr, K};
use crate::ui::state::RustRestoreApp;
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, v_virtual_list, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    StyledExt as _, TitleBar,
};
use gpui_kit::gpui::{
    div, img, prelude::px, size, Anchor, AnyElement, ClickEvent, Context, ExternalPaths, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Window,
};

impl RustRestoreApp {
    pub(super) fn render_auto_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
}
