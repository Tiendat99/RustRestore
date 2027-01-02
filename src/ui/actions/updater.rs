use crate::i18n::{
    fmt_update_available_prompt, fmt_update_check_failed, fmt_update_failed_msg,
    fmt_update_no_releases, fmt_update_up_to_date, tr, K,
};
use crate::ui::modals::{open_alert_dialog, open_confirm_dialog, DialogTone};
use crate::ui::state::RustRestoreApp;
use crate::updater::{
    spawn_apply_update_worker, spawn_check_update_worker, verify_dir_writable, CheckOutcome,
    CURRENT_VERSION,
};
use crate::win::CancelToken;
use gpui_kit::gpui::{Context, Window};

impl RustRestoreApp {
    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        self.begin_worker(
            tr(lang, K::StatusCheckingUpdate),
            tr(lang, K::LogCheckingUpdate),
            cx,
        );
        self.progress_pct = 20.0;
        self.progress_indeterminate = false;
        spawn_check_update_worker(self.tx.clone(), cancel);
    }

    pub(super) fn handle_update_check_result(
        &mut self,
        res: Result<CheckOutcome, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        self.finish_worker(res.is_ok(), cx);
        match res {
            Err(err) => {
                let msg = fmt_update_check_failed(lang, &err);
                self.append_log(format!("[Update] {err}"));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Warning,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::NoReleasesYet) => {
                let msg = fmt_update_no_releases(lang, CURRENT_VERSION);
                self.append_log(format!(
                    "[Update] {} (v{CURRENT_VERSION})",
                    tr(lang, K::MsgNoReleasesYet)
                ));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Info,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::Ready(info)) if !info.has_update => {
                let msg = fmt_update_up_to_date(lang, &info.current_version, &info.latest_version);
                self.append_log(format!(
                    "[OK] Rust Restore v{} is up to date (GitHub: v{}).",
                    info.current_version, info.latest_version
                ));
                open_alert_dialog(
                    tr(lang, K::TitleAppUpdate),
                    msg,
                    DialogTone::Success,
                    lang,
                    window,
                    cx,
                );
            }
            Ok(CheckOutcome::Ready(info)) => {
                if let Err(e) = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(verify_dir_writable))
                    .transpose()
                {
                    let msg = fmt_update_failed_msg(lang, &format!("{e:#}"));
                    open_alert_dialog(
                        tr(lang, K::TitleUpdateFailed),
                        msg,
                        DialogTone::Danger,
                        lang,
                        window,
                        cx,
                    );
                    return;
                }
                let prompt = fmt_update_available_prompt(
                    lang,
                    &info.current_version,
                    &info.latest_version,
                    &info.release_name,
                    &info.published_date,
                    &info.notes_preview,
                );
                let entity = cx.entity().downgrade();
                let rel = info.release;
                let cur = info.current_version;
                let lat = info.latest_version;
                open_confirm_dialog(
                    tr(lang, K::TitleAppUpdate),
                    prompt,
                    DialogTone::Info,
                    tr(lang, K::BtnYes),
                    tr(lang, K::BtnNo),
                    false,
                    move |_, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            let cancel = CancelToken::new();
                            this.active_cancel = Some(cancel.clone());
                            this.begin_worker(
                                tr(lang, K::StatusDownloadingUpdate),
                                &format!("[Update] v{cur} -> v{lat}"),
                                cx,
                            );
                            spawn_apply_update_worker(this.tx.clone(), rel.clone(), lang, cancel);
                        });
                    },
                    window,
                    cx,
                );
            }
        }
    }
}
