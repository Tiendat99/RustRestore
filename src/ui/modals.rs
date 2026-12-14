//! Native GPUI modal dialogs: alerts, confirmations, password strength prompt,
//! text prompt with folder picker, monospace report viewer, and searchable checklists.

use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    WindowExt as _,
};
use gpui_kit::gpui::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, ClipboardItem, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};

use crate::fs_ops::{format_bytes, probe_path, CACHE_DIR_EXCLUDES};
use crate::i18n::{fmt_modal_summary, tr, Lang, K};
use crate::runner::{AppDataChoice, CustomChoice};
use crate::theme::CellTone;
use crate::win::{appdata_local, appdata_roaming, browse_folder, AppPackage, PackageSource};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogTone {
    Info,
    Success,
    Warning,
    Danger,
}

fn tone_icon(tone: DialogTone, cx: &App) -> Icon {
    match tone {
        DialogTone::Info => Icon::new(LucideIcon::Info)
            .size(px(20.))
            .text_color(cx.theme().info),
        DialogTone::Success => Icon::new(LucideIcon::CircleCheck)
            .size(px(20.))
            .text_color(cx.theme().success),
        DialogTone::Warning => Icon::new(LucideIcon::TriangleAlert)
            .size(px(20.))
            .text_color(cx.theme().warning),
        DialogTone::Danger => Icon::new(LucideIcon::CircleX)
            .size(px(20.))
            .text_color(cx.theme().danger),
    }
}

pub fn password_strength_level(pw: &str) -> u8 {
    let chars = pw.chars().count();
    if chars < 6 {
        return 0;
    }
    let has_lower = pw.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = pw.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = pw.chars().any(|c| c.is_ascii_digit());
    let has_sym = pw.chars().any(|c| !c.is_alphanumeric());
    let classes = [has_lower, has_upper, has_digit, has_sym]
        .into_iter()
        .filter(|&b| b)
        .count();
    let mut score = 1u8;
    if chars >= 10 {
        score += 1;
    }
    if classes >= 3 {
        score += 1;
    }
    if chars >= 14 && classes >= 3 {
        score = 3;
    }
    score.min(3)
}

pub fn open_alert_dialog(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    tone: DialogTone,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = title.into();
    let message: SharedString = message.into();
    let ok_label: SharedString = tr(lang, K::DlgOk).into();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        alert
            .centered()
            .width(px(460.))
            .icon(tone_icon(tone, cx))
            .title(title.clone())
            .description(message.clone())
            .ok_text(ok_label.clone())
            .show_cancel(false)
    });
}

#[allow(clippy::too_many_arguments)]
pub fn open_confirm_dialog<F>(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    tone: DialogTone,
    ok_label: impl Into<SharedString>,
    cancel_label: impl Into<SharedString>,
    danger: bool,
    on_confirm: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(&mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    let message: SharedString = message.into();
    let ok_label: SharedString = ok_label.into();
    let cancel_label: SharedString = cancel_label.into();
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let on_confirm = on_confirm.clone();
        alert
            .centered()
            .width(px(480.))
            .confirm()
            .icon(tone_icon(tone, cx))
            .title(title.clone())
            .description(message.clone())
            .ok_text(ok_label.clone())
            .ok_variant(if danger {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            })
            .cancel_text(cancel_label.clone())
            .on_ok(move |_, win, cx| {
                on_confirm(win, cx);
                true
            })
    });
}

struct RestoreConfirmBody {
    message: SharedString,
    checkbox_label: Option<SharedString>,
    close_apps: bool,
}

impl Render for RestoreConfirmBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().foreground)
                    .child(self.message.clone()),
            )
            .when_some(self.checkbox_label.clone(), |col, label| {
                col.child(
                    div()
                        .p_2()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            Switch::new("restore-close-apps")
                                .checked(self.close_apps)
                                .label(label)
                                .on_change(cx.listener(|this, checked, _, cx| {
                                    this.close_apps = *checked;
                                    cx.notify();
                                })),
                        ),
                )
            })
    }
}

pub fn open_restore_confirm_dialog<F>(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    close_apps_label: Option<SharedString>,
    lang: Lang,
    on_confirm: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(bool, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    let default_checked = close_apps_label.is_some();
    let body = cx.new(|_| RestoreConfirmBody {
        message: message.into(),
        checkbox_label: close_apps_label,
        close_apps: default_checked,
    });
    let on_confirm = Rc::new(on_confirm);
    let ok_label: SharedString = tr(lang, K::BtnYes).into();
    let cancel_label: SharedString = tr(lang, K::BtnNo).into();

    window.open_dialog(cx, move |dialog, _, cx| {
        let body_view = body.clone();
        let on_confirm = on_confirm.clone();
        let body_for_ok = body.clone();
        let ok_lbl = ok_label.clone();
        let cancel_lbl = cancel_label.clone();

        dialog
            .centered()
            .width(px(520.))
            .title(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(tone_icon(DialogTone::Warning, cx))
                    .child(title.clone()),
            )
            .child(body_view)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("restore-confirm-cancel")
                            .label(cancel_lbl)
                            .on_click(|_, win, cx| {
                                win.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("restore-confirm-ok")
                            .primary()
                            .label(ok_lbl)
                            .on_click(move |_, win, cx| {
                                let should_close_apps = body_for_ok.read(cx).close_apps;
                                win.close_dialog(cx);
                                on_confirm(should_close_apps, win, cx);
                            }),
                    ),
            )
    });
}

struct TextViewerBody {
    content: String,
    lines: Vec<String>,
    copied: bool,
    copy_label: SharedString,
    copied_label: SharedString,
}

impl Render for TextViewerBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .h(px(360.))
                    .w_full()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_y_scrollbar()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .children(self.lines.iter().enumerate().map(|(i, line)| {
                        div()
                            .id(("viewer-line", i))
                            .w_full()
                            .py(px(1.))
                            .child(if line.is_empty() {
                                SharedString::from(" ")
                            } else {
                                SharedString::from(line.clone())
                            })
                    })),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("viewer-copy")
                            .ghost()
                            .small()
                            .icon(if self.copied {
                                LucideIcon::Check
                            } else {
                                LucideIcon::Copy
                            })
                            .label(if self.copied {
                                self.copied_label.clone()
                            } else {
                                self.copy_label.clone()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    this.content.clone(),
                                ));
                                this.copied = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} lines", self.lines.len())),
                    ),
            )
    }
}

pub fn open_text_viewer_dialog(
    title: impl Into<SharedString>,
    content: &str,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = title.into();
    let lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let viewer = cx.new(|_| TextViewerBody {
        content: content.to_string(),
        lines,
        copied: false,
        copy_label: tr(lang, K::BtnCopyLog).into(),
        copied_label: tr(lang, K::MsgLogCopied).into(),
    });
    let close_label: SharedString = tr(lang, K::DlgOk).into();

    window.open_dialog(cx, move |dialog, _, _| {
        let viewer_view = viewer.clone();
        let close_lbl = close_label.clone();
        dialog
            .centered()
            .width(px(680.))
            .title(title.clone())
            .child(viewer_view)
            .footer(
                DialogFooter::new().child(
                    Button::new("viewer-ok")
                        .primary()
                        .label(close_lbl)
                        .on_click(|_, win, cx| win.close_dialog(cx)),
                ),
            )
    });
}

struct TextPromptBody {
    prompt: SharedString,
    input: Entity<InputState>,
    with_folder_browse: bool,
    browse_label: SharedString,
    _sub: Subscription,
}

impl Render for TextPromptBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.prompt.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.input).cleanable(true)),
                    )
                    .when(self.with_folder_browse, |row| {
                        row.child(
                            Button::new("prompt-browse-folder")
                                .outline()
                                .icon(LucideIcon::FolderOpen)
                                .label(self.browse_label.clone())
                                .on_click(cx.listener(|this, _, win, cx| {
                                    if let Some(p) = browse_folder(0, &this.prompt) {
                                        let disp = p.to_string_lossy().to_string();
                                        this.input.update(cx, |inp, cx| {
                                            inp.set_value(disp, win, cx);
                                        });
                                    }
                                })),
                        )
                    }),
            )
    }
}

#[allow(clippy::too_many_arguments)]
pub fn open_text_prompt_dialog<F>(
    title: impl Into<SharedString>,
    prompt: impl Into<SharedString>,
    initial: &str,
    with_folder_browse: bool,
    lang: Lang,
    on_submit: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(String, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    let initial_str = initial.to_string();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial_str));
    let on_submit = Rc::new(on_submit);
    let submit_for_enter = on_submit.clone();
    let input_for_enter = input.clone();
    let sub = window.subscribe(&input, cx, move |_, ev: &InputEvent, win, cx| {
        if matches!(ev, InputEvent::PressEnter { .. }) {
            let val = input_for_enter.read(cx).value().trim().to_string();
            if !val.is_empty() {
                win.close_dialog(cx);
                submit_for_enter(val, win, cx);
            }
        }
    });

    let body = cx.new(|_| TextPromptBody {
        prompt: prompt.into(),
        input: input.clone(),
        with_folder_browse,
        browse_label: tr(lang, K::DlgBrowse).into(),
        _sub: sub,
    });
    input.update(cx, |inp, cx| inp.focus(window, cx));

    let ok_label: SharedString = tr(lang, K::DlgOk).into();
    let cancel_label: SharedString = tr(lang, K::BtnCancel).into();

    window.open_dialog(cx, move |dialog, _, _| {
        let body_view = body.clone();
        let inp_ok = input.clone();
        let on_submit = on_submit.clone();
        let ok_lbl = ok_label.clone();
        let cancel_lbl = cancel_label.clone();

        dialog
            .centered()
            .width(px(500.))
            .title(title.clone())
            .child(body_view)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("prompt-cancel")
                            .label(cancel_lbl)
                            .on_click(|_, win, cx| win.close_dialog(cx)),
                    )
                    .child(Button::new("prompt-ok").primary().label(ok_lbl).on_click(
                        move |_, win, cx| {
                            let val = inp_ok.read(cx).value().trim().to_string();
                            if !val.is_empty() {
                                win.close_dialog(cx);
                                on_submit(val, win, cx);
                            }
                        },
                    )),
            )
    });
}

struct PasswordPromptBody {
    prompt: SharedString,
    require_confirm: bool,
    lang: Lang,
    input_pw: Entity<InputState>,
    input_confirm: Option<Entity<InputState>>,
    error_text: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl PasswordPromptBody {
    fn validate(&mut self, cx: &App) -> Option<String> {
        let pw = self.input_pw.read(cx).value().to_string();
        if pw.is_empty() {
            self.error_text = Some(tr(self.lang, K::MsgEnterPw).into());
            return None;
        }
        if let Some(ref conf) = self.input_confirm {
            let pw2 = conf.read(cx).value().to_string();
            if pw != pw2 {
                self.error_text = Some(tr(self.lang, K::MsgPwMismatch).into());
                return None;
            }
        }
        self.error_text = None;
        Some(pw)
    }
}

impl Render for PasswordPromptBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pw_str = self.input_pw.read(cx).value().to_string();
        let level = password_strength_level(&pw_str);
        let (strength_pct, strength_lbl, strength_color) = match level {
            0 => (25.0, tr(self.lang, K::PwStrengthWeak), cx.theme().danger),
            1 => (50.0, tr(self.lang, K::PwStrengthFair), cx.theme().warning),
            2 => (75.0, tr(self.lang, K::PwStrengthGood), cx.theme().info),
            _ => (
                100.0,
                tr(self.lang, K::PwStrengthStrong),
                cx.theme().success,
            ),
        };

        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.prompt.clone()),
            )
            .child(Input::new(&self.input_pw).mask_toggle())
            .when_some(self.input_confirm.as_ref(), |col, conf| {
                col.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(self.lang, K::PromptConfirmPw)),
                        )
                        .child(Input::new(conf).mask_toggle()),
                )
            })
            .when(self.require_confirm && !pw_str.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_1()
                        .child(
                            Progress::new("pw-strength-bar")
                                .value(strength_pct)
                                .color(strength_color),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(strength_color)
                                .child(strength_lbl),
                        ),
                )
            })
            .when_some(self.error_text.clone(), |col, err| {
                col.child(div().text_xs().text_color(cx.theme().danger).child(err))
            })
    }
}

pub fn open_password_dialog<F>(
    title: impl Into<SharedString>,
    prompt: impl Into<SharedString>,
    require_confirm: bool,
    lang: Lang,
    on_submit: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(String, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    let input_pw = cx.new(|cx| InputState::new(window, cx).masked(true));
    let input_confirm = require_confirm.then(|| {
        cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr(lang, K::PromptConfirmPw))
        })
    });

    let body = cx.new(|cx| {
        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &input_pw,
            |this: &mut PasswordPromptBody, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.error_text = None;
                    cx.notify();
                }
            },
        ));
        if let Some(ref conf) = input_confirm {
            subs.push(cx.subscribe(
                conf,
                |this: &mut PasswordPromptBody, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.error_text = None;
                        cx.notify();
                    }
                },
            ));
        }
        PasswordPromptBody {
            prompt: prompt.into(),
            require_confirm,
            lang,
            input_pw: input_pw.clone(),
            input_confirm: input_confirm.clone(),
            error_text: None,
            _subs: subs,
        }
    });

    let on_submit = Rc::new(on_submit);
    let submit_enter = on_submit.clone();
    let body_enter = body.clone();
    window
        .subscribe(&input_pw, cx, move |_, ev: &InputEvent, win, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let valid = body_enter.update(cx, |b, cx| {
                    let res = b.validate(cx);
                    cx.notify();
                    res
                });
                if let Some(pw) = valid {
                    win.close_dialog(cx);
                    submit_enter(pw, win, cx);
                }
            }
        })
        .detach();
    if let Some(ref conf) = input_confirm {
        let submit_conf = on_submit.clone();
        let body_conf = body.clone();
        window
            .subscribe(conf, cx, move |_, ev: &InputEvent, win, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let valid = body_conf.update(cx, |b, cx| {
                        let res = b.validate(cx);
                        cx.notify();
                        res
                    });
                    if let Some(pw) = valid {
                        win.close_dialog(cx);
                        submit_conf(pw, win, cx);
                    }
                }
            })
            .detach();
    }

    input_pw.update(cx, |inp, cx| inp.focus(window, cx));

    let ok_label: SharedString = tr(lang, K::DlgOk).into();
    let cancel_label: SharedString = tr(lang, K::BtnCancel).into();

    window.open_dialog(cx, move |dialog, _, _| {
        let body_view = body.clone();
        let body_ok = body.clone();
        let on_submit = on_submit.clone();
        let ok_lbl = ok_label.clone();
        let cancel_lbl = cancel_label.clone();

        dialog
            .centered()
            .width(px(440.))
            .title(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(LucideIcon::Lock).size(px(18.)))
                    .child(title.clone()),
            )
            .child(body_view)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("pw-cancel")
                            .label(cancel_lbl)
                            .on_click(|_, win, cx| win.close_dialog(cx)),
                    )
                    .child(Button::new("pw-ok").primary().label(ok_lbl).on_click(
                        move |_, win, cx| {
                            let valid = body_ok.update(cx, |b, cx| {
                                let res = b.validate(cx);
                                cx.notify();
                                res
                            });
                            if let Some(pw) = valid {
                                win.close_dialog(cx);
                                on_submit(pw, win, cx);
                            }
                        },
                    )),
            )
    });
}

#[derive(Clone)]
pub struct ChecklistItem {
    pub label: String,
    pub detail: String,
    pub badge: String,
    pub checked: bool,
    pub bytes: u64,
    pub source_tag: Option<PackageSource>,
    pub detail_tone: CellTone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChecklistMode {
    AppData,
    CustomPaths,
    Packages,
}

struct ChecklistBody {
    mode: ChecklistMode,
    lang: Lang,
    items: Vec<ChecklistItem>,
    search: Entity<InputState>,
    source_filter: Option<PackageSource>,
    selected_row: Option<usize>,
    _search_sub: Subscription,
}

impl ChecklistBody {
    fn visible_indices(&self, cx: &App) -> Vec<usize> {
        let q = self.search.read(cx).value().trim().to_ascii_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if let Some(src) = self.source_filter {
                    if item.source_tag != Some(src) {
                        return false;
                    }
                }
                if q.is_empty() {
                    return true;
                }
                item.label.to_ascii_lowercase().contains(&q)
                    || item.detail.to_ascii_lowercase().contains(&q)
                    || item.badge.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn summary_text(&self) -> String {
        let selected = self.items.iter().filter(|i| i.checked).count();
        let total_bytes: u64 = self
            .items
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.bytes)
            .sum();
        fmt_modal_summary(self.lang, selected, self.items.len(), total_bytes)
    }

    fn add_custom_path(&mut self, path: std::path::PathBuf) {
        let key = path.to_string_lossy().to_string();
        if self
            .items
            .iter()
            .any(|it| it.label.eq_ignore_ascii_case(&key))
        {
            return;
        }
        let bytes = probe_path(&path, CACHE_DIR_EXCLUDES, 256).bytes;
        let badge = if bytes > 0 {
            format_bytes(bytes)
        } else {
            tr(self.lang, K::BadgeReady).to_string()
        };
        self.items.push(ChecklistItem {
            label: key,
            detail: String::new(),
            badge,
            checked: true,
            bytes,
            source_tag: None,
            detail_tone: CellTone::Text,
        });
    }
}

impl Render for ChecklistBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices(cx);
        let summary = self.summary_text();
        let lang = self.lang;

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).small().cleanable(true)),
                    )
                    .child(
                        Button::new("chk-all")
                            .outline()
                            .small()
                            .label(tr(lang, K::DlgCheckAll))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let idxs = this.visible_indices(cx);
                                for i in idxs {
                                    this.items[i].checked = true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("chk-none")
                            .outline()
                            .small()
                            .label(tr(lang, K::DlgUncheckAll))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let idxs = this.visible_indices(cx);
                                for i in idxs {
                                    this.items[i].checked = false;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(self.mode == ChecklistMode::Packages, |col| {
                let is_all = self.source_filter.is_none();
                let is_wg = self.source_filter == Some(PackageSource::Winget);
                let is_sc = self.source_filter == Some(PackageSource::Scoop);
                let is_ch = self.source_filter == Some(PackageSource::Chocolatey);
                col.child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("pkg-filter-all")
                                .small()
                                .ghost()
                                .selected(is_all)
                                .label(tr(lang, K::FilterAll))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.source_filter = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pkg-filter-winget")
                                .small()
                                .ghost()
                                .selected(is_wg)
                                .label("Winget")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.source_filter = Some(PackageSource::Winget);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pkg-filter-scoop")
                                .small()
                                .ghost()
                                .selected(is_sc)
                                .label("Scoop")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.source_filter = Some(PackageSource::Scoop);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pkg-filter-choco")
                                .small()
                                .ghost()
                                .selected(is_ch)
                                .label("Choco")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.source_filter = Some(PackageSource::Chocolatey);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(self.mode == ChecklistMode::CustomPaths, |col| {
                col.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("custom-add-folder")
                                .outline()
                                .small()
                                .icon(LucideIcon::FolderPlus)
                                .label(tr(lang, K::DlgAddFolder))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let recv = cx.prompt_for_paths(PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: true,
                                        prompt: Some(tr(this.lang, K::DlgSelectAddFolder).into()),
                                    });
                                    let entity = cx.entity().downgrade();
                                    win.spawn(cx, async move |cx| {
                                        if let Ok(Ok(Some(paths))) = recv.await {
                                            let _ = cx.update(|_, cx| {
                                                let _ = entity.update(cx, |this, cx| {
                                                    for p in paths {
                                                        this.add_custom_path(p);
                                                    }
                                                    cx.notify();
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            Button::new("custom-add-file")
                                .outline()
                                .small()
                                .icon(LucideIcon::FilePlus)
                                .label(tr(lang, K::DlgAddFile))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let recv = cx.prompt_for_paths(PathPromptOptions {
                                        files: true,
                                        directories: false,
                                        multiple: true,
                                        prompt: Some(tr(this.lang, K::DlgSelectAddFile).into()),
                                    });
                                    let entity = cx.entity().downgrade();
                                    win.spawn(cx, async move |cx| {
                                        if let Ok(Ok(Some(paths))) = recv.await {
                                            let _ = cx.update(|_, cx| {
                                                let _ = entity.update(cx, |this, cx| {
                                                    for p in paths {
                                                        this.add_custom_path(p);
                                                    }
                                                    cx.notify();
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            Button::new("custom-remove-selected")
                                .ghost()
                                .small()
                                .icon(LucideIcon::Trash)
                                .disabled(self.selected_row.is_none())
                                .label(tr(lang, K::BtnRemove))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(idx) = this.selected_row.take() {
                                        if idx < this.items.len() {
                                            this.items.remove(idx);
                                            cx.notify();
                                        }
                                    }
                                })),
                        ),
                )
            })
            .child(
                div()
                    .h(px(340.))
                    .w_full()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .overflow_y_scrollbar()
                    .child(v_flex().w_full().children(visible.into_iter().map(|idx| {
                        let item = &self.items[idx];
                        let is_selected = self.selected_row == Some(idx);
                        let badge = item.badge.clone();
                        let label = item.label.clone();
                        let detail = item.detail.clone();
                        let checked = item.checked;
                        let detail_color = match item.detail_tone {
                            CellTone::Green => cx.theme().success,
                            CellTone::Amber => cx.theme().warning,
                            CellTone::Muted => cx.theme().muted_foreground,
                            CellTone::Text => cx.theme().muted_foreground,
                        };

                        h_flex()
                            .id(("chk-row", idx))
                            .w_full()
                            .min_h(px(36.))
                            .px_3()
                            .py_1p5()
                            .gap_2p5()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .when(is_selected, |row| row.bg(cx.theme().list_active))
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_row = Some(idx);
                                cx.notify();
                            }))
                            .child(Checkbox::new(("chk-box", idx)).checked(checked).on_click(
                                cx.listener(move |this, next, _, cx| {
                                    this.items[idx].checked = *next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(label),
                                    )
                                    .when(!detail.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_xs()
                                                .text_color(detail_color)
                                                .truncate()
                                                .child(detail),
                                        )
                                    }),
                            )
                            .when(!badge.is_empty(), |row| {
                                row.child(Tag::secondary().small().child(badge))
                            })
                    }))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(summary),
            )
    }
}

pub fn open_appdata_picker_dialog<F>(
    choices: &[AppDataChoice],
    lang: Lang,
    on_apply: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(Vec<AppDataChoice>, &mut Window, &mut App) + 'static,
{
    let items: Vec<ChecklistItem> = choices
        .iter()
        .map(|c| ChecklistItem {
            label: c.label(),
            detail: String::new(),
            badge: c.badge.clone(),
            checked: c.checked,
            bytes: c.bytes,
            source_tag: None,
            detail_tone: CellTone::Text,
        })
        .collect();
    let orig: Vec<AppDataChoice> = choices.to_vec();

    open_checklist_dialog(
        tr(lang, K::TitleAppDataPicker),
        ChecklistMode::AppData,
        items,
        lang,
        move |edited, win, cx| {
            let updated = orig
                .iter()
                .zip(edited.iter())
                .map(|(o, e)| {
                    let mut c = o.clone();
                    c.checked = e.checked;
                    c
                })
                .collect();
            on_apply(updated, win, cx);
        },
        window,
        cx,
    );
}

pub fn open_custom_paths_picker_dialog<F>(
    choices: &[CustomChoice],
    lang: Lang,
    on_apply: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(Vec<CustomChoice>, &mut Window, &mut App) + 'static,
{
    let items: Vec<ChecklistItem> = choices
        .iter()
        .map(|c| ChecklistItem {
            label: c.path.to_string_lossy().to_string(),
            detail: String::new(),
            badge: c.badge.clone(),
            checked: c.checked,
            bytes: c.bytes,
            source_tag: None,
            detail_tone: CellTone::Text,
        })
        .collect();

    open_checklist_dialog(
        tr(lang, K::TitleCustomPicker),
        ChecklistMode::CustomPaths,
        items,
        lang,
        move |edited, win, cx| {
            let updated = edited
                .into_iter()
                .map(|e| CustomChoice {
                    path: std::path::PathBuf::from(&e.label),
                    badge: e.badge,
                    checked: e.checked,
                    bytes: e.bytes,
                })
                .collect();
            on_apply(updated, win, cx);
        },
        window,
        cx,
    );
}

pub fn open_packages_picker_dialog<F>(
    packages: &[AppPackage],
    selected_keys: &[String],
    lang: Lang,
    on_apply: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(Vec<String>, &mut Window, &mut App) + 'static,
{
    let installed_tag = tr(lang, K::PkgInstalledTag);
    let items: Vec<ChecklistItem> = packages
        .iter()
        .map(|pkg| {
            let checked = selected_keys.contains(&pkg.key());
            let ver = pkg
                .version
                .clone()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| tr(lang, K::VerLatest).to_string());
            let label = pkg
                .extra
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|ex| format!("{} ({})", pkg.id, ex))
                .unwrap_or_else(|| pkg.id.clone());
            ChecklistItem {
                label,
                detail: format!("{} · {}", pkg.id, ver),
                badge: format!("{} {}", pkg.source.label(), installed_tag)
                    .trim()
                    .to_string(),
                checked,
                bytes: 0,
                source_tag: Some(pkg.source),
                detail_tone: CellTone::Text,
            }
        })
        .collect();
    let orig: Vec<AppPackage> = packages.to_vec();

    open_checklist_dialog(
        tr(lang, K::TitlePackagesPicker),
        ChecklistMode::Packages,
        items,
        lang,
        move |edited, win, cx| {
            let keys = orig
                .iter()
                .zip(edited.iter())
                .filter(|(_, e)| e.checked)
                .map(|(p, _)| p.key())
                .collect();
            on_apply(keys, win, cx);
        },
        window,
        cx,
    );
}

fn open_checklist_dialog<F>(
    title: impl Into<SharedString>,
    mode: ChecklistMode,
    items: Vec<ChecklistItem>,
    lang: Lang,
    on_apply: F,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(Vec<ChecklistItem>, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, K::SearchCue)));
    let body = cx.new(|cx| {
        let search_sub = cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        ChecklistBody {
            mode,
            lang,
            items,
            search: search.clone(),
            source_filter: None,
            selected_row: None,
            _search_sub: search_sub,
        }
    });
    let on_apply = Rc::new(on_apply);
    let ok_label: SharedString = tr(lang, K::DlgOk).into();
    let cancel_label: SharedString = tr(lang, K::BtnCancel).into();

    window.open_dialog(cx, move |dialog, _, _| {
        let body_view = body.clone();
        let body_ok = body.clone();
        let on_apply = on_apply.clone();
        let ok_lbl = ok_label.clone();
        let cancel_lbl = cancel_label.clone();

        dialog
            .centered()
            .width(px(620.))
            .title(title.clone())
            .child(body_view)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("checklist-cancel")
                            .label(cancel_lbl)
                            .on_click(|_, win, cx| win.close_dialog(cx)),
                    )
                    .child(
                        Button::new("checklist-ok")
                            .primary()
                            .label(ok_lbl)
                            .on_click(move |_, win, cx| {
                                let edited = body_ok.read(cx).items.clone();
                                win.close_dialog(cx);
                                on_apply(edited, win, cx);
                            }),
                    ),
            )
    });
}

#[allow(dead_code)]
fn _ensure_appdata_paths_used() {
    let _ = (appdata_roaming(), appdata_local());
}

#[cfg(test)]
mod tests {
    use super::password_strength_level;

    #[test]
    fn password_strength_levels_behave_as_expected() {
        assert_eq!(password_strength_level(""), 0);
        assert_eq!(password_strength_level("abc"), 0);
        assert_eq!(password_strength_level("abcdef"), 1);
        assert_eq!(password_strength_level("Abcdef12!"), 2);
        assert_eq!(password_strength_level("LongSecurePassphrase123!"), 3);
    }
}
