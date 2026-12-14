//! Built-in backup presets, user-saved profiles, and `.rrprofile.json` import/export.

use std::path::Path;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetWindowRect, SetForegroundWindow, TrackPopupMenu,
    MB_ICONERROR, MB_ICONINFORMATION, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};

use crate::fs_ops::probe_path;
use crate::i18n::{fmt_profile_applied, tr, BackupProfile, SavedAppDataPref, K};
use crate::runner::{spawn_appdata_scan_worker, CustomChoice};
use crate::win::{atomic_write, read_text_no_bom, to_wide};

use super::modal::prompt_text_dialog;
use super::state::AppState;
use super::win32::{open_profile_file_dialog, save_json_file_dialog, show_msg};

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

impl AppState {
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

    pub unsafe fn show_profiles_menu(app: *mut AppState) {
        // SAFETY: Displays Win32 popup menu anchored below `btn_bk_profiles` without holding `&mut AppState` across menu loop.
        unsafe {
            let (busy, hwnd, lang, btn_rect, user_names) = {
                let st = &*app;
                if st.busy {
                    return;
                }
                let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                GetWindowRect(st.ctrl.btn_bk_profiles, &mut rc);
                let names: Vec<String> =
                    st.backup.profiles.iter().map(|p| p.name.clone()).collect();
                (st.busy, st.hwnd, st.lang, rc, names)
            };
            if busy {
                return;
            }
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            const CMD_PRESET_BASE: usize = 100;
            const CMD_USER_BASE: usize = 200;
            const CMD_DEL_BASE: usize = 500;
            const CMD_SAVE_CUR: usize = 901;
            const CMD_EXPORT: usize = 902;
            const CMD_IMPORT: usize = 903;

            let add = |id: usize, text: &str| {
                let w = to_wide(text);
                AppendMenuW(menu, MF_STRING, id, w.as_ptr());
            };

            for (idx, preset) in BuiltInPreset::ALL.iter().enumerate() {
                add(CMD_PRESET_BASE + idx, tr(lang, preset.label_key()));
            }
            if !user_names.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                for (idx, name) in user_names.iter().enumerate() {
                    add(CMD_USER_BASE + idx, name);
                }
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(CMD_SAVE_CUR, tr(lang, K::MenuSaveProfile));
            add(CMD_EXPORT, tr(lang, K::MenuExportProfile));
            add(CMD_IMPORT, tr(lang, K::MenuImportProfile));
            if !user_names.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                let del_pfx = tr(lang, K::MenuDeleteSavedProfile);
                for (idx, name) in user_names.iter().enumerate() {
                    add(CMD_DEL_BASE + idx, &format!("{del_pfx} {name}"));
                }
            }

            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                btn_rect.left,
                btn_rect.bottom,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            if (CMD_PRESET_BASE..CMD_PRESET_BASE + BuiltInPreset::ALL.len()).contains(&cmd) {
                let preset = BuiltInPreset::ALL[cmd - CMD_PRESET_BASE];
                (&mut *app).apply_builtin_preset(preset);
            } else if (CMD_USER_BASE..CMD_USER_BASE + user_names.len()).contains(&cmd) {
                let prof_opt = (&*app).backup.profiles.get(cmd - CMD_USER_BASE).cloned();
                if let Some(prof) = prof_opt {
                    (&mut *app).apply_backup_profile(&prof);
                }
            } else if (CMD_DEL_BASE..CMD_DEL_BASE + user_names.len()).contains(&cmd) {
                let st = &mut *app;
                let idx = cmd - CMD_DEL_BASE;
                if idx < st.backup.profiles.len() {
                    st.backup.profiles.remove(idx);
                    st.persist_ui_prefs();
                }
            } else {
                match cmd {
                    CMD_SAVE_CUR => prompt_save_profile(app),
                    CMD_EXPORT => export_current_profile(app),
                    CMD_IMPORT => import_profile_from_file(app),
                    _ => {}
                }
            }
        }
    }

    pub unsafe fn apply_builtin_preset(&mut self, preset: BuiltInPreset) {
        let mut count = 0usize;
        for (idx, p) in self.backup.probed.iter().enumerate() {
            let chk = preset.matches_item(&p.item.id);
            if chk {
                count += 1;
            }
            if let Some(slot) = self.backup.checked.get_mut(idx) {
                *slot = chk;
            }
            if let Some(nodes) = self.backup.tree.get_mut(&p.item.id) {
                for n in nodes {
                    super::tree::set_subtree_checked(n, chk);
                }
            }
        }
        // SAFETY: Rebuilds Backup tree & summary labels after applying preset.
        unsafe {
            self.rebuild_backup_tree();
            self.append_log(&fmt_profile_applied(
                self.lang,
                tr(self.lang, preset.label_key()),
                count,
            ));
        }
    }

    pub unsafe fn apply_backup_profile(&mut self, prof: &BackupProfile) {
        let mut count = 0usize;
        for (idx, p) in self.backup.probed.iter().enumerate() {
            let chk = prof.builtin_ids.iter().any(|id| id == &p.item.id);
            if chk {
                count += 1;
            }
            if let Some(slot) = self.backup.checked.get_mut(idx) {
                *slot = chk;
            }
            if let Some(nodes) = self.backup.tree.get_mut(&p.item.id) {
                for n in nodes {
                    super::tree::set_subtree_checked(n, chk);
                }
            }
        }

        if self.backup.appdata.is_empty() && !prof.appdata.is_empty() {
            self.backup.pending_appdata = prof.appdata.clone();
            spawn_appdata_scan_worker(self.hwnd as isize, self.tx.clone(), false, None);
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

        // SAFETY: Rebuilds Backup tree & summary labels after applying profile.
        unsafe {
            self.rebuild_backup_tree();
            self.append_log(&fmt_profile_applied(self.lang, &prof.name, count));
        }
    }
}

pub unsafe fn prompt_save_profile(app: *mut AppState) {
    // SAFETY: Prompts profile name cleanly on GUI thread with no `&mut AppState` held across dialog loop.
    unsafe {
        let (chrome, lang) = {
            let st = &*app;
            (st.chrome(), st.lang)
        };
        let Some(name) = prompt_text_dialog(
            chrome,
            tr(lang, K::TitleSaveProfile),
            tr(lang, K::PromptProfileName),
            "",
        ) else {
            return;
        };
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let st = &mut *app;
        let prof = st.snapshot_current_profile(trimmed);
        st.backup
            .profiles
            .retain(|p| !p.name.eq_ignore_ascii_case(trimmed));
        st.backup.profiles.push(prof);
        st.persist_ui_prefs();
    }
}

pub unsafe fn export_current_profile(app: *mut AppState) {
    // SAFETY: Displays native Save dialog cleanly with no `&mut AppState` held across dialog loop.
    unsafe {
        let (chrome, hwnd, lang, prof) = {
            let st = &*app;
            (
                st.chrome(),
                st.hwnd,
                st.lang,
                st.snapshot_current_profile("Exported Profile"),
            )
        };
        let Some(path) = save_json_file_dialog(
            hwnd,
            tr(lang, K::MenuExportProfile),
            tr(lang, K::FileFilterProfile),
            "backup-profile.rrprofile.json",
        ) else {
            return;
        };
        match save_profile_file(&path, &prof) {
            Ok(()) => show_msg(
                chrome,
                tr(lang, K::TitleSaveProfile),
                &path.display().to_string(),
                MB_ICONINFORMATION,
            ),
            Err(e) => show_msg(
                chrome,
                tr(lang, K::TitleSaveProfile),
                &format!("{:#}", e),
                MB_ICONERROR,
            ),
        }
    }
}

pub unsafe fn import_profile_from_file(app: *mut AppState) {
    // SAFETY: Displays native Open dialog and applies imported profile JSON cleanly.
    unsafe {
        let (chrome, hwnd, lang) = {
            let st = &*app;
            (st.chrome(), st.hwnd, st.lang)
        };
        let Some(path) = open_profile_file_dialog(
            hwnd,
            tr(lang, K::MenuImportProfile),
            tr(lang, K::FileFilterProfile),
        ) else {
            return;
        };
        match load_profile_file(&path) {
            Ok(prof) => {
                let st = &mut *app;
                st.backup
                    .profiles
                    .retain(|p| !p.name.eq_ignore_ascii_case(&prof.name));
                st.backup.profiles.push(prof.clone());
                st.apply_backup_profile(&prof);
                st.persist_ui_prefs();
            }
            Err(e) => show_msg(
                chrome,
                tr(lang, K::TitleSaveProfile),
                &format!("{:#}", e),
                MB_ICONERROR,
            ),
        }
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
