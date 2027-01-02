use crate::discovery::{
    compare_snapshots_report, delete_entry_from_snapshot_lang, update_custom_entry_target_lang,
};
use crate::fs_ops::format_bytes;
use crate::i18n::{
    fmt_confirm_delete_item, fmt_confirm_delete_snap, fmt_decrypt_snap_prompt,
    fmt_edit_target_prompt, fmt_encrypt_snap_prompt, fmt_log_deleted_item,
    fmt_log_starting_restore, fmt_log_updated_target, fmt_low_disk_space_confirm,
    fmt_running_apps_warn, fmt_unlock_snap_prompt, tr, K,
};
use crate::runner::{
    build_restore_warning_lang, collect_restore_entries, required_restore_temp_bytes,
    running_restore_processes, spawn_delete_snapshot_worker, spawn_restore_worker,
    spawn_snapshot_crypto_worker, spawn_verify_snapshot_worker, RestoreOptions,
    VerifySnapshotRequest,
};
use crate::targets::{build_builtin_items, find_steam_dir, EntryKind, ItemStrategy, ManifestEntry};
use crate::ui::modals::{
    open_alert_dialog, open_confirm_dialog, open_password_dialog, open_restore_confirm_dialog,
    open_text_prompt_dialog, open_text_viewer_dialog, DialogTone,
};
use crate::ui::state::{RowKind, RustRestoreApp};
use crate::ui::tree::node_at;
use crate::win::{
    appdata_local, appdata_roaming, disk_free_bytes, hosts_dir_path, open_in_explorer,
    remap_user_path, terminate_processes, CancelToken,
};
use gpui_kit::gpui::{Context, SharedString, Window};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

impl RustRestoreApp {
    pub fn verify_selected_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let snap_dir = snap.snapshot_dir.clone();
        let snap_name = snap.display_name.clone();
        let encrypted = snap.encrypted;

        if encrypted {
            let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleVerifySnap),
                prompt,
                false,
                lang,
                move |pw, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.launch_verify_worker(
                            snap_dir.clone(),
                            snap_name.clone(),
                            Some(pw),
                            true,
                            cx,
                        );
                    });
                },
                window,
                cx,
            );
        } else {
            self.launch_verify_worker(snap_dir, snap_name, None, false, cx);
        }
    }

    fn launch_verify_worker(
        &mut self,
        snap_dir: PathBuf,
        snap_name: String,
        password: Option<String>,
        encrypted: bool,
        cx: &mut Context<Self>,
    ) {
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        let lang = self.lang;
        self.begin_worker(
            tr(lang, K::BtnVerifySnap),
            &format!("[Verify] {}", snap_dir.display()),
            cx,
        );
        spawn_verify_snapshot_worker(
            self.tx.clone(),
            VerifySnapshotRequest {
                snap_dir,
                snap_name,
                password,
                encrypted,
                lang,
                cancel: Some(cancel),
            },
        );
    }

    pub fn compare_snapshots(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        if self.restore.snapshots.len() < 2 {
            open_alert_dialog(
                tr(lang, K::TitleCompareSnap),
                tr(lang, K::MsgNeedTwoSnapshots),
                DialogTone::Info,
                lang,
                window,
                cx,
            );
            return;
        }
        let a_idx = self.restore.active.min(self.restore.snapshots.len() - 1);
        let b_idx = if a_idx + 1 < self.restore.snapshots.len() {
            a_idx + 1
        } else {
            0
        };
        let report = compare_snapshots_report(
            &self.restore.snapshots[b_idx],
            &self.restore.snapshots[a_idx],
            lang,
        );
        open_text_viewer_dialog(tr(lang, K::TitleCompareSnap), &report, lang, window, cx);
    }

    pub fn start_restore(
        &mut self,
        single_entry: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let entries: Vec<ManifestEntry> = if let Some(idx) = single_entry {
            let Some(e) = snap.manifest.items.get(idx) else {
                return;
            };
            vec![e.clone()]
        } else {
            collect_restore_entries(&snap.manifest.items, &self.restore.checked)
        };
        if entries.is_empty() {
            return;
        }

        let snap_dir = snap.snapshot_dir.clone();
        let snap_name = snap.display_name.clone();
        let old_user = snap.manifest.username.clone();
        let snap_encrypted = snap.encrypted;
        let snap_bytes = snap.size_bytes;
        let all_pkgs = snap.all_packages();
        let selected_keys: HashSet<String> = self.restore.package_keys.iter().cloned().collect();
        let selected_packages: Vec<_> = all_pkgs
            .into_iter()
            .filter(|p| selected_keys.contains(&p.key()))
            .collect();
        let item_subkeys = self.collect_restore_subkeys();

        if snap_encrypted {
            let prompt = fmt_unlock_snap_prompt(lang, &snap_name);
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleUnlockSnap),
                prompt,
                false,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.confirm_and_run_restore(
                            snap_dir.clone(),
                            snap_name.clone(),
                            old_user.clone(),
                            snap_bytes,
                            entries.clone(),
                            RestoreOptions {
                                password: Some(pw),
                                selected_packages: selected_packages.clone(),
                                item_subkeys: item_subkeys.clone(),
                                lang,
                                cancel: None,
                                allow_low_temp_space: false,
                            },
                            win,
                            cx,
                        );
                    });
                },
                window,
                cx,
            );
        } else {
            self.confirm_and_run_restore(
                snap_dir,
                snap_name,
                old_user,
                snap_bytes,
                entries,
                RestoreOptions {
                    password: None,
                    selected_packages,
                    item_subkeys,
                    lang,
                    cancel: None,
                    allow_low_temp_space: false,
                },
                window,
                cx,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_and_run_restore(
        &mut self,
        snap_dir: PathBuf,
        snap_name: String,
        old_username: String,
        snap_bytes: u64,
        entries: Vec<ManifestEntry>,
        opts: RestoreOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut warn = build_restore_warning_lang(&snap_name, &entries, self.is_admin, lang);
        let running = running_restore_processes(&entries);
        let close_label = if running.is_empty() {
            None
        } else {
            warn.push_str("\n\n");
            warn.push_str(&fmt_running_apps_warn(lang, &running.join(", ")));
            Some(SharedString::from(tr(lang, K::ChkCloseRunningApps)))
        };

        let entity = cx.entity().downgrade();
        open_restore_confirm_dialog(
            tr(lang, K::TitleConfirmRestore),
            warn,
            close_label,
            lang,
            move |should_close, win, cx| {
                if opts.password.is_some() {
                    let need = required_restore_temp_bytes(snap_bytes);
                    let tmp = std::env::temp_dir();
                    if let Some(free) = disk_free_bytes(&tmp).filter(|&f| f < need) {
                        let msg = fmt_low_disk_space_confirm(
                            lang,
                            &format_bytes(free),
                            &format_bytes(need),
                            &tmp.display().to_string(),
                        );
                        let ent2 = entity.clone();
                        let running2 = running.clone();
                        let snap_dir2 = snap_dir.clone();
                        let old_u2 = old_username.clone();
                        let entries2 = entries.clone();
                        let mut opts2 = opts.clone();
                        opts2.allow_low_temp_space = true;
                        open_confirm_dialog(
                            tr(lang, K::TitleLowDiskSpace),
                            msg,
                            DialogTone::Warning,
                            tr(lang, K::BtnYes),
                            tr(lang, K::BtnNo),
                            false,
                            move |_, cx| {
                                let _ = ent2.update(cx, |this, cx| {
                                    this.spawn_restore_with_options(
                                        &running2,
                                        should_close,
                                        snap_dir2.clone(),
                                        old_u2.clone(),
                                        entries2.clone(),
                                        opts2.clone(),
                                        cx,
                                    );
                                });
                            },
                            win,
                            cx,
                        );
                        return;
                    }
                }
                let _ = entity.update(cx, |this, cx| {
                    this.spawn_restore_with_options(
                        &running,
                        should_close,
                        snap_dir.clone(),
                        old_username.clone(),
                        entries.clone(),
                        opts.clone(),
                        cx,
                    );
                });
            },
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_restore_with_options(
        &mut self,
        running: &[String],
        should_close: bool,
        snap_dir: PathBuf,
        old_username: String,
        entries: Vec<ManifestEntry>,
        mut opts: RestoreOptions,
        cx: &mut Context<Self>,
    ) {
        if should_close && !running.is_empty() {
            let refs: Vec<&str> = running.iter().map(|s| s.as_str()).collect();
            let closed = terminate_processes(&refs);
            if closed > 0 {
                self.append_log(format!(
                    "[Pre-Restore] Closed {closed} running app process(es): {}",
                    running.join(", ")
                ));
            }
        }
        let lang = self.lang;
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        opts.cancel = Some(cancel);
        let dir_disp = snap_dir.display().to_string();
        let hdr = fmt_log_starting_restore(lang, entries.len(), &dir_disp);
        self.begin_worker(tr(lang, K::BtnRestoreSelected), &hdr, cx);
        spawn_restore_worker(self.tx.clone(), snap_dir, old_username, entries, opts);
    }

    pub fn open_restore_item_backup_folder(&self, row_idx: usize) {
        let Some(row) = self.restore.rows.get(row_idx) else {
            return;
        };
        let RowKind::BuiltIn(entry_idx) = row.kind else {
            return;
        };
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        if !row.path.is_empty() {
            if let Some(node) = self
                .restore
                .tree
                .get(&entry.subdir)
                .and_then(|r| node_at(r, &row.path))
            {
                if let Some(p) = node.fs_path.as_ref().filter(|d| d.exists()) {
                    let target = if p.is_file() {
                        p.parent().unwrap_or(p).to_path_buf()
                    } else {
                        p.clone()
                    };
                    open_in_explorer(&target);
                    return;
                }
            }
        }
        let sub = snap.snapshot_dir.join(&entry.subdir);
        if sub.exists() {
            open_in_explorer(&sub);
        } else {
            open_in_explorer(&snap.snapshot_dir);
        }
    }

    pub fn open_restore_item_target(
        &self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(entry) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let old_u = &snap.manifest.username;
        let builtins = build_builtin_items();
        let target: Option<PathBuf> = match entry.kind {
            EntryKind::AppDataRoaming => entry
                .target_name
                .as_deref()
                .map(|n| appdata_roaming().join(n)),
            EntryKind::AppDataLocal => entry
                .target_name
                .as_deref()
                .map(|n| appdata_local().join(n)),
            EntryKind::CustomPath => entry.original_path.as_deref().map(|orig| {
                let p = remap_user_path(Path::new(orig), old_u.trim());
                if p.is_file() {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                }
            }),
            EntryKind::BuiltIn => builtins
                .iter()
                .find(|b| b.id == entry.id)
                .and_then(|b| match &b.strategy {
                    ItemStrategy::FolderPairs { pairs, .. } => pairs
                        .iter()
                        .map(|(_, path)| {
                            if path.is_file() {
                                path.parent().unwrap_or(path).to_path_buf()
                            } else {
                                path.clone()
                            }
                        })
                        .find(|d| d.exists()),
                    ItemStrategy::ChromiumBrowser { user_data_dir, .. } => {
                        Some(user_data_dir.clone())
                    }
                    ItemStrategy::GeckoBrowser { root_dir, .. } => Some(root_dir.clone()),
                    ItemStrategy::SteamConfig => find_steam_dir(),
                    ItemStrategy::UserFonts => {
                        Some(appdata_local().join("Microsoft\\Windows\\Fonts"))
                    }
                    ItemStrategy::HostsFile => Some(hosts_dir_path()),
                    ItemStrategy::CodeEditor { user_dir, .. } => Some(user_dir.clone()),
                    _ => None,
                }),
        };

        if let Some(d) = target.filter(|p| p.exists()) {
            open_in_explorer(&d);
        } else {
            open_alert_dialog(
                tr(self.lang, K::TitleOpenTarget),
                tr(self.lang, K::MsgTargetNotExist),
                DialogTone::Info,
                self.lang,
                window,
                cx,
            );
        }
    }

    pub fn edit_restore_custom_target(
        &mut self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(e) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let curr = e.original_path.clone().unwrap_or_default();
        let label = e.display.clone();
        let entity = cx.entity().downgrade();
        open_text_prompt_dialog(
            tr(lang, K::TitleEditTargetPath),
            fmt_edit_target_prompt(lang, &label),
            &curr,
            true,
            lang,
            move |new_p, win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if let Some(s) = this.restore.snapshots.get_mut(this.restore.active) {
                        match update_custom_entry_target_lang(s, entry_idx, &new_p, lang) {
                            Ok(()) => {
                                this.append_log(fmt_log_updated_target(lang, &new_p));
                                this.load_active_snapshot_rows(cx);
                                cx.notify();
                            }
                            Err(e) => {
                                open_alert_dialog(
                                    tr(lang, K::TitleUpdateFailed),
                                    format!("{e:#}"),
                                    DialogTone::Danger,
                                    lang,
                                    win,
                                    cx,
                                );
                            }
                        }
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn delete_restore_snapshot_entry(
        &mut self,
        entry_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let Some(e) = snap.manifest.items.get(entry_idx) else {
            return;
        };
        let item_name = snap.format_restore_row_lang(e, lang).0;
        let msg = fmt_confirm_delete_item(lang, &item_name);
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleDeleteFromSnap),
            msg,
            DialogTone::Danger,
            tr(lang, K::BtnYes),
            tr(lang, K::BtnNo),
            true,
            move |win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if let Some(s) = this.restore.snapshots.get_mut(this.restore.active) {
                        match delete_entry_from_snapshot_lang(s, entry_idx, lang) {
                            Ok(()) => {
                                this.append_log(fmt_log_deleted_item(lang, &item_name));
                                this.trigger_snapshots_refresh(cx);
                                cx.notify();
                            }
                            Err(e) => {
                                open_alert_dialog(
                                    tr(lang, K::TitleDeleteFailed),
                                    format!("{e:#}"),
                                    DialogTone::Danger,
                                    lang,
                                    win,
                                    cx,
                                );
                            }
                        }
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn encrypt_or_unlock_selected_snapshot(
        &mut self,
        encrypt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let snap_name = snap.display_name.clone();
        let dir = snap.snapshot_dir.clone();
        let title = tr(
            lang,
            if encrypt {
                K::TitleEncryptSnap
            } else {
                K::TitleDecryptSnap
            },
        );
        let prompt = if encrypt {
            fmt_encrypt_snap_prompt(lang, &snap_name)
        } else {
            fmt_decrypt_snap_prompt(lang, &snap_name)
        };

        let entity = cx.entity().downgrade();
        open_password_dialog(
            title,
            prompt,
            encrypt,
            lang,
            move |pw, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    let cancel = CancelToken::new();
                    this.active_cancel = Some(cancel.clone());
                    this.begin_worker(title, "", cx);
                    spawn_snapshot_crypto_worker(
                        this.tx.clone(),
                        dir.clone(),
                        pw,
                        encrypt,
                        lang,
                        Some(cancel),
                    );
                });
            },
            window,
            cx,
        );
    }

    pub fn delete_selected_snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let Some(snap) = self.restore.snapshots.get(self.restore.active) else {
            return;
        };
        let dir = snap.snapshot_dir.clone();
        let msg = fmt_confirm_delete_snap(lang, &dir.display().to_string());
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleDeleteSnap),
            msg,
            DialogTone::Danger,
            tr(lang, K::BtnDeleteSnap),
            tr(lang, K::BtnCancel),
            true,
            move |_, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if this.busy {
                        return;
                    }
                    this.begin_worker(
                        tr(lang, K::BtnDeleteSnap),
                        &format!("[Delete] {}", dir.display()),
                        cx,
                    );
                    spawn_delete_snapshot_worker(this.tx.clone(), dir.clone(), lang);
                });
            },
            window,
            cx,
        );
    }
}
