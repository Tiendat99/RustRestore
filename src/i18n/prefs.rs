use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::win::{appdata_local, atomic_write, read_text_no_bom};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedAppDataPref {
    pub scope_roaming: bool,
    pub folder: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupProfile {
    pub name: String,
    #[serde(default)]
    pub builtin_ids: Vec<String>,
    #[serde(default)]
    pub appdata: Vec<SavedAppDataPref>,
    #[serde(default)]
    pub custom_paths: Vec<String>,
}

pub const UI_PREFS_FILENAME: &str = "rust-restore-ui.json";

/// Supported UI languages (English default, Vietnamese, plus 6 major world languages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Vi,
    Zh,
    Ja,
    Ko,
    Es,
    Fr,
    De,
}

impl Lang {
    pub const ALL: [Lang; 8] = [
        Lang::En,
        Lang::Vi,
        Lang::Zh,
        Lang::Ja,
        Lang::Ko,
        Lang::Es,
        Lang::Fr,
        Lang::De,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Vi => "vi",
            Lang::Zh => "zh",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Vi => "Tiếng Việt",
            Lang::Zh => "简体中文",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let base = raw
            .trim()
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "en" => Some(Lang::En),
            "vi" => Some(Lang::Vi),
            "zh" => Some(Lang::Zh),
            "ja" => Some(Lang::Ja),
            "ko" => Some(Lang::Ko),
            "es" => Some(Lang::Es),
            "fr" => Some(Lang::Fr),
            "de" => Some(Lang::De),
            _ => None,
        }
    }

    #[cfg(test)]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Lang::En)
    }
}

const fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UiPrefs {
    #[serde(default)]
    pub language: String,
    #[serde(default = "default_true")]
    pub dark_theme: bool,
    #[serde(default)]
    pub window_x: Option<i32>,
    #[serde(default)]
    pub window_y: Option<i32>,
    #[serde(default)]
    pub window_w: Option<i32>,
    #[serde(default)]
    pub window_h: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub active_tab: i32,
    #[serde(default)]
    pub last_root: String,
    #[serde(default)]
    pub recent_roots: Vec<String>,
    #[serde(default)]
    pub incremental: bool,
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub encrypt_enabled: bool,
    #[serde(default)]
    pub log_drawer_open: bool,
    #[serde(default)]
    pub hide_missing: bool,
    #[serde(default)]
    pub selected_builtin_ids: Option<Vec<String>>,
    #[serde(default)]
    pub saved_appdata: Vec<SavedAppDataPref>,
    #[serde(default)]
    pub saved_custom_paths: Vec<String>,
    #[serde(default)]
    pub excluded_subkeys: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub profiles: Vec<BackupProfile>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            language: String::new(),
            dark_theme: true,
            window_x: None,
            window_y: None,
            window_w: None,
            window_h: None,
            maximized: false,
            active_tab: 0,
            last_root: String::new(),
            recent_roots: Vec::new(),
            incremental: false,
            mirror: false,
            encrypt_enabled: false,
            log_drawer_open: false,
            hide_missing: false,
            selected_builtin_ids: None,
            saved_appdata: Vec::new(),
            saved_custom_paths: Vec::new(),
            excluded_subkeys: HashMap::new(),
            profiles: Vec::new(),
        }
    }
}

/// Insert `root` at the top of MRU list, deduplicating case-insensitively on Windows and keeping at most 8.
pub fn push_recent_root(list: &mut Vec<String>, root: &str) {
    let trimmed = root.trim();
    if trimmed.is_empty() {
        return;
    }
    list.retain(|r| !r.eq_ignore_ascii_case(trimmed));
    list.insert(0, trimmed.to_string());
    list.truncate(8);
}

/// Detect the active Windows UI language, falling back to English.
pub fn detect_system_lang() -> Lang {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // SAFETY: `GetUserDefaultUILanguage` takes no pointers and returns the active UI LANGID.
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        lang_from_win_langid(lang_id)
    }
    #[cfg(not(windows))]
    {
        Lang::En
    }
}

pub fn lang_from_win_langid(lang_id: u16) -> Lang {
    match lang_id & 0x03FF {
        0x2A => Lang::Vi,
        0x04 => Lang::Zh,
        0x11 => Lang::Ja,
        0x12 => Lang::Ko,
        0x0A => Lang::Es,
        0x0C => Lang::Fr,
        0x07 => Lang::De,
        _ => Lang::En,
    }
}

fn portable_prefs_path() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join(UI_PREFS_FILENAME))
}

fn local_prefs_path() -> PathBuf {
    appdata_local().join("RustRestore").join(UI_PREFS_FILENAME)
}

pub fn load_ui_prefs_from(path: &Path) -> Option<UiPrefs> {
    let text = read_text_no_bom(path).ok()?;
    serde_json::from_str::<UiPrefs>(&text).ok()
}

pub fn save_ui_prefs_to(path: &Path, prefs: &UiPrefs) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(prefs).map_err(std::io::Error::other)?;
    atomic_write(path, json.as_bytes()).map_err(std::io::Error::other)
}

pub fn load_ui_prefs() -> UiPrefs {
    if let Some(p) = portable_prefs_path() {
        if p.is_file() {
            if let Some(prefs) = load_ui_prefs_from(&p) {
                return prefs;
            }
        }
    }
    let local = local_prefs_path();
    if local.is_file() {
        if let Some(prefs) = load_ui_prefs_from(&local) {
            return prefs;
        }
    }
    UiPrefs::default()
}

pub fn save_ui_prefs(prefs: &UiPrefs) {
    if let Some(p) = portable_prefs_path() {
        if p.is_file() && save_ui_prefs_to(&p, prefs).is_ok() {
            return;
        }
        if let Some(dir) = p.parent() {
            let probe = dir.join(".rr_ui_probe");
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                if save_ui_prefs_to(&p, prefs).is_ok() {
                    return;
                }
            }
        }
    }
    let _ = save_ui_prefs_to(&local_prefs_path(), prefs);
}

#[cfg(test)]
pub fn load_ui_lang_from(path: &Path) -> Option<Lang> {
    let prefs = load_ui_prefs_from(path)?;
    Lang::from_code(&prefs.language)
}

#[cfg(test)]
pub fn save_ui_lang_to(path: &Path, lang: Lang) -> std::io::Result<()> {
    let mut prefs = load_ui_prefs_from(path).unwrap_or_default();
    prefs.language = lang.code().to_string();
    save_ui_prefs_to(path, &prefs)
}

/// Load persisted language (portable next to EXE first, then %LOCALAPPDATA%\RustRestore),
/// or auto-detect from the Windows UI language.
pub fn load_or_detect_lang() -> Lang {
    let prefs = load_ui_prefs();
    if let Some(lang) = Lang::from_code(&prefs.language) {
        return lang;
    }
    detect_system_lang()
}

/// Save chosen language next to EXE if writable, else %LOCALAPPDATA%\RustRestore.
pub fn save_ui_lang(lang: Lang) {
    let mut prefs = load_ui_prefs();
    prefs.language = lang.code().to_string();
    save_ui_prefs(&prefs);
}
