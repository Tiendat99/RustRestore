use crate::discovery::{clean_root_input, is_cloud_synced_path, is_same_drive_as_os};
use crate::i18n::{fmt_cli_tools_status, tr, K};
use crate::runner::spawn_appdata_scan_worker;
use crate::targets::ItemStrategy;
use crate::ui::modals::{
    open_alert_dialog, open_appdata_picker_dialog, open_custom_paths_picker_dialog,
    open_packages_picker_dialog, open_text_viewer_dialog, DialogTone,
};
use crate::ui::state::RustRestoreApp;
use crate::updater::CURRENT_VERSION;
use crate::win::CancelToken;
use gpui_kit::gpui::{Context, Window};

impl RustRestoreApp {
    pub fn show_help_about(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let body = format!(
            "Rust Restore v{CURRENT_VERSION}\n\n{}",
            tr(lang, K::HelpAboutBody)
        );
        open_alert_dialog(
            tr(lang, K::TitleHelpAbout),
            body,
            DialogTone::Info,
            lang,
            window,
            cx,
        );
    }

    pub fn show_readiness_checklist(&self, window: &mut Window, cx: &mut Context<Self>) {
        let root_raw = self.root_input_text(cx);
        let root_path = clean_root_input(&root_raw);
        let backup_root = root_path.to_string_lossy().to_string();
        let has_root = !root_path.as_os_str().is_empty();
        let same_drive_as_os = has_root && is_same_drive_as_os(&root_path);
        let cloud_synced = has_root && is_cloud_synced_path(&root_path);

        let mut wifi_selected = false;
        let mut chromium_selected = false;
        let mut ssh_selected = false;
        let mut package_list_selected = false;
        for (p, chk) in self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
        {
            if !chk {
                continue;
            }
            match p.item.strategy {
                ItemStrategy::WiFiProfiles => wifi_selected = true,
                ItemStrategy::ChromiumBrowser { .. } => chromium_selected = true,
                ItemStrategy::AppsList => package_list_selected = true,
                _ => {}
            }
            if p.item.id == "ssh" {
                ssh_selected = true;
            }
        }

        let latest = self.restore.snapshots.first();
        let input = crate::readiness::ReadinessInput {
            backup_root,
            same_drive_as_os,
            cloud_synced,
            encrypted_enabled: self.adv.encrypt_enabled,
            has_snapshot: latest.is_some(),
            latest_snapshot_name: latest.map(|s| s.display_name.clone()),
            latest_snapshot_encrypted: latest.is_some_and(|s| s.encrypted),
            latest_snapshot_incomplete: latest.is_some_and(|s| s.incomplete),
            wifi_selected,
            chromium_selected,
            ssh_selected,
            package_list_selected,
            winget_count: latest.map_or(0, |s| s.winget_packages.len()),
            scoop_count: latest.map_or(0, |s| s.scoop_packages.len()),
            choco_count: latest.map_or(0, |s| s.choco_packages.len()),
            is_admin: self.is_admin,
        };
        let report = crate::readiness::format_readiness_report(&input);
        open_text_viewer_dialog(
            "Pre-Format Readiness Checklist",
            &report,
            self.lang,
            window,
            cx,
        );
    }

    pub fn show_cli_tools_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let (wg, sc, ch) = self.adv.tools_status.unwrap_or((false, false, false));
        let flag = |ok: bool| {
            tr(
                lang,
                if ok {
                    K::ToolAvailable
                } else {
                    K::ToolNotFound
                },
            )
        };
        let body = fmt_cli_tools_status(lang, flag(wg), flag(sc), flag(ch));
        open_alert_dialog(
            tr(lang, K::MenuPackageTools),
            body,
            DialogTone::Info,
            lang,
            window,
            cx,
        );
    }

    pub fn open_appdata_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backup.appdata.is_empty() {
            if self.busy {
                return;
            }
            let cancel = CancelToken::new();
            self.active_cancel = Some(cancel.clone());
            self.begin_worker(
                tr(self.lang, K::ScanningAppData),
                tr(self.lang, K::ScanningAppData),
                cx,
            );
            spawn_appdata_scan_worker(self.tx.clone(), true, Some(cancel));
            return;
        }
        let lang = self.lang;
        let choices = self.backup.appdata.clone();
        let entity = cx.entity().downgrade();
        open_appdata_picker_dialog(
            &choices,
            lang,
            move |updated, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.backup.appdata = updated;
                    this.backup.appdata_tree.clear();
                    this.backup.appdata_expanded.clear();
                    this.rebuild_backup_tree(cx);
                    this.refresh_backup_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn open_custom_paths_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let choices = self.backup.custom.clone();
        let entity = cx.entity().downgrade();
        open_custom_paths_picker_dialog(
            &choices,
            lang,
            move |updated, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.backup.custom = updated;
                    this.backup.custom_tree.clear();
                    this.backup.custom_expanded.clear();
                    this.rebuild_backup_tree(cx);
                    this.refresh_backup_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn open_packages_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let pkgs = snap.all_packages();
        if pkgs.is_empty() {
            return;
        }
        let lang = self.lang;
        let selected_keys = self.restore.package_keys.clone();
        let entity = cx.entity().downgrade();
        open_packages_picker_dialog(
            &pkgs,
            &selected_keys,
            lang,
            move |keys, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.restore.package_keys = keys;
                    this.refresh_restore_summary();
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }
}
