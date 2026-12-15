//! Built-in backup presets, user-saved profiles, and `.rrprofile.json` import/export.

use std::path::Path;

use gpui_kit::gpui::{App, Context, PathPromptOptions, Window};
use serde::{Deserialize, Serialize};

use crate::fs_ops::probe_path;
use crate::i18n::{fmt_profile_applied, tr, BackupProfile, SavedAppDataPref, K};
use crate::runner::{spawn_appdata_scan_worker, CustomChoice};
use crate::win::{atomic_write, read_text_no_bom};

use super::modals::{open_alert_dialog, open_text_prompt_dialog, DialogTone};
use super::state::RustRestoreApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInPreset {
    FullMigration,
    Developer,
    PersonalBrowsers,
    GamingMedia,
    Lightweight,
}

impl BuiltInPreset {
    pub const ALL: [Self; 5] = [
        Self::FullMigration,
        Self::Developer,
        Self::PersonalBrowsers,
        Self::GamingMedia,
        Self::Lightweight,
    ];

    pub const fn label_key(self) -> K {
        match self {
            Self::FullMigration => K::PresetFullMigration,
            Self::Developer => K::PresetDeveloper,
            Self::PersonalBrowsers => K::PresetPersonalBrowsers,
            Self::GamingMedia => K::PresetGamingMedia,
            Self::Lightweight => K::PresetLightweight,
        }
    }

    pub fn matches_item(self, item_id: &str) -> bool {
        match self {
            Self::FullMigration => true,
            Self::Developer => matches!(
                item_id,
                "apps_list"
                    | "store_apps"
                    | "ssh"
                    | "git"
                    | "vscode"
                    | "cursor"
                    | "gemini"
                    | "terminal_ps"
                    | "dotfiles"
                    | "env_vars"
                    | "hosts"
                    | "wifi"
                    | "fonts"
            ),
            Self::PersonalBrowsers => matches!(
                item_id,
                "desktop"
                    | "documents"
                    | "pictures"
                    | "videos"
                    | "music"
                    | "brave"
                    | "chrome"
                    | "edge"
                    | "coccoc"
                    | "firefox"
                    | "opera"
                    | "vivaldi"
                    | "zen"
                    | "sticky_notes"
                    | "fonts"
                    | "wifi"
            ),
            Self::GamingMedia => matches!(
                item_id,
                "steam" | "game_saves" | "pictures" | "videos" | "music" | "apps_list" | "env_vars"
            ),
            Self::Lightweight => matches!(
                item_id,
                "apps_list"
                    | "store_apps"
                    | "env_vars"
                    | "hosts"
                    | "registry"
                    | "scheduled_tasks"
                    | "sys_ref"
                    | "network_ref"
                    | "ssh"
                    | "git"
                    | "terminal_ps"
                    | "dotfiles"
                    | "wifi"
                    | "licenses"
            ),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ProfileFilePayload {
    schema: u32,
    profile: BackupProfile,
}

pub fn save_profile_file(path: &Path, profile: &BackupProfile) -> anyhow::Result<()> {
    let payload = ProfileFilePayload {
        schema: 1,
        profile: profile.clone(),
    };
    let json = serde_json::to_string_pretty(&payload)?;
    atomic_write(path, json.as_bytes())
}

pub fn load_profile_file(path: &Path) -> anyhow::Result<BackupProfile> {
    let raw = read_text_no_bom(path)?;
    if let Ok(wrapped) = serde_json::from_str::<ProfileFilePayload>(&raw) {
        return Ok(wrapped.profile);
    }
    Ok(serde_json::from_str::<BackupProfile>(&raw)?)
}

impl RustRestoreApp {
    pub fn snapshot_current_profile(&self, name: impl Into<String>) -> BackupProfile {
        let builtin_ids: Vec<String> = self
            .backup
            .probed
            .iter()
            .zip(self.backup.checked.iter().copied())
            .filter(|&(_, chk)| chk)
            .map(|(p, _)| p.item.id.clone())
            .collect();
        let appdata: Vec<SavedAppDataPref> = self
            .backup
            .appdata
            .iter()
            .filter(|a| a.checked)
            .map(|a| SavedAppDataPref {
                scope_roaming: a.scope_roaming,
                folder: a.folder.clone(),
            })
            .collect();
        let custom_paths: Vec<String> = self
            .backup
            .custom
            .iter()
            .filter(|c| c.checked)
            .map(|c| c.path.to_string_lossy().to_string())
            .collect();
        BackupProfile {
            name: name.into(),
            builtin_ids,
            appdata,
            custom_paths,
        }
    }

    pub fn apply_preset(&mut self, preset: BuiltInPreset, cx: &App) {
        let mut count = 0usize;
        for (idx, probed) in self.backup.probed.iter().enumerate() {
            let hit = probed.found && preset.matches_item(&probed.item.id);
            if let Some(slot) = self.backup.checked.get_mut(idx) {
                *slot = hit;
                if hit {
                    count += 1;
                }
            }
        }
        let label = tr(self.lang, preset.label_key()).to_string();
        self.rebuild_backup_tree(cx);
        self.append_log(fmt_profile_applied(self.lang, &label, count));
    }

    pub fn apply_backup_profile(&mut self, prof: &BackupProfile, cx: &App) {
        let mut count = 0usize;
        for (idx, probed) in self.backup.probed.iter().enumerate() {
            let hit = prof.builtin_ids.iter().any(|id| id == &probed.item.id);
            if let Some(slot) = self.backup.checked.get_mut(idx) {
                *slot = hit;
                if hit {
                    count += 1;
                }
            }
        }
        if self.backup.appdata.is_empty() && !prof.appdata.is_empty() {
            self.backup.pending_appdata = prof.appdata.clone();
            spawn_appdata_scan_worker(0, self.tx.clone(), false, None);
        } else {
            for ap in &mut self.backup.appdata {
                let hit = prof.appdata.iter().any(|s| {
                    s.scope_roaming == ap.scope_roaming && s.folder.eq_ignore_ascii_case(&ap.folder)
                });
                ap.checked = hit;
                if hit {
                    count += 1;
                }
            }
        }

        for p_str in &prof.custom_paths {
            let p = std::path::PathBuf::from(p_str);
            if let Some(existing) = self
                .backup
                .custom
                .iter_mut()
                .find(|c| c.path.to_string_lossy().eq_ignore_ascii_case(p_str))
            {
                existing.checked = true;
            } else {
                let probe = probe_path(&p, &[], 200);
                let badge = probe.format_badge_lang(self.lang);
                self.backup.custom.push(CustomChoice {
                    path: p,
                    badge,
                    checked: true,
                    bytes: probe.bytes,
                });
            }
            count += 1;
        }
        for cu in &mut self.backup.custom {
            if !prof
                .custom_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&cu.path.to_string_lossy()))
            {
                cu.checked = false;
            }
        }

        self.rebuild_backup_tree(cx);
        self.append_log(fmt_profile_applied(self.lang, &prof.name, count));
    }

    pub fn prompt_save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let entity = cx.entity();
        open_text_prompt_dialog(
            tr(lang, K::TitleSaveProfile),
            tr(lang, K::PromptProfileName),
            "",
            false,
            lang,
            move |name, win, cx| {
                let trimmed = name.trim().to_string();
                if trimmed.is_empty() {
                    return;
                }
                entity.update(cx, |this, cx| {
                    let prof = this.snapshot_current_profile(&trimmed);
                    this.backup
                        .profiles
                        .retain(|p| !p.name.eq_ignore_ascii_case(&trimmed));
                    this.backup.profiles.push(prof);
                    this.persist_ui_prefs(Some(win), cx);
                    this.push_toast_info(tr(this.lang, K::TitleSaveProfile), &trimmed, win, cx);
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    pub fn export_current_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let prof = self.snapshot_current_profile("Exported Profile");
        let start_dir = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
        let rx = cx.prompt_for_new_path(&start_dir, Some("backup-profile.rrprofile.json"));
        let entity = cx.entity();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(dest))) = rx.await {
                    let dest_path = if dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|s| s.ends_with(".rrprofile.json"))
                    {
                        dest
                    } else {
                        dest.with_extension("rrprofile.json")
                    };
                    let res = save_profile_file(&dest_path, &prof);
                    let _ = cx.update(|window, cx| match res {
                        Ok(()) => {
                            entity.update(cx, |this, cx| {
                                this.push_toast_info(
                                    tr(lang, K::TitleSaveProfile),
                                    dest_path.display().to_string(),
                                    window,
                                    cx,
                                );
                            });
                        }
                        Err(e) => {
                            open_alert_dialog(
                                tr(lang, K::TitleSaveProfile),
                                format!("{e:#}"),
                                DialogTone::Danger,
                                lang,
                                window,
                                cx,
                            );
                        }
                    });
                }
            })
            .detach();
    }

    pub fn import_profile_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(lang, K::MenuImportProfile).into()),
        });
        let entity = cx.entity();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = rx.await {
                    if let Some(path) = paths.into_iter().next() {
                        let res = load_profile_file(&path);
                        let _ = cx.update(|window, cx| match res {
                            Ok(prof) => {
                                entity.update(cx, |this, cx| {
                                    this.backup
                                        .profiles
                                        .retain(|p| !p.name.eq_ignore_ascii_case(&prof.name));
                                    this.backup.profiles.push(prof.clone());
                                    this.apply_backup_profile(&prof, cx);
                                    this.persist_ui_prefs(Some(window), cx);
                                    cx.notify();
                                });
                            }
                            Err(e) => {
                                open_alert_dialog(
                                    tr(lang, K::TitleSaveProfile),
                                    format!("{e:#}"),
                                    DialogTone::Danger,
                                    lang,
                                    window,
                                    cx,
                                );
                            }
                        });
                    }
                }
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_expected_domain_targets() {
        assert!(BuiltInPreset::FullMigration.matches_item("desktop"));
        assert!(BuiltInPreset::Developer.matches_item("dotfiles"));
        assert!(BuiltInPreset::Developer.matches_item("vscode"));
        assert!(!BuiltInPreset::Developer.matches_item("steam"));
        assert!(BuiltInPreset::PersonalBrowsers.matches_item("zen"));
        assert!(BuiltInPreset::PersonalBrowsers.matches_item("videos"));
        assert!(BuiltInPreset::GamingMedia.matches_item("game_saves"));
        assert!(!BuiltInPreset::Lightweight.matches_item("pictures"));
        assert!(BuiltInPreset::Lightweight.matches_item("ssh"));
    }

    #[test]
    fn profile_json_roundtrip_writes_and_parses_cleanly() {
        let base = std::env::temp_dir().join(format!("rr_prof_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("sample.rrprofile.json");

        let prof = BackupProfile {
            name: "Dev Rig".into(),
            builtin_ids: vec!["ssh".into(), "dotfiles".into(), "zen".into()],
            appdata: vec![SavedAppDataPref {
                scope_roaming: true,
                folder: "obsidian".into(),
            }],
            custom_paths: vec![r"D:\Work".into()],
        };
        save_profile_file(&file, &prof).unwrap();
        let loaded = load_profile_file(&file).unwrap();
        assert_eq!(loaded, prof);
        let _ = std::fs::remove_dir_all(&base);
    }
}
