use crate::crypto::ENCRYPTED_ARCHIVE_FILE;
use crate::discovery::{clean_root_input, is_cloud_synced_path, is_same_drive_as_os};
use crate::fs_ops::{format_bytes, probe_path, CACHE_DIR_EXCLUDES};
use crate::i18n::{fmt_confirm_backup, fmt_log_starting_backup, fmt_low_disk_space_confirm, tr, K};
use crate::runner::{
    collect_backup_selection, normalize_backup_target_root, spawn_backup_worker,
    spawn_dry_run_worker, BackupOptions, BackupSelection, CustomChoice,
};
use crate::targets::{collect_tree_selection, find_steam_dir, ItemStrategy};
use crate::ui::modals::{open_alert_dialog, open_confirm_dialog, open_password_dialog, DialogTone};
use crate::ui::state::{BackupFilter, RowKind, RustRestoreApp};
use crate::ui::tree::{appdata_tree_key, custom_tree_key, node_at};
use crate::win::{
    appdata_local, appdata_roaming, disk_free_bytes, hosts_dir_path, local_timestamps,
    open_in_explorer, CancelToken,
};
use gpui_kit::gpui::{Context, PathPromptOptions, Window};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

impl RustRestoreApp {
    pub fn browse_backup_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let recv = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr(lang, K::SelectBackupRootTitle).into()),
        });
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = recv.await {
                    if let Some(chosen) = paths.into_iter().next() {
                        let _ = cx.update(|win, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                let norm = normalize_backup_target_root(chosen);
                                let disp = norm.to_string_lossy().to_string();
                                this.edit_root
                                    .update(cx, |inp, cx| inp.set_value(disp.clone(), win, cx));
                                this.record_recent_root(&disp);
                                this.trigger_snapshots_refresh(cx);
                                cx.notify();
                            });
                        });
                    }
                }
            })
            .detach();
    }

    pub fn open_backup_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = clean_root_input(&self.root_input_text(cx));
        if root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(self.lang, K::MainWindowTitle),
                tr(self.lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                self.lang,
                window,
                cx,
            );
            return;
        }
        let target = normalize_backup_target_root(root);
        let open_dir = if target.exists() {
            target
        } else if target.parent().is_some_and(|p| p.exists()) {
            target.parent().unwrap().to_path_buf()
        } else {
            open_alert_dialog(
                tr(self.lang, K::MainWindowTitle),
                tr(self.lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                self.lang,
                window,
                cx,
            );
            return;
        };
        open_in_explorer(&open_dir);
    }

    pub fn set_root_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let norm = normalize_backup_target_root(path);
        let disp = norm.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(disp.clone(), window, cx));
        self.record_recent_root(&disp);
        self.trigger_snapshots_refresh(cx);
        cx.notify();
    }

    pub fn set_backup_filter(&mut self, filter: BackupFilter, cx: &mut Context<Self>) {
        self.backup.filter = filter;
        self.rebuild_backup_tree(cx);
        cx.notify();
    }

    pub fn toggle_hide_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backup.hide_missing = !self.backup.hide_missing;
        self.rebuild_backup_tree(cx);
        self.persist_ui_prefs(Some(window), cx);
        cx.notify();
    }

    pub fn toggle_or_set_backup_password(
        &mut self,
        always_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !always_prompt && !self.adv.encrypt_enabled {
            self.adv.encrypt_enabled = false;
            self.wipe_secrets();
            self.refresh_backup_summary();
            self.persist_ui_prefs(Some(window), cx);
            cx.notify();
            return;
        }
        let lang = self.lang;
        let entity = cx.entity().downgrade();
        open_password_dialog(
            tr(lang, K::TitleSetPw),
            tr(lang, K::PromptSetPw),
            true,
            lang,
            move |pw, win, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.adv.password = Some(pw);
                    this.adv.encrypt_enabled = true;
                    this.refresh_backup_summary();
                    this.persist_ui_prefs(Some(win), cx);
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn add_dropped_custom_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut added = 0usize;
        for path in paths {
            if !path.exists() {
                continue;
            }
            let exists = self
                .backup
                .custom
                .iter()
                .any(|c| c.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()));
            if let Some(existing) = self
                .backup
                .custom
                .iter_mut()
                .find(|c| c.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                existing.checked = true;
                added += 1;
                continue;
            }
            if !exists {
                let bytes = probe_path(path, CACHE_DIR_EXCLUDES, 256).bytes;
                let badge = if bytes > 0 {
                    format_bytes(bytes)
                } else {
                    tr(lang, K::BadgeReady).to_string()
                };
                self.backup.custom.push(CustomChoice {
                    path: path.clone(),
                    badge,
                    checked: true,
                    bytes,
                });
                added += 1;
            }
        }
        if added > 0 {
            self.rebuild_backup_tree(cx);
            self.refresh_backup_summary();
            self.persist_ui_prefs(Some(window), cx);
            self.push_toast_success(
                tr(lang, K::TitleCustomPicker),
                format!("+{added}"),
                window,
                cx,
            );
            cx.notify();
        }
    }

    pub fn collect_backup_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for p in &self.backup.probed {
            if let Some(nodes) = self.backup.tree.get(&p.item.id) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(p.item.id.clone(), sel);
                }
            }
        }
        map
    }

    pub fn collect_appdata_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for ap in &self.backup.appdata {
            let k = appdata_tree_key(ap);
            if let Some(nodes) = self.backup.appdata_tree.get(&k) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(ap.label(), sel);
                }
            }
        }
        map
    }

    pub fn collect_custom_subkeys(&self) -> HashMap<PathBuf, HashSet<String>> {
        let mut map = HashMap::new();
        for cu in &self.backup.custom {
            let k = custom_tree_key(&cu.path);
            if let Some(nodes) = self.backup.custom_tree.get(&k) {
                if let Some(sel) = collect_tree_selection(nodes) {
                    map.insert(cu.path.clone(), sel);
                }
            }
        }
        map
    }

    pub fn collect_restore_subkeys(&self) -> HashMap<String, HashSet<String>> {
        let mut map = HashMap::new();
        for (subdir, nodes) in &self.restore.tree {
            if let Some(sel) = collect_tree_selection(nodes) {
                map.insert(subdir.clone(), sel);
            }
        }
        map
    }

    pub(super) fn build_backup_selection(&self, single: Option<RowKind>) -> BackupSelection {
        match single {
            Some(RowKind::BuiltIn(i)) => {
                let mut mask = vec![false; self.backup.probed.len()];
                if i < mask.len() {
                    mask[i] = true;
                }
                collect_backup_selection(&self.backup.probed, &mask, &[], &[])
            }
            Some(RowKind::AppData(i)) => BackupSelection {
                builtin: Vec::new(),
                appdata: self.backup.appdata.get(i).cloned().into_iter().collect(),
                custom: Vec::new(),
            },
            Some(RowKind::Custom(i)) => BackupSelection {
                builtin: Vec::new(),
                appdata: Vec::new(),
                custom: self.backup.custom.get(i).cloned().into_iter().collect(),
            },
            None => collect_backup_selection(
                &self.backup.probed,
                &self.backup.checked,
                &self.backup.appdata,
                &self.backup.custom,
            ),
        }
    }

    pub fn start_backup(
        &mut self,
        single_row: Option<RowKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let raw_root = clean_root_input(&self.root_input_text(cx));
        if raw_root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(lang, K::MainWindowTitle),
                tr(lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                lang,
                window,
                cx,
            );
            return;
        }
        let backup_root = normalize_backup_target_root(raw_root);
        let root_disp = backup_root.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(root_disp.clone(), window, cx));
        self.record_recent_root(&root_disp);

        let selection = self.build_backup_selection(single_row);
        let total = selection.total();
        if total == 0 {
            return;
        }

        if self.adv.encrypt_enabled && self.adv.password.is_none() {
            let entity = cx.entity().downgrade();
            open_password_dialog(
                tr(lang, K::TitleSetProtectPw),
                tr(lang, K::PromptSetProtectPw),
                true,
                lang,
                move |pw, win, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.adv.password = Some(pw);
                        this.refresh_backup_summary();
                        this.start_backup(single_row, win, cx);
                    });
                },
                window,
                cx,
            );
            return;
        }

        let password = if self.adv.encrypt_enabled {
            self.adv.password.clone()
        } else {
            None
        };
        let (stamp, created_iso) = local_timestamps();
        let inc_active = self.adv.incremental && single_row.is_none();
        let backup_dir = if inc_active {
            backup_root.join("Backup_Latest")
        } else {
            backup_root.join(format!("Backup_{stamp}"))
        };
        let mode_desc = tr(
            lang,
            if inc_active {
                if password.is_some() {
                    K::ModeDescEncInc
                } else {
                    K::ModeDescInc
                }
            } else if password.is_some() {
                K::ModeDescEncSnap
            } else {
                K::ModeDescSnap
            },
        )
        .to_string();
        let dir_disp = backup_dir.display().to_string();

        let downgrade_encrypted =
            inc_active && password.is_none() && backup_dir.join(ENCRYPTED_ARCHIVE_FILE).is_file();
        let mut confirm_msg =
            if let Some(free) = disk_free_bytes(&backup_root).filter(|&f| f < 256 * 1024 * 1024) {
                format!(
                    "{}\n\n{}",
                    fmt_low_disk_space_confirm(lang, &format_bytes(free), ">= 256 MB", &dir_disp),
                    fmt_confirm_backup(lang, total, &dir_disp, &mode_desc)
                )
            } else {
                fmt_confirm_backup(lang, total, &dir_disp, &mode_desc)
            };
        let same_os_drive = is_same_drive_as_os(&backup_root);
        let cloud_synced = is_cloud_synced_path(&backup_root);
        let has_dest_warning = downgrade_encrypted || same_os_drive || cloud_synced;
        if same_os_drive {
            confirm_msg.push_str(
                "\n\n[WARN] Destination is on the OS drive. Formatting or losing the OS drive will also lose this backup.",
            );
        }
        if cloud_synced {
            if password.is_some() {
                confirm_msg.push_str(
                    "\n\n[WARN] Destination appears to be inside a cloud-synced folder (OneDrive/Dropbox/Google Drive/iCloud).",
                );
            } else {
                confirm_msg.push_str(
                    "\n\n[WARN] Destination is inside a cloud-synced folder without encryption. Sensitive files may be uploaded in plaintext.",
                );
            }
        }
        if downgrade_encrypted {
            confirm_msg.push_str(&format!(
                "\n\nWARNING: '{}' currently contains an encrypted snapshot (snapshot.rrbak). Proceeding without encryption will replace and remove the encrypted archive.",
                dir_disp
            ));
        }

        let opts = BackupOptions {
            incremental: inc_active,
            mirror: inc_active && self.adv.mirror,
            password,
            builtin_subkeys: self.collect_backup_subkeys(),
            appdata_subkeys: self.collect_appdata_subkeys(),
            custom_subkeys: self.collect_custom_subkeys(),
            lang,
            cancel: None,
            allow_downgrade_encrypted: downgrade_encrypted,
        };
        let entity = cx.entity().downgrade();
        open_confirm_dialog(
            tr(lang, K::TitleConfirmBackup),
            confirm_msg,
            if has_dest_warning {
                DialogTone::Warning
            } else {
                DialogTone::Info
            },
            tr(lang, K::BtnStartBackup),
            tr(lang, K::BtnCancel),
            downgrade_encrypted,
            move |_, cx| {
                let _ = entity.update(cx, |this, cx| {
                    let cancel = CancelToken::new();
                    let mut run_opts = opts.clone();
                    run_opts.cancel = Some(cancel.clone());
                    this.active_cancel = Some(cancel);
                    let hdr = fmt_log_starting_backup(lang, total, &mode_desc, &dir_disp);
                    this.begin_worker(tr(lang, K::BtnStartBackup), &hdr, cx);
                    spawn_backup_worker(
                        this.tx.clone(),
                        backup_dir.clone(),
                        created_iso.clone(),
                        selection.clone(),
                        run_opts,
                    );
                });
            },
            window,
            cx,
        );
    }

    pub fn run_dry_run_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.lang;
        let raw_root = clean_root_input(&self.root_input_text(cx));
        if raw_root.as_os_str().is_empty() {
            open_alert_dialog(
                tr(lang, K::MainWindowTitle),
                tr(lang, K::MsgChooseValidFolder),
                DialogTone::Warning,
                lang,
                window,
                cx,
            );
            return;
        }
        let backup_root = normalize_backup_target_root(raw_root);
        let root_disp = backup_root.to_string_lossy().to_string();
        self.edit_root
            .update(cx, |inp, cx| inp.set_value(root_disp.clone(), window, cx));
        self.record_recent_root(&root_disp);

        let selection = self.build_backup_selection(None);
        if selection.total() == 0 {
            return;
        }
        let inc_active = self.adv.incremental;
        let (stamp, _) = local_timestamps();
        let dest_dir = if inc_active {
            backup_root.join("Backup_Latest")
        } else {
            backup_root.join(format!("Backup_{stamp}"))
        };
        let mode_desc = tr(
            lang,
            if inc_active {
                if self.adv.encrypt_enabled {
                    K::ModeDescEncInc
                } else {
                    K::ModeDescInc
                }
            } else if self.adv.encrypt_enabled {
                K::ModeDescEncSnap
            } else {
                K::ModeDescSnap
            },
        )
        .to_string();

        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        let opts = BackupOptions {
            incremental: inc_active,
            mirror: inc_active && self.adv.mirror,
            password: None,
            builtin_subkeys: self.collect_backup_subkeys(),
            appdata_subkeys: self.collect_appdata_subkeys(),
            custom_subkeys: self.collect_custom_subkeys(),
            lang,
            cancel: Some(cancel),
            allow_downgrade_encrypted: false,
        };
        let header = format!("[{}] {}", tr(lang, K::BtnDryRun), dest_dir.display());
        self.begin_worker(tr(lang, K::BtnDryRun), &header, cx);
        spawn_dry_run_worker(self.tx.clone(), dest_dir, mode_desc, selection, opts);
    }

    pub fn open_backup_item_source(
        &self,
        row_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.backup.rows.get(row_idx) else {
            return;
        };
        if !row.path.is_empty() {
            let nested = match row.kind {
                RowKind::BuiltIn(i) => self
                    .backup
                    .probed
                    .get(i)
                    .and_then(|p| self.backup.tree.get(&p.item.id))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
                RowKind::AppData(i) => self
                    .backup
                    .appdata
                    .get(i)
                    .and_then(|a| self.backup.appdata_tree.get(&appdata_tree_key(a)))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
                RowKind::Custom(i) => self
                    .backup
                    .custom
                    .get(i)
                    .and_then(|c| self.backup.custom_tree.get(&custom_tree_key(&c.path)))
                    .and_then(|r| node_at(r, &row.path))
                    .and_then(|n| n.fs_path.clone()),
            };
            if let Some(p) = nested.filter(|d| d.exists()) {
                let target = if p.is_file() {
                    p.parent().unwrap_or(&p).to_path_buf()
                } else {
                    p
                };
                open_in_explorer(&target);
                return;
            }
        }

        let dir: Option<PathBuf> = match row.kind {
            RowKind::BuiltIn(i) => {
                let Some(p) = self.backup.probed.get(i) else {
                    return;
                };
                match &p.item.strategy {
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
                        user_data_dir.exists().then(|| user_data_dir.clone())
                    }
                    ItemStrategy::GeckoBrowser { root_dir, .. } => {
                        root_dir.exists().then(|| root_dir.clone())
                    }
                    ItemStrategy::SteamConfig => find_steam_dir(),
                    ItemStrategy::UserFonts => {
                        let f = appdata_local().join("Microsoft\\Windows\\Fonts");
                        f.exists().then_some(f)
                    }
                    ItemStrategy::HostsFile => Some(hosts_dir_path()),
                    ItemStrategy::CodeEditor { user_dir, .. } => {
                        user_dir.exists().then(|| user_dir.clone())
                    }
                    _ => None,
                }
            }
            RowKind::AppData(i) => self.backup.appdata.get(i).map(|a| {
                if a.scope_roaming {
                    appdata_roaming().join(&a.folder)
                } else {
                    appdata_local().join(&a.folder)
                }
            }),
            RowKind::Custom(i) => self.backup.custom.get(i).map(|c| {
                if c.path.is_file() {
                    c.path.parent().unwrap_or(&c.path).to_path_buf()
                } else {
                    c.path.clone()
                }
            }),
        };

        if let Some(d) = dir.filter(|p| p.exists()) {
            open_in_explorer(&d);
        } else {
            open_alert_dialog(
                tr(self.lang, K::TitleOpenSource),
                tr(self.lang, K::MsgNoLocalFolder),
                DialogTone::Info,
                self.lang,
                window,
                cx,
            );
        }
    }
}
