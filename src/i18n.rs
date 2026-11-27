use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::win::appdata_local;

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

    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Lang::En)
    }
}

#[derive(Serialize, Deserialize, Default)]
struct UiPrefs {
    #[serde(default)]
    language: String,
}

/// Detect the active Windows UI language, falling back to English.
pub fn detect_system_lang() -> Lang {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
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

pub fn load_ui_lang_from(path: &Path) -> Option<Lang> {
    let text = fs::read_to_string(path).ok()?;
    let prefs: UiPrefs = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).ok()?;
    Lang::from_code(&prefs.language)
}

pub fn save_ui_lang_to(path: &Path, lang: Lang) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let prefs = UiPrefs {
        language: lang.code().to_string(),
    };
    let json = serde_json::to_string_pretty(&prefs)
        .unwrap_or_else(|_| format!("{{\n  \"language\": \"{}\"\n}}", lang.code()));
    fs::write(path, json)
}

/// Load persisted language (portable next to EXE first, then %LOCALAPPDATA%\RustRestore),
/// or auto-detect from the Windows UI language.
pub fn load_or_detect_lang() -> Lang {
    if let Some(p) = portable_prefs_path() {
        if p.is_file() {
            if let Some(lang) = load_ui_lang_from(&p) {
                return lang;
            }
        }
    }
    let local = local_prefs_path();
    if local.is_file() {
        if let Some(lang) = load_ui_lang_from(&local) {
            return lang;
        }
    }
    detect_system_lang()
}

/// Save chosen language next to EXE if writable, else %LOCALAPPDATA%\RustRestore.
pub fn save_ui_lang(lang: Lang) {
    if let Some(p) = portable_prefs_path() {
        if p.is_file() && save_ui_lang_to(&p, lang).is_ok() {
            return;
        }
        if let Some(dir) = p.parent() {
            let probe = dir.join(".rr_ui_probe");
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                if save_ui_lang_to(&p, lang).is_ok() {
                    return;
                }
            }
        }
    }
    let _ = save_ui_lang_to(&local_prefs_path(), lang);
}

#[derive(Clone, Copy)]
pub enum K {
    // Window & Top Bar
    MainWindowTitle,
    PrivAdmin,
    PrivStd,
    ThemeDark,
    ThemeLight,
    BackupFolderLabel,
    BrowseBtn,
    OpenBtn,
    BtnCheckUpdate,
    SelectBackupRootTitle,
    TabBackup,
    TabRestore,
    TabAdvanced,
    TitleAppUpdate,
    StatusCheckingUpdate,
    LogCheckingUpdate,
    StatusDownloadingUpdate,
    StatusVerifyingUpdate,
    MsgNoReleasesYet,
    MsgUpdateCanceled,

    // Startup & Bottom Bar
    StartupErrTitle,
    StartupErrPrefix,
    Ready,
    StartupLogTip,
    OpRunningMsg,

    // Tab 0: Backup
    BtnRecommended,
    BtnAll,
    BtnNone,
    BtnRescan,
    BtnExpandCollapseAll,
    BtnStartBackup,
    ColBackupItem,
    ColCategory,
    ColDetectedOnC,
    ColRestoreInfoScope,

    // Tab 1: Restore
    SnapshotLabel,
    BtnRefresh,
    BtnRestorable,
    BtnRestoreSelected,
    NoSnapshotsFound,
    NoSnapshotSelected,
    ColRestoreItem,
    ColActionOnApply,
    ColTargetScope,
    EncryptedTag,

    // Tab 2: Advanced
    AdvHdrSecurity,
    BackupModeLabel,
    ModeTimestamped,
    ModeIncremental,
    ChkEncryptBackups,
    BtnSetPassword,
    PwStatOff,
    PwStatSet,
    PwStatPrompt,
    BtnEncryptSnap,
    BtnDecryptSnap,
    BtnDeleteSnap,
    AdvHdrSchedule,
    FreqLabel,
    FreqDaily,
    FreqWeekly,
    FreqOnLogon,
    TimeLabel,
    AutoModeLabel,
    AutoIncRec,
    AutoSnapshot,
    KeepLastLabel,
    KeepAll,
    Keep3,
    Keep5,
    Keep10,
    BtnSaveEnable,
    BtnRunNow,
    BtnDisable,
    SchedChecking,
    AdvHdrTools,
    ToolsChecking,
    CheckingCliTools,
    ToolAvailable,
    ToolNotFound,
    BtnRefreshTools,
    BtnOpenAutoLog,

    // Backup/Restore Modes & Summaries
    ModeLabelInc,
    ModeLabelEncInc,
    ModeLabelEncSnap,
    ModeLabelSnap,
    ModeDescEncInc,
    ModeDescInc,
    ModeDescEncSnap,
    ModeDescSnap,
    SummaryModeInc,
    SummaryModeSnap,

    // Modals & Prompts
    DlgCheckAll,
    DlgUncheckAll,
    DlgAddFolder,
    DlgAddFile,
    DlgOk,
    DlgCancel,
    DlgSelectAddFolder,
    DlgSelectAddFile,
    FileFilterAll,
    PromptConfirmPw,
    TitlePwRequired,
    MsgEnterPw,
    TitlePwMismatch,
    MsgPwMismatch,
    ScanningAppData,
    TitleAppDataPicker,
    ColAppDataFolder,
    ColDetectedSize,
    TitleCustomPicker,
    ColSourcePath,
    ColSize,
    TitlePackagesPicker,
    ColPackage,
    ColVersion,
    VerLatest,

    // Context Menus & Tree Dialogs
    CtxCheck,
    CtxUncheck,
    CtxCollapse,
    CtxExpand,
    CtxBackupOne,
    CtxOpenSource,
    CtxRestoreOne,
    CtxOpenBackupSub,
    CtxOpenTarget,
    CtxEditCustomPath,
    CtxDeleteFromSnap,
    TitleTreeView,
    MsgRestoreTreeNoExpand,

    // Dialogs & Notifications in GUI
    MsgChooseValidFolder,
    TitleSetProtectPw,
    PromptSetProtectPw,
    TitleSetPw,
    PromptSetPw,
    TitleConfirmBackup,
    TitleUnlockSnap,
    TitleConfirmRestore,
    TitleOpenSource,
    MsgNoLocalFolder,
    TitleOpenTarget,
    MsgTargetNotExist,
    TitleEditTargetPath,
    TitleUpdateFailed,
    TitleDeleteFromSnap,
    TitleDeleteFailed,
    TitleEncryptSnap,
    TitleDecryptSnap,
    TitleDeleteSnap,
    TitleInvalidTime,
    TitleSaveCfgFailed,
    TitleAutoScheduled,
    TitleSchedError,
    TitleAutoComplete,
    TitleAutoFailed,
    LogAutoStarting,
    LogAutoRemoved,
    TitleAutoLog,
    MsgAutoLogMissing,

    // Discovery / Manifest Display
    LockedTag,
    RefOnly,
    NeedsAdmin,
    CatAppData,
    CatCustom,
    ActionCopyAppDataRoaming,
    ActionCopyAppDataLocal,
    ActionRestoreOrigPath,
    ErrSnapEncDelete,
    ErrEntryOutOfRange,
    ErrTargetEmpty,
    ErrOnlyCustomEditable,
    ErrNoManifestDelete,

    // Probe Badges & Tree Details
    BadgeNotFound,
    BadgeEmpty,
    BadgeFound,
    BadgeReady,
    BadgeNone,
    BadgeNoneWifi,
    TraceAppDataSkip,
    TraceOneDataType,
    TraceOneDataTypeSkip,
    StatusAvailable,
    StatusNotInstalled,

    // Sub-item Labels & Descriptions
    SubBookmarksLabel,
    SubBookmarksDesc,
    SubPrefsLabel,
    SubPrefsDesc,
    SubExtsLabel,
    SubExtsDesc,
    SubMiscLabel,
    SubMiscDesc,
    SteamConfigLabel,
    SteamUserdataLabel,
    SteamGamesListLabel,
    SteamGamesManifests,
    AppsRegLabel,
    AppsRegDesc,
    AppsWingetLabel,
    AppsScoopLabel,
    AppsChocoLabel,
    RegHkcuRun,
    RegHklmRun,
    RegExplorer,
    RegThemes,
    RegDesktop,
    WifiProfileKey,
    CodeExtsLabel,
    CodeExtsDesc,

    // Execution Outcomes & Worker Logs
    OutFirefoxNotFound,
    OutFirefoxBackedUp,
    OutBackupSrcMissing,
    OutFirefoxRunning,
    OutFirefoxRestored,
    OutBackupFolderMissing,
    OutMissingTargetName,
    OutMissingOrigPath,
    OutUnexpectedBuiltin,
    OutNothingToCopy,
    VerbCopied,
    VerbRestored,
    OutSrcPathNotFound,
    OutNothingInBackup,
    OutBrowserDataNotFound,
    OutNoBrowserProfiles,
    OutBrowserRestored,
    OutSteamNotFound,
    OutSteamBackedUp,
    OutSteamRunning,
    OutSteamNotInstalled,
    OutSteamRestored,
    SuffixPartial,
    OutAppsNoTargets,
    OutNoPkgsSelected,
    OutStoreUnsupported,
    OutEnvNotFound,
    OutEnvEmpty,
    OutHostsCopied,
    OutHostsMissing,
    OutHostsRestored,
    OutRegNoneExported,
    OutRegFolderMissing,
    OutRegNoneFound,
    OutFontsFolderMissing,
    OutFontsBackedUp,
    OutFontsMissing,
    OutFontsRestored,
    OutTasksFallback,
    OutTasksNone,
    OutSysRefOk,
    OutWifiNone,
    OutWifiExportNone,
    OutWifiNoXmlInBak,
    OutWifiNoXml,
    OutNetRefOk,
    OutActivationOk,

    // Runner & Worker Status
    ProgCompressing,
    LogCompressing,
    TitleBackupComplete,
    TitleBackupFailed,
    LogPwMissing,
    TitleRestoreCancelled,
    MsgPwRequiredDecrypt,
    ProgDecrypting,
    LogDecrypting,
    TitleDecryptionFailed,
    LogRestoreFinished,
    TitleRestoreComplete,
    MsgRestoreComplete,
    OpEncrypting,
    OpUnlocking,
    ProgDone,
    ErrSnapAlreadyEncrypted,
    ErrSnapNoArchive,
    TitleSnapEncrypted,
    TitleSnapUnlocked,
    TitleSnapOpFailed,

    // Summary File
    SummaryDpapi1,
    SummaryDpapi2,

    // Schedule Validation & Status
    ErrTimeFormat,
    ErrTimeRange,
    SchedUnavailable,
    SchedNotConfigured,
    SchedUnknown,
    SchedStatusReady,
}

#[inline]
const fn pick(lang: Lang, row: [&'static str; 8]) -> &'static str {
    row[lang as usize]
}

// Column order in every row array: [En, Vi, Zh, Ja, Ko, Es, Fr, De]
pub const fn tr(lang: Lang, key: K) -> &'static str {
    use K::*;
    let row: [&'static str; 8] = match key {
        MainWindowTitle => [
            "Rust Restore  —  C: Drive Backup & Restore",
            "Rust Restore  —  Sao lưu & Khôi phục ổ C:",
            "Rust Restore  —  C 盘备份与恢复",
            "Rust Restore  —  C: ドライブのバックアップと復元",
            "Rust Restore  —  C: 드라이브 백업 및 복원",
            "Rust Restore  —  Respaldo y Restauración de C:",
            "Rust Restore  —  Sauvegarde et Restauration C:",
            "Rust Restore  —  C:-Laufwerk Sicherung & Wiederherstellung",
        ],
        PrivAdmin => [
            "Admin Mode",
            "Quyền Admin",
            "管理员模式",
            "管理者モード",
            "관리자 모드",
            "Modo Admin",
            "Mode Admin",
            "Admin-Modus",
        ],
        PrivStd => [
            "Std (Need Admin)",
            "Thường (Cần Admin)",
            "标准 (需管理员)",
            "標準 (管理者推奨)",
            "일반 (관리자 필요)",
            "Estándar (Req. Admin)",
            "Std (Admin requis)",
            "Standard (Admin nötig)",
        ],
        ThemeDark => [
            "Theme: Dark",
            "Giao diện: Tối",
            "主题: 深色",
            "テーマ: ダーク",
            "테마: 다크",
            "Tema: Oscuro",
            "Thème : Sombre",
            "Design: Dunkel",
        ],
        ThemeLight => [
            "Theme: Light",
            "Giao diện: Sáng",
            "主题: 浅色",
            "テーマ: ライト",
            "테마: 라이트",
            "Tema: Claro",
            "Thème : Clair",
            "Design: Hell",
        ],
        BackupFolderLabel => [
            "Backup Folder:",
            "Thư mục lưu:",
            "备份文件夹:",
            "保存先フォルダ:",
            "백업 폴더:",
            "Carpeta:",
            "Dossier :",
            "Zielordner:",
        ],
        BrowseBtn => [
            "Browse...",
            "Chọn...",
            "浏览...",
            "参照...",
            "찾아보기...",
            "Examinar...",
            "Parcourir...",
            "Durchsuchen...",
        ],
        OpenBtn => [
            "Open",
            "Mở",
            "打开",
            "開く",
            "열기",
            "Abrir",
            "Ouvrir",
            "Öffnen",
        ],
        SelectBackupRootTitle => [
            "Select Backup Root Folder",
            "Chọn thư mục gốc lưu bản sao lưu",
            "选择备份根目录",
            "バックアップ先ルートフォルダを選択",
            "백업 루트 폴더 선택",
            "Seleccionar carpeta raíz de respaldo",
            "Sélectionner le dossier racine de sauvegarde",
            "Sicherungs-Stammordner auswählen",
        ],
        BtnCheckUpdate => [
            "Check Update",
            "Kiểm tra cập nhật",
            "检查更新",
            "更新確認",
            "업데이트 확인",
            "Buscar act.",
            "Mise à jour",
            "Update prüfen",
        ],
        TitleAppUpdate => [
            "Rust Restore Update",
            "Cập nhật Rust Restore",
            "Rust Restore 更新",
            "Rust Restore アップデート",
            "Rust Restore 업데이트",
            "Actualización de Rust Restore",
            "Mise à jour Rust Restore",
            "Rust Restore Update",
        ],
        StatusCheckingUpdate => [
            "Checking GitHub for updates...",
            "Đang kiểm tra bản mới trên GitHub...",
            "正在从 GitHub 检查更新...",
            "GitHub で更新を確認しています...",
            "GitHub에서 업데이트 확인 중...",
            "Buscando actualizaciones en GitHub...",
            "Vérification des mises à jour sur GitHub...",
            "Suche nach Updates auf GitHub...",
        ],
        LogCheckingUpdate => [
            "Checking GitHub Releases (Tiendat99/RustRestore) for a newer portable version...",
            "Đang kiểm tra GitHub Releases (Tiendat99/RustRestore) để tìm bản portable mới hơn...",
            "正在检查 GitHub Releases (Tiendat99/RustRestore) 是否有新版便携版...",
            "GitHub Releases (Tiendat99/RustRestore) で新しいポータブル版を確認中...",
            "GitHub Releases (Tiendat99/RustRestore)에서 새 포터블 버전 확인 중...",
            "Comprobando GitHub Releases (Tiendat99/RustRestore) para una versión portable nueva...",
            "Vérification de GitHub Releases (Tiendat99/RustRestore) pour une version portable...",
            "Prüfe GitHub Releases (Tiendat99/RustRestore) auf eine neuere Portable-Version...",
        ],
        StatusDownloadingUpdate => [
            "Downloading portable update from GitHub...",
            "Đang tải bản cập nhật portable từ GitHub...",
            "正在从 GitHub 下载便携更新包...",
            "GitHub からポータブル更新をダウンロード中...",
            "GitHub에서 포터블 업데이트 다운로드 중...",
            "Descargando actualización portable desde GitHub...",
            "Téléchargement de la mise à jour portable depuis GitHub...",
            "Portable-Update wird von GitHub heruntergeladen...",
        ],
        StatusVerifyingUpdate => [
            "Verifying SHA-256 & staging update...",
            "Đang kiểm tra SHA-256 và chuẩn bị cập nhật...",
            "正在校验 SHA-256 并准备更新...",
            "SHA-256 を検証して更新を準備中...",
            "SHA-256 검증 및 업데이트 준비 중...",
            "Verificando SHA-256 y preparando actualización...",
            "Vérification SHA-256 et préparation de la mise à jour...",
            "SHA-256 wird geprüft und Update vorbereitet...",
        ],
        MsgNoReleasesYet => [
            "No published releases were found on GitHub yet.",
            "Chưa có bản phát hành (Release) nào được đăng trên GitHub.",
            "GitHub 上尚未发布任何正式版本。",
            "GitHub に公開済みのリリースはまだありません。",
            "GitHub에 게시된 릴리스가 아직 없습니다.",
            "Aún no hay versiones publicadas en GitHub.",
            "Aucune version publiée trouvée sur GitHub pour le moment.",
            "Es wurden noch keine veröffentlichten Releases auf GitHub gefunden.",
        ],
        MsgUpdateCanceled => [
            "[Update] Update canceled by user.",
            "[Cập nhật] Người dùng đã hủy cập nhật.",
            "[更新] 用户已取消更新。",
            "[更新] ユーザーによって更新がキャンセルされました。",
            "[업데이트] 사용자가 업데이트를 취소했습니다.",
            "[Actualización] Actualización cancelada por el usuario.",
            "[Mise à jour] Mise à jour annulée par l'utilisateur.",
            "[Update] Update vom Benutzer abgebrochen.",
        ],
        TabBackup => [
            "  1. Backup (Save from C:)  ",
            "  1. Sao lưu (Từ ổ C:)  ",
            "  1. 备份 (从 C 盘保存)  ",
            "  1. バックアップ (C: から保存)  ",
            "  1. 백업 (C:에서 저장)  ",
            "  1. Respaldar (Desde C:)  ",
            "  1. Sauvegarder (Depuis C:)  ",
            "  1. Sichern (Von C:)  ",
        ],
        TabRestore => [
            "  2. Restore (Apply to C:)  ",
            "  2. Khôi phục (Áp dụng về C:)  ",
            "  2. 恢复 (应用到 C 盘)  ",
            "  2. 復元 (C: へ適用)  ",
            "  2. 복원 (C:에 적용)  ",
            "  2. Restaurar (Aplicar a C:)  ",
            "  2. Restaurer (Vers C:)  ",
            "  2. Wiederherstellen (Auf C:)  ",
        ],
        TabAdvanced => [
            "  3. Advanced (Sync, Security && Auto)  ",
            "  3. Nâng cao (Đồng bộ, Bảo mật && Tự động)  ",
            "  3. 高级 (同步、安全与自动)  ",
            "  3. 詳細 (同期・保護・自動)  ",
            "  3. 고급 (동기화, 보안 && 자동)  ",
            "  3. Avanzado (Sinc., Seguridad && Auto)  ",
            "  3. Avancé (Synchro, Sécurité && Auto)  ",
            "  3. Erweitert (Sync, Schutz && Auto)  ",
        ],
        StartupErrTitle => [
            "Rust Restore Error",
            "Lỗi Rust Restore",
            "Rust Restore 错误",
            "Rust Restore エラー",
            "Rust Restore 오류",
            "Error de Rust Restore",
            "Erreur Rust Restore",
            "Rust Restore Fehler",
        ],
        StartupErrPrefix => [
            "Rust Restore failed to start:",
            "Rust Restore không thể khởi động:",
            "Rust Restore 启动失败:",
            "Rust Restore を起動できませんでした:",
            "Rust Restore를 시작하지 못했습니다:",
            "Error al iniciar Rust Restore:",
            "Impossible de démarrer Rust Restore :",
            "Rust Restore konnte nicht gestartet werden:",
        ],
        Ready => [
            "Ready",
            "Sẵn sàng",
            "就绪",
            "準備完了",
            "준비됨",
            "Listo",
            "Prêt",
            "Bereit",
        ],
        StartupLogTip => [
            "Ready. Click '▸' (or double-click) any item to expand its sub-items inline, or right-click for actions.",
            "Sẵn sàng. Bấm '▸' (hoặc nhấp đúp) vào mục để mở rộng các mục con, hoặc chuột phải để mở menu.",
            "就绪。点击“▸”（或双击）任意项目即可展开子项，或右键查看更多操作。",
            "準備完了。「▸」をクリック（またはダブルクリック）でサブ項目を展開、右クリックで操作メニューを開きます。",
            "준비됨. '▸'를 클릭(또는 더블 클릭)하여 하위 항목을 펼치거나 우클릭하여 작업을 선택하세요.",
            "Listo. Haz clic en '▸' (o doble clic) para expandir subelementos, o clic derecho para opciones.",
            "Prêt. Cliquez sur '▸' (ou double-cliquez) pour déplier les sous-éléments, ou clic droit pour le menu.",
            "Bereit. Klicken Sie auf '▸' (oder Doppelklick) zum Aufklappen, oder Rechtsklick für Aktionen.",
        ],
        OpRunningMsg => [
            "An operation is currently running. Please wait for it to finish.",
            "Một tác vụ đang chạy. Vui lòng chờ hoàn tất.",
            "当前有操作正在运行，请等待其完成。",
            "現在処理を実行中です。完了するまでお待ちください。",
            "작업이 진행 중입니다. 완료될 때까지 기다려 주세요.",
            "Hay una operación en curso. Espera a que termine.",
            "Une opération est en cours. Veuillez patienter.",
            "Ein Vorgang wird ausgeführt. Bitte warten Sie, bis er abgeschlossen ist.",
        ],
        BtnRecommended => [
            "Recommended",
            "Đề xuất",
            "推荐项",
            "推奨",
            "권장",
            "Recomendado",
            "Recommandé",
            "Empfohlen",
        ],
        BtnAll => [
            "All",
            "Tất cả",
            "全选",
            "すべて",
            "전체",
            "Todo",
            "Tout",
            "Alle",
        ],
        BtnNone => [
            "None",
            "Bỏ chọn",
            "清空",
            "解除",
            "해제",
            "Ninguno",
            "Aucun",
            "Keine",
        ],
        BtnRescan => [
            "Rescan C:",
            "Quét lại C:",
            "重新扫描 C:",
            "C: 再スキャン",
            "C: 다시 스캔",
            "Reescanear C:",
            "Analyser C:",
            "C: neu scannen",
        ],
        BtnExpandCollapseAll => [
            "Expand / Collapse All",
            "Mở / Thu gọn tất cả",
            "全部展开 / 折叠",
            "すべて展開 / 折りたたみ",
            "모두 펼치기 / 접기",
            "Expandir / Contraer todo",
            "Tout déplier / replier",
            "Alle auf- / zuklappen",
        ],
        BtnStartBackup => [
            "Start Backup",
            "Bắt đầu sao lưu",
            "开始备份",
            "バックアップ開始",
            "백업 시작",
            "Iniciar respaldo",
            "Lancer sauvegarde",
            "Sicherung starten",
        ],
        ColBackupItem => [
            "Item (click ▸ to expand tree, right-click for menu)",
            "Mục (bấm ▸ để mở cây, chuột phải để mở menu)",
            "项目 (点击 ▸ 展开目录树，右键打开菜单)",
            "項目 (▸ で展開、右クリックでメニュー)",
            "항목 (▸ 클릭 시 펼치기, 우클릭 시 메뉴)",
            "Elemento (clic en ▸ para expandir, clic der. menú)",
            "Élément (cliquer sur ▸ pour déplier, clic droit menu)",
            "Element (▸ zum Aufklappen, Rechtsklick für Menü)",
        ],
        ColCategory => [
            "Category",
            "Nhóm",
            "类别",
            "カテゴリ",
            "분류",
            "Categoría",
            "Catégorie",
            "Kategorie",
        ],
        ColDetectedOnC => [
            "Detected on C:",
            "Phát hiện trên C:",
            "在 C 盘检测到",
            "C: での検出",
            "C: 감지 상태",
            "Detectado en C:",
            "Détecté sur C:",
            "Auf C: erkannt",
        ],
        ColRestoreInfoScope => [
            "Restore Info / Scope",
            "Khôi phục / Phạm vi",
            "恢复说明 / 范围",
            "復元方法 / 範囲",
            "복원 정보 / 범위",
            "Info / Alcance",
            "Restauration / Portée",
            "Info / Umfang",
        ],
        SnapshotLabel => [
            "Snapshot:",
            "Bản sao lưu:",
            "快照:",
            "スナップショット:",
            "스냅샷:",
            "Copia:",
            "Instantané :",
            "Schnappschuss:",
        ],
        BtnRefresh => [
            "Refresh",
            "Làm mới",
            "刷新",
            "更新",
            "새로 고침",
            "Actualizar",
            "Actualiser",
            "Aktualisieren",
        ],
        BtnRestorable => [
            "Restorable",
            "Khôi phục được",
            "可恢复项",
            "復元可能",
            "복원 가능",
            "Restaurable",
            "Restaurable",
            "Wiederherstellbar",
        ],
        BtnRestoreSelected => [
            "Restore Selected",
            "Khôi phục mục chọn",
            "恢复所选项目",
            "選択項目を復元",
            "선택 항목 복원",
            "Restaurar selección",
            "Restaurer la sélection",
            "Auswahl wiederherstellen",
        ],
        NoSnapshotsFound => [
            "(No backups with backup_manifest.json found in folder)",
            "(Không tìm thấy bản sao lưu có backup_manifest.json)",
            "(未在文件夹中找到含 backup_manifest.json 的备份)",
            "(backup_manifest.json を含むバックアップが見つかりません)",
            "(폴더에 backup_manifest.json이 포함된 백업이 없습니다)",
            "(No se encontraron respaldos con backup_manifest.json)",
            "(Aucune sauvegarde avec backup_manifest.json trouvée)",
            "(Keine Sicherungen mit backup_manifest.json gefunden)",
        ],
        NoSnapshotSelected => [
            "No snapshot selected",
            "Chưa chọn bản sao lưu",
            "未选择快照",
            "スナップショット未選択",
            "선택된 스냅샷 없음",
            "Sin copia seleccionada",
            "Aucun instantané sélectionné",
            "Kein Schnappschuss ausgewählt",
        ],
        ColRestoreItem => [
            "Backed-up Item (click ▸ to expand, right-click = menu)",
            "Mục đã sao lưu (bấm ▸ để mở, chuột phải = menu)",
            "已备份项目 (点击 ▸ 展开，右键菜单)",
            "バックアップ項目 (▸ で展開、右クリック = メニュー)",
            "백업된 항목 (▸ 클릭 펼치기, 우클릭 = 메뉴)",
            "Elemento respaldado (clic ▸ expandir, clic der. menú)",
            "Élément sauvegardé (▸ déplier, clic droit = menu)",
            "Gesichertes Element (▸ aufklappen, Rechtsklick = Menü)",
        ],
        ColActionOnApply => [
            "Action on Apply",
            "Hành động khi khôi phục",
            "恢复操作",
            "適用時の操作",
            "적용 시 작업",
            "Acción al aplicar",
            "Action à appliquer",
            "Aktion bei Anwendung",
        ],
        ColTargetScope => [
            "Target / Scope",
            "Đích / Phạm vi",
            "目标 / 范围",
            "復元先 / 範囲",
            "대상 / 범위",
            "Destino / Alcance",
            "Cible / Portée",
            "Ziel / Umfang",
        ],
        EncryptedTag => [
            " [Encrypted]",
            " [Đã mã hóa]",
            " [已加密]",
            " [暗号化済み]",
            " [암호화됨]",
            " [Cifrado]",
            " [Chiffré]",
            " [Verschlüsselt]",
        ],
        AdvHdrSecurity => [
            "[1] BACKUP MODE & OPTIONAL PROTECTION",
            "[1] CHẾ ĐỘ SAO LƯU & BẢO VỆ MẬT KHẨU",
            "[1] 备份模式与可选加密保护",
            "[1] バックアップモードと暗号化保護",
            "[1] 백업 모드 및 선택적 암호화 보호",
            "[1] MODO DE RESPALDO Y PROTECCIÓN",
            "[1] MODE DE SAUVEGARDE ET PROTECTION",
            "[1] SICHERUNGSMODUS & PASSWORTSCHUTZ",
        ],
        BackupModeLabel => [
            "Backup Mode:",
            "Chế độ lưu:",
            "备份模式:",
            "モード:",
            "백업 모드:",
            "Modo:",
            "Mode :",
            "Modus:",
        ],
        ModeTimestamped => [
            "Timestamped Snapshot (Backup_YYYY-MM-DD_HHMMSS)",
            "Ảnh chụp theo thời gian (Backup_YYYY-MM-DD_HHMMSS)",
            "时间戳快照 (Backup_YYYY-MM-DD_HHMMSS)",
            "日時スナップショット (Backup_YYYY-MM-DD_HHMMSS)",
            "타임스탬프 스냅샷 (Backup_YYYY-MM-DD_HHMMSS)",
            "Instantánea con fecha (Backup_YYYY-MM-DD_HHMMSS)",
            "Instantané horodaté (Backup_YYYY-MM-DD_HHMMSS)",
            "Zeitstempel-Schnappschuss (Backup_YYYY-MM-DD_HHMMSS)",
        ],
        ModeIncremental => [
            "Incremental Sync (Update Backup_Latest — Fast & Saves Space)",
            "Đồng bộ tăng dần (Cập nhật Backup_Latest — Nhanh & Tiết kiệm)",
            "增量同步 (更新 Backup_Latest — 快速且省空间)",
            "増分同期 (Backup_Latest を更新 — 高速・省容量)",
            "증분 동기화 (Backup_Latest 업데이트 — 빠르고 절약)",
            "Sincronización incremental (Actualiza Backup_Latest)",
            "Synchro incrémentielle (Maj Backup_Latest — Rapide)",
            "Inkrementelle Synchro (Backup_Latest — Schnell & Sparsam)",
        ],
        ChkEncryptBackups => [
            "Password-protect backups (Compressed && AES-256-GCM)",
            "Đặt mật khẩu bảo vệ bản sao lưu (Nén && AES-256-GCM)",
            "使用密码保护备份 (压缩 && AES-256-GCM 加密)",
            "パスワード保護する (圧縮 && AES-256-GCM 暗号化)",
            "백업 암호 보호 (압축 && AES-256-GCM 암호화)",
            "Proteger con contraseña (Comprimido && AES-256-GCM)",
            "Protéger par mot de passe (Compressé && AES-256-GCM)",
            "Mit Passwort schützen (Komprimiert && AES-256-GCM)",
        ],
        BtnSetPassword => [
            "Set Password...",
            "Đặt mật khẩu...",
            "设置密码...",
            "パスワード設定...",
            "암호 설정...",
            "Fijar clave...",
            "Mot de passe...",
            "Passwort...",
        ],
        PwStatOff => [
            "Optional: off (plain folders)",
            "Tùy chọn: tắt (thư mục thường)",
            "可选: 关闭 (明文文件夹)",
            "任意: オフ (通常フォルダ)",
            "선택 사항: 끔 (일반 폴더)",
            "Opcional: desactivado (sin cifrar)",
            "Option : désactivée (dossiers clairs)",
            "Optional: aus (Klartext-Ordner)",
        ],
        PwStatSet => [
            "Password set (ready for AES-256)",
            "Đã đặt mật khẩu (sẵn sàng AES-256)",
            "密码已设置 (AES-256 就绪)",
            "パスワード設定済み (AES-256 準備完了)",
            "암호 설정됨 (AES-256 준비)",
            "Clave lista (AES-256)",
            "Mot de passe prêt (AES-256)",
            "Passwort gesetzt (AES-256 bereit)",
        ],
        PwStatPrompt => [
            "Will prompt on Start Backup",
            "Sẽ hỏi khi Bắt đầu sao lưu",
            "开始备份时将提示输入",
            "バックアップ開始時に入力",
            "백업 시작 시 입력 요청",
            "Se pedirá al respaldar",
            "Demandé au lancement",
            "Abfrage beim Start",
        ],
        BtnEncryptSnap => [
            "Encrypt Selected Snapshot...",
            "Mã hóa bản sao lưu đang chọn...",
            "加密所选快照...",
            "選択スナップショットを暗号化...",
            "선택한 스냅샷 암호화...",
            "Cifrar copia seleccionada...",
            "Chiffrer l'instantané...",
            "Schnappschuss verschlüsseln...",
        ],
        BtnDecryptSnap => [
            "Unlock / Decrypt Snapshot...",
            "Mở khóa / Giải mã bản sao lưu...",
            "解锁 / 解密快照...",
            "スナップショットを復号...",
            "스냅샷 잠금 해제 / 복호화...",
            "Descifrar copia seleccionada...",
            "Déchiffrer l'instantané...",
            "Schnappschuss entschlüsseln...",
        ],
        BtnDeleteSnap => [
            "Delete Selected Snapshot...",
            "Xóa bản sao lưu đang chọn...",
            "删除所选快照...",
            "選択スナップショットを削除...",
            "선택한 스냅샷 삭제...",
            "Eliminar copia seleccionada...",
            "Supprimer l'instantané...",
            "Schnappschuss löschen...",
        ],
        AdvHdrSchedule => [
            "[2] SCHEDULED AUTO-BACKUP (WINDOWS TASK SCHEDULER)",
            "[2] LỊCH SAO LƯU TỰ ĐỘNG (WINDOWS TASK SCHEDULER)",
            "[2] 定时自动备份 (WINDOWS 任务计划程序)",
            "[2] 自動バックアップスケジュール (WINDOWS タスクスケジューラ)",
            "[2] 예약 자동 백업 (WINDOWS 작업 스케줄러)",
            "[2] RESPALDO AUTOMÁTICO (PROGRAMADOR DE TAREAS)",
            "[2] SAUVEGARDE AUTO PLANIFIÉE (PLANIFICATEUR WINDOWS)",
            "[2] GEPLANTE AUTO-SICHERUNG (WINDOWS-AUFGABENPLANUNG)",
        ],
        FreqLabel => [
            "Frequency:",
            "Tần suất:",
            "频率:",
            "頻度:",
            "빈도:",
            "Frecuencia:",
            "Fréquence :",
            "Intervall:",
        ],
        FreqDaily => [
            "Daily",
            "Hằng ngày",
            "每天",
            "毎日",
            "매일",
            "Diario",
            "Quotidien",
            "Täglich",
        ],
        FreqWeekly => [
            "Weekly (Sunday)",
            "Hằng tuần (Chủ nhật)",
            "每周 (周日)",
            "毎週 (日曜)",
            "매주 (일요일)",
            "Semanal (Domingo)",
            "Hebdo (Dimanche)",
            "Wöchentlich (So)",
        ],
        FreqOnLogon => [
            "At Windows Logon",
            "Khi đăng nhập Windows",
            "登录 Windows 时",
            "Windows ログオン時",
            "Windows 로그온 시",
            "Al iniciar Windows",
            "À l'ouverture de session",
            "Bei Windows-Anmeldung",
        ],
        TimeLabel => [
            "Time (24h):",
            "Giờ (24h):",
            "时间 (24小时):",
            "時刻 (24h):",
            "시간 (24h):",
            "Hora (24h):",
            "Heure (24h) :",
            "Zeit (24h):",
        ],
        AutoModeLabel => [
            "Auto Mode:",
            "Kiểu tự động:",
            "自动模式:",
            "自動モード:",
            "자동 모드:",
            "Modo auto:",
            "Mode auto :",
            "Auto-Modus:",
        ],
        AutoIncRec => [
            "Incremental Sync (Recommended)",
            "Đồng bộ tăng dần (Đề xuất)",
            "增量同步 (推荐)",
            "増分同期 (推奨)",
            "증분 동기화 (권장)",
            "Sinc. incremental (Recomendado)",
            "Synchro incrémentielle (Recommandé)",
            "Inkrementelle Synchro (Empfohlen)",
        ],
        AutoSnapshot => [
            "Timestamped Snapshot",
            "Ảnh chụp theo thời gian",
            "时间戳快照",
            "日時スナップショット",
            "타임스탬프 스냅샷",
            "Instantánea con fecha",
            "Instantané horodaté",
            "Zeitstempel-Schnappschuss",
        ],
        KeepLastLabel => [
            "Keep Last:",
            "Giữ lại:",
            "保留数量:",
            "保持数:",
            "보관 개수:",
            "Conservar:",
            "Conserver :",
            "Behalten:",
        ],
        KeepAll => [
            "All snapshots",
            "Tất cả bản lưu",
            "保留全部快照",
            "すべて保持",
            "모든 스냅샷",
            "Todas las copias",
            "Tous les instantanés",
            "Alle behalten",
        ],
        Keep3 => [
            "Last 3",
            "3 bản gần nhất",
            "最近 3 份",
            "最新 3 件",
            "최근 3개",
            "Últimas 3",
            "3 derniers",
            "Letzte 3",
        ],
        Keep5 => [
            "Last 5",
            "5 bản gần nhất",
            "最近 5 份",
            "最新 5 件",
            "최근 5개",
            "Últimas 5",
            "5 derniers",
            "Letzte 5",
        ],
        Keep10 => [
            "Last 10",
            "10 bản gần nhất",
            "最近 10 份",
            "最新 10 件",
            "최근 10개",
            "Últimas 10",
            "10 derniers",
            "Letzte 10",
        ],
        BtnSaveEnable => [
            "Save && Enable",
            "Lưu && Bật lịch",
            "保存并启用",
            "保存して有効化",
            "저장 && 활성화",
            "Guardar && Activar",
            "Enregistrer && Activer",
            "Speichern && Aktivieren",
        ],
        BtnRunNow => [
            "Run Now",
            "Chạy ngay",
            "立即运行",
            "今すぐ実行",
            "지금 실행",
            "Ejecutar ya",
            "Exécuter",
            "Jetzt starten",
        ],
        BtnDisable => [
            "Disable",
            "Tắt lịch",
            "禁用",
            "無効化",
            "비활성화",
            "Desactivar",
            "Désactiver",
            "Deaktivieren",
        ],
        SchedChecking => [
            "Schedule: Checking...",
            "Lịch trình: Đang kiểm tra...",
            "计划任务: 检查中...",
            "スケジュール: 確認中...",
            "예약: 확인 중...",
            "Programación: Comprobando...",
            "Planification : Vérification...",
            "Zeitplan: Wird geprüft...",
        ],
        AdvHdrTools => [
            "[3] PACKAGE MANAGERS (WINGET / SCOOP / CHOCO) & LOGS",
            "[3] TRÌNH QUẢN LÝ GÓI (WINGET / SCOOP / CHOCO) & NHẬT KÝ",
            "[3] 包管理器 (WINGET / SCOOP / CHOCO) 与日志",
            "[3] パッケージマネージャー (WINGET / SCOOP / CHOCO) とログ",
            "[3] 패키지 관리자 (WINGET / SCOOP / CHOCO) 및 로그",
            "[3] GESTORES DE PAQUETES (WINGET / SCOOP / CHOCO) Y REGISTRO",
            "[3] GESTIONNAIRES DE PAQUETS (WINGET / SCOOP / CHOCO) & JOURNAUX",
            "[3] PAKETMANAGER (WINGET / SCOOP / CHOCO) & PROTOKOLLE",
        ],
        ToolsChecking => [
            "CLI Tools: Checking...",
            "Công cụ CLI: Đang kiểm tra...",
            "CLI 工具: 检查中...",
            "CLI ツール: 確認中...",
            "CLI 도구: 확인 중...",
            "Herramientas CLI: Comprobando...",
            "Outils CLI : Vérification...",
            "CLI-Tools: Wird geprüft...",
        ],
        CheckingCliTools => [
            "Checking Winget, Scoop, Chocolatey...",
            "Đang kiểm tra Winget, Scoop, Chocolatey...",
            "正在检查 Winget, Scoop, Chocolatey...",
            "Winget, Scoop, Chocolatey を確認中...",
            "Winget, Scoop, Chocolatey 확인 중...",
            "Comprobando Winget, Scoop, Chocolatey...",
            "Vérification de Winget, Scoop, Chocolatey...",
            "Prüfe Winget, Scoop, Chocolatey...",
        ],
        ToolAvailable => [
            "Available",
            "Có sẵn",
            "可用",
            "利用可能",
            "사용 가능",
            "Disponible",
            "Disponible",
            "Verfügbar",
        ],
        ToolNotFound => [
            "Not found",
            "Không có",
            "未找到",
            "未検出",
            "없음",
            "No encontrado",
            "Introuvable",
            "Nicht gefunden",
        ],
        BtnRefreshTools => [
            "Refresh CLI Tools",
            "Kiểm tra lại CLI",
            "刷新 CLI 工具",
            "CLI ツール再確認",
            "CLI 도구 새로 고침",
            "Actualizar CLI",
            "Actualiser CLI",
            "CLI-Tools prüfen",
        ],
        BtnOpenAutoLog => [
            "Open Auto-Backup Log",
            "Mở nhật ký tự động",
            "打开自动备份日志",
            "自動バックアップログを開く",
            "자동 백업 로그 열기",
            "Abrir registro auto",
            "Ouvrir journal auto",
            "Auto-Protokoll öffnen",
        ],
        ModeLabelInc => [
            "Incremental Sync",
            "Đồng bộ tăng dần",
            "增量同步",
            "増分同期",
            "증분 동기화",
            "Sinc. incremental",
            "Synchro incrémentielle",
            "Inkrementell",
        ],
        ModeLabelEncInc => [
            "Encrypted Sync",
            "Đồng bộ mã hóa",
            "加密同步",
            "暗号化同期",
            "암호화 동기화",
            "Sinc. cifrada",
            "Synchro chiffrée",
            "Verschl. Synchro",
        ],
        ModeLabelEncSnap => [
            "Encrypted Snapshot",
            "Ảnh chụp mã hóa",
            "加密快照",
            "暗号化スナップショット",
            "암호화 스냅샷",
            "Copia cifrada",
            "Instantané chiffré",
            "Verschl. Schnappschuss",
        ],
        ModeLabelSnap => [
            "Snapshot",
            "Ảnh chụp",
            "快照",
            "スナップショット",
            "스냅샷",
            "Instantánea",
            "Instantané",
            "Schnappschuss",
        ],
        ModeDescEncInc => [
            "Incremental Sync + AES-256 Encryption",
            "Đồng bộ tăng dần + Mã hóa AES-256",
            "增量同步 + AES-256 加密",
            "増分同期 + AES-256 暗号化",
            "증분 동기화 + AES-256 암호화",
            "Sincronización incremental + cifrado AES-256",
            "Synchro incrémentielle + chiffrement AES-256",
            "Inkrementelle Synchro + AES-256-Verschlüsselung",
        ],
        ModeDescInc => [
            "Incremental Sync (skip unchanged files)",
            "Đồng bộ tăng dần (bỏ qua tệp không đổi)",
            "增量同步 (跳过未修改文件)",
            "増分同期 (未変更ファイルをスキップ)",
            "증분 동기화 (변경 없는 파일 건너뛰기)",
            "Sincronización incremental (omite sin cambios)",
            "Synchro incrémentielle (ignore inchangés)",
            "Inkrementelle Synchro (Unveränderte überspringen)",
        ],
        ModeDescEncSnap => [
            "Snapshot + AES-256 Encryption",
            "Ảnh chụp + Mã hóa AES-256",
            "快照 + AES-256 加密",
            "スナップショット + AES-256 暗号化",
            "스냅샷 + AES-256 암호화",
            "Instantánea + cifrado AES-256",
            "Instantané + chiffrement AES-256",
            "Schnappschuss + AES-256-Verschlüsselung",
        ],
        ModeDescSnap => [
            "Timestamped Snapshot",
            "Ảnh chụp theo thời gian",
            "时间戳快照",
            "日時スナップショット",
            "타임스탬프 스냅샷",
            "Instantánea con fecha",
            "Instantané horodaté",
            "Zeitstempel-Schnappschuss",
        ],
        SummaryModeInc => [
            "Incremental",
            "Tăng dần",
            "增量",
            "増分",
            "증분",
            "Incremental",
            "Incrémentiel",
            "Inkrementell",
        ],
        SummaryModeSnap => [
            "Snapshot",
            "Ảnh chụp",
            "快照",
            "スナップショット",
            "스냅샷",
            "Instantánea",
            "Instantané",
            "Schnappschuss",
        ],
        DlgCheckAll => [
            "Check All",
            "Chọn tất cả",
            "全选",
            "すべて選択",
            "모두 선택",
            "Marcar todo",
            "Tout cocher",
            "Alle wählen",
        ],
        DlgUncheckAll => [
            "Uncheck All",
            "Bỏ chọn hết",
            "取消全选",
            "すべて解除",
            "모두 해제",
            "Desmarcar",
            "Tout décocher",
            "Keine wählen",
        ],
        DlgAddFolder => [
            "Add Folder...",
            "Thêm thư mục...",
            "添加文件夹...",
            "フォルダ追加...",
            "폴더 추가...",
            "Añadir carpeta...",
            "Ajouter dossier...",
            "Ordner hinzufügen...",
        ],
        DlgAddFile => [
            "Add File...",
            "Thêm tệp...",
            "添加文件...",
            "ファイル追加...",
            "파일 추가...",
            "Añadir archivo...",
            "Ajouter fichier...",
            "Datei hinzufügen...",
        ],
        DlgOk => ["OK", "OK", "确定", "OK", "확인", "Aceptar", "OK", "OK"],
        DlgCancel => [
            "Cancel",
            "Hủy",
            "取消",
            "キャンセル",
            "취소",
            "Cancelar",
            "Annuler",
            "Abbrechen",
        ],
        DlgSelectAddFolder => [
            "Select Folder to Add to Backup",
            "Chọn thư mục để thêm vào sao lưu",
            "选择要添加到备份的文件夹",
            "バックアップに追加するフォルダを選択",
            "백업에 추가할 폴더 선택",
            "Seleccionar carpeta para añadir al respaldo",
            "Sélectionner le dossier à sauvegarder",
            "Ordner zur Sicherung hinzufügen",
        ],
        DlgSelectAddFile => [
            "Select File to Add to Backup",
            "Chọn tệp để thêm vào sao lưu",
            "选择要添加到备份的文件",
            "バックアップに追加するファイルを選択",
            "백업에 추가할 파일 선택",
            "Seleccionar archivo para añadir al respaldo",
            "Sélectionner le fichier à sauvegarder",
            "Datei zur Sicherung hinzufügen",
        ],
        FileFilterAll => [
            "All Files (*.*)",
            "Tất cả tệp (*.*)",
            "所有文件 (*.*)",
            "すべてのファイル (*.*)",
            "모든 파일 (*.*)",
            "Todos los archivos (*.*)",
            "Tous les fichiers (*.*)",
            "Alle Dateien (*.*)",
        ],
        PromptConfirmPw => [
            "Confirm password:",
            "Xác nhận mật khẩu:",
            "确认密码:",
            "パスワード確認:",
            "암호 확인:",
            "Confirmar contraseña:",
            "Confirmer le mot de passe :",
            "Passwort bestätigen:",
        ],
        TitlePwRequired => [
            "Password Required",
            "Yêu cầu mật khẩu",
            "需要密码",
            "パスワードが必要です",
            "암호 필요",
            "Contraseña requerida",
            "Mot de passe requis",
            "Passwort erforderlich",
        ],
        MsgEnterPw => [
            "Please enter a password.",
            "Vui lòng nhập mật khẩu.",
            "请输入密码。",
            "パスワードを入力してください。",
            "암호를 입력해 주세요.",
            "Por favor, introduce una contraseña.",
            "Veuillez saisir un mot de passe.",
            "Bitte geben Sie ein Passwort ein.",
        ],
        TitlePwMismatch => [
            "Password Mismatch",
            "Mật khẩu không khớp",
            "密码不匹配",
            "パスワードが一致しません",
            "암호 불일치",
            "Las contraseñas no coinciden",
            "Mots de passe différents",
            "Passwörter stimmen nicht überein",
        ],
        MsgPwMismatch => [
            "Passwords do not match. Please re-enter.",
            "Hai mật khẩu không khớp. Vui lòng nhập lại.",
            "两次输入的密码不一致，请重新输入。",
            "パスワードが一致しません。再入力してください。",
            "암호가 일치하지 않습니다. 다시 입력해 주세요.",
            "Las contraseñas no coinciden. Vuelve a escribirlas.",
            "Les mots de passe ne correspondent pas. Veuillez réessayer.",
            "Die Passwörter stimmen nicht überein. Bitte erneut eingeben.",
        ],
        ScanningAppData => [
            "Scanning AppData folders...",
            "Đang quét các thư mục AppData...",
            "正在扫描 AppData 文件夹...",
            "AppData フォルダをスキャン中...",
            "AppData 폴더 스캔 중...",
            "Escaneando carpetas AppData...",
            "Analyse des dossiers AppData...",
            "Scanne AppData-Ordner...",
        ],
        TitleAppDataPicker => [
            "Pick AppData Folders to Back Up (caches auto-excluded)",
            "Chọn thư mục AppData cần sao lưu (tự bỏ qua cache)",
            "选择要备份的 AppData 文件夹 (自动排除缓存)",
            "バックアップする AppData フォルダを選択 (キャッシュ自動除外)",
            "백업할 AppData 폴더 선택 (캐시 자동 제외)",
            "Elegir carpetas AppData a respaldar (cachés excluidas)",
            "Choisir les dossiers AppData à sauvegarder (caches exclus)",
            "AppData-Ordner zum Sichern wählen (Caches ausgeschlossen)",
        ],
        ColAppDataFolder => [
            "AppData Folder",
            "Thư mục AppData",
            "AppData 文件夹",
            "AppData フォルダ",
            "AppData 폴더",
            "Carpeta AppData",
            "Dossier AppData",
            "AppData-Ordner",
        ],
        ColDetectedSize => [
            "Detected Size",
            "Dung lượng",
            "检测大小",
            "検出サイズ",
            "감지된 크기",
            "Tamaño detectado",
            "Taille détectée",
            "Erkannte Größe",
        ],
        TitleCustomPicker => [
            "Custom C:\\ Folders or Files to Back Up",
            "Thư mục hoặc tệp C:\\ tùy chỉnh cần sao lưu",
            "自定义要备份的 C:\\ 文件夹或文件",
            "バックアップするカスタム C:\\ フォルダ / ファイル",
            "백업할 사용자 지정 C:\\ 폴더 또는 파일",
            "Carpetas o archivos C:\\ personalizados",
            "Dossiers ou fichiers C:\\ personnalisés",
            "Benutzerdefinierte C:\\-Ordner oder Dateien",
        ],
        ColSourcePath => [
            "Source Path",
            "Đường dẫn nguồn",
            "源路径",
            "ソースパス",
            "원본 경로",
            "Ruta de origen",
            "Chemin source",
            "Quellpfad",
        ],
        ColSize => [
            "Size",
            "Kích thước",
            "大小",
            "サイズ",
            "크기",
            "Tamaño",
            "Taille",
            "Größe",
        ],
        TitlePackagesPicker => [
            "Select Backed-up Apps to Reinstall (Winget / Scoop / Chocolatey)",
            "Chọn ứng dụng đã sao lưu để cài lại (Winget / Scoop / Chocolatey)",
            "选择要重新安装的已备份应用 (Winget / Scoop / Chocolatey)",
            "再インストールするアプリを選択 (Winget / Scoop / Chocolatey)",
            "다시 설치할 백업 앱 선택 (Winget / Scoop / Chocolatey)",
            "Seleccionar apps para reinstalar (Winget / Scoop / Chocolatey)",
            "Sélectionner les apps à réinstaller (Winget / Scoop / Chocolatey)",
            "Apps zur Neuinstallation wählen (Winget / Scoop / Chocolatey)",
        ],
        ColPackage => [
            "Package",
            "Gói ứng dụng",
            "软件包",
            "パッケージ",
            "패키지",
            "Paquete",
            "Paquet",
            "Paket",
        ],
        ColVersion => [
            "Version",
            "Phiên bản",
            "版本",
            "バージョン",
            "버전",
            "Versión",
            "Version",
            "Version",
        ],
        VerLatest => [
            "latest",
            "mới nhất",
            "最新",
            "最新",
            "최신",
            "última",
            "dernière",
            "aktuell",
        ],
        CtxCheck => [
            "Check",
            "Chọn",
            "勾选",
            "選択",
            "선택",
            "Marcar",
            "Cocher",
            "Auswählen",
        ],
        CtxUncheck => [
            "Uncheck",
            "Bỏ chọn",
            "取消勾选",
            "選択解除",
            "선택 해제",
            "Desmarcar",
            "Décocher",
            "Abwählen",
        ],
        CtxCollapse => [
            "Collapse Sub-Items",
            "Thu gọn mục con",
            "折叠子项",
            "サブ項目を折りたたむ",
            "하위 항목 접기",
            "Contraer subelementos",
            "Replier les sous-éléments",
            "Unterelemente zuklappen",
        ],
        CtxExpand => [
            "Expand Sub-Items Tree",
            "Mở rộng cây mục con",
            "展开子项树",
            "サブ項目ツリーを展開",
            "하위 항목 트리 펼치기",
            "Expandir árbol de subelementos",
            "Déplier l'arborescence",
            "Unterelement-Baum aufklappen",
        ],
        CtxBackupOne => [
            "Back Up Only This Item Now...",
            "Chỉ sao lưu mục này ngay...",
            "仅立即备份此项...",
            "この項目のみ今すぐバックアップ...",
            "이 항목만 지금 백업...",
            "Respaldar solo este elemento ahora...",
            "Sauvegarder uniquement cet élément...",
            "Nur dieses Element jetzt sichern...",
        ],
        CtxOpenSource => [
            "Open Source Folder on C:",
            "Mở thư mục nguồn trên C:",
            "在 C 盘打开源文件夹",
            "C: のソースフォルダを開く",
            "C:에서 원본 폴더 열기",
            "Abrir carpeta de origen en C:",
            "Ouvrir le dossier source sur C:",
            "Quellordner auf C: öffnen",
        ],
        CtxRestoreOne => [
            "Restore Only This Item Now...",
            "Chỉ khôi phục mục này ngay...",
            "仅立即恢复此项...",
            "この項目のみ今すぐ復元...",
            "이 항목만 지금 복원...",
            "Restaurar solo este elemento ahora...",
            "Restaurer uniquement cet élément...",
            "Nur dieses Element jetzt wiederherstellen...",
        ],
        CtxOpenBackupSub => [
            "Open Backup Subfolder",
            "Mở thư mục con trong bản sao lưu",
            "打开备份子文件夹",
            "バックアップサブフォルダを開く",
            "백업 하위 폴더 열기",
            "Abrir subcarpeta de respaldo",
            "Ouvrir le sous-dossier de sauvegarde",
            "Sicherungs-Unterordner öffnen",
        ],
        CtxOpenTarget => [
            "Open Target Location on C:",
            "Mở vị trí đích trên C:",
            "在 C 盘打开目标位置",
            "C: の復元先を開く",
            "C:에서 대상 위치 열기",
            "Abrir ubicación de destino en C:",
            "Ouvrir l'emplacement cible sur C:",
            "Zielspeicherort auf C: öffnen",
        ],
        CtxEditCustomPath => [
            "Edit Custom Restore Path...",
            "Sửa đường dẫn khôi phục...",
            "编辑自定义恢复路径...",
            "カスタム復元パスを編集...",
            "사용자 지정 복원 경로 편집...",
            "Editar ruta de restauración...",
            "Modifier le chemin de restauration...",
            "Zielpfad bearbeiten...",
        ],
        CtxDeleteFromSnap => [
            "Delete Item from Snapshot...",
            "Xóa mục khỏi bản sao lưu...",
            "从快照中删除此项...",
            "スナップショットから項目を削除...",
            "스냅샷에서 항목 삭제...",
            "Eliminar elemento de la copia...",
            "Supprimer l'élément de l'instantané...",
            "Element aus Schnappschuss löschen...",
        ],
        TitleTreeView => [
            "Tree View",
            "Dạng cây",
            "树形视图",
            "ツリー表示",
            "트리 보기",
            "Vista de árbol",
            "Arborescence",
            "Baumansicht",
        ],
        MsgRestoreTreeNoExpand => [
            "No expandable sub-items in this snapshot (or snapshot is encrypted).",
            "Không có mục con nào để mở rộng trong bản sao lưu này (hoặc bản sao lưu đang mã hóa).",
            "此快照中没有可展开的子项（或快照已加密）。",
            "このスナップショットには展開できるサブ項目がありません（または暗号化されています）。",
            "이 스냅샷에는 펼칠 하위 항목이 없습니다(또는 스냅샷이 암호화됨).",
            "No hay subelementos expandibles en esta copia (o está cifrada).",
            "Aucun sous-élément dépliable dans cet instantané (ou il est chiffré).",
            "Keine aufklappbaren Unterelemente in diesem Schnappschuss (oder verschlüsselt).",
        ],
        MsgChooseValidFolder => [
            "Please choose a valid backup folder.",
            "Vui lòng chọn thư mục sao lưu hợp lệ.",
            "请选择有效的备份文件夹。",
            "有効なバックアップフォルダを選択してください。",
            "올바른 백업 폴더를 선택해 주세요.",
            "Por favor, elige una carpeta de respaldo válida.",
            "Veuillez choisir un dossier de sauvegarde valide.",
            "Bitte wählen Sie einen gültigen Sicherungsordner.",
        ],
        TitleSetProtectPw => [
            "Set Backup Protection Password",
            "Đặt mật khẩu bảo vệ sao lưu",
            "设置备份保护密码",
            "バックアップ保護パスワードを設定",
            "백업 보호 암호 설정",
            "Fijar contraseña de protección",
            "Définir le mot de passe de protection",
            "Sicherungspasswort festlegen",
        ],
        PromptSetProtectPw => [
            "Enter a password to compress & AES-256 encrypt this backup:",
            "Nhập mật khẩu để nén & mã hóa AES-256 bản sao lưu này:",
            "输入密码以压缩并使用 AES-256 加密此备份:",
            "このバックアップを圧縮・AES-256 暗号化するパスワードを入力:",
            "이 백업을 압축 및 AES-256 암호화할 암호를 입력하세요:",
            "Introduce una contraseña para comprimir y cifrar (AES-256):",
            "Saisissez un mot de passe pour compresser et chiffrer (AES-256) :",
            "Passwort zum Komprimieren und AES-256-Verschlüsseln eingeben:",
        ],
        TitleSetPw => [
            "Set Backup Password",
            "Đặt mật khẩu sao lưu",
            "设置备份密码",
            "バックアップパスワード設定",
            "백업 암호 설정",
            "Fijar contraseña de respaldo",
            "Définir le mot de passe",
            "Sicherungspasswort festlegen",
        ],
        PromptSetPw => [
            "Enter a password to compress & AES-256 encrypt backups:",
            "Nhập mật khẩu để nén & mã hóa AES-256 các bản sao lưu:",
            "输入密码以压缩并使用 AES-256 加密备份:",
            "バックアップを圧縮・AES-256 暗号化するパスワードを入力:",
            "백업을 압축 및 AES-256 암호화할 암호를 입력하세요:",
            "Introduce una contraseña para comprimir y cifrar respaldos:",
            "Saisissez un mot de passe pour compresser et chiffrer les sauvegardes :",
            "Passwort für komprimierte AES-256-Sicherungen eingeben:",
        ],
        TitleConfirmBackup => [
            "Confirm Backup",
            "Xác nhận sao lưu",
            "确认备份",
            "バックアップの確認",
            "백업 확인",
            "Confirmar respaldo",
            "Confirmer la sauvegarde",
            "Sicherung bestätigen",
        ],
        TitleUnlockSnap => [
            "Unlock Encrypted Snapshot",
            "Mở khóa bản sao lưu mã hóa",
            "解锁加密快照",
            "暗号化スナップショットのロック解除",
            "암호화된 스냅샷 잠금 해제",
            "Desbloquear copia cifrada",
            "Déverrouiller l'instantané chiffré",
            "Verschlüsselten Schnappschuss entsperren",
        ],
        TitleConfirmRestore => [
            "Confirm Restore to Drive C:",
            "Xác nhận khôi phục về ổ C:",
            "确认恢复到 C 盘",
            "C: ドライブへの復元確認",
            "C: 드라이브로 복원 확인",
            "Confirmar restauración en C:",
            "Confirmer la restauration sur C:",
            "Wiederherstellung auf C: bestätigen",
        ],
        TitleOpenSource => [
            "Open Source Folder",
            "Mở thư mục nguồn",
            "打开源文件夹",
            "ソースフォルダを開く",
            "원본 폴더 열기",
            "Abrir carpeta de origen",
            "Ouvrir le dossier source",
            "Quellordner öffnen",
        ],
        MsgNoLocalFolder => [
            "This item has no local folder or does not exist on C:.",
            "Mục này không có thư mục cục bộ hoặc không tồn tại trên C:.",
            "此项没有本地文件夹或 C 盘上不存在该路径。",
            "この項目にはローカルフォルダがないか、C: 上に存在しません。",
            "이 항목에는 로컬 폴더가 없거나 C:에 존재하지 않습니다.",
            "Este elemento no tiene carpeta local o no existe en C:.",
            "Cet élément n'a pas de dossier local ou n'existe pas sur C:.",
            "Dieses Element hat keinen lokalen Ordner oder existiert nicht auf C:.",
        ],
        TitleOpenTarget => [
            "Open Target Location",
            "Mở vị trí đích",
            "打开目标位置",
            "復元先を開く",
            "대상 위치 열기",
            "Abrir ubicación de destino",
            "Ouvrir l'emplacement cible",
            "Zielspeicherort öffnen",
        ],
        MsgTargetNotExist => [
            "Target directory does not exist on C: yet.",
            "Thư mục đích chưa tồn tại trên C:.",
            "C 盘上尚不存在目标目录。",
            "復元先ディレクトリはまだ C: に存在しません。",
            "대상 디렉터리가 아직 C:에 없습니다.",
            "El directorio de destino aún no existe en C:.",
            "Le répertoire cible n'existe pas encore sur C:.",
            "Das Zielverzeichnis existiert noch nicht auf C:.",
        ],
        TitleEditTargetPath => [
            "Edit Restore Target Path",
            "Sửa đường dẫn khôi phục",
            "编辑恢复目标路径",
            "復元先パスを編集",
            "복원 대상 경로 편집",
            "Editar ruta de destino",
            "Modifier le chemin cible",
            "Zielpfad bearbeiten",
        ],
        TitleUpdateFailed => [
            "Update Failed",
            "Cập nhật thất bại",
            "更新失败",
            "更新失敗",
            "업데이트 실패",
            "Error al actualizar",
            "Échec de la mise à jour",
            "Aktualisierung fehlgeschlagen",
        ],
        TitleDeleteFromSnap => [
            "Delete Item from Snapshot",
            "Xóa mục khỏi bản sao lưu",
            "从快照删除项目",
            "スナップショットから項目を削除",
            "스냅샷에서 항목 삭제",
            "Eliminar elemento de la copia",
            "Supprimer l'élément de l'instantané",
            "Element aus Schnappschuss löschen",
        ],
        TitleDeleteFailed => [
            "Delete Failed",
            "Xóa thất bại",
            "删除失败",
            "削除失敗",
            "삭제 실패",
            "Error al eliminar",
            "Échec de la suppression",
            "Löschen fehlgeschlagen",
        ],
        TitleEncryptSnap => [
            "Encrypt Snapshot (AES-256-GCM)",
            "Mã hóa bản sao lưu (AES-256-GCM)",
            "加密快照 (AES-256-GCM)",
            "スナップショットの暗号化 (AES-256-GCM)",
            "스냅샷 암호화 (AES-256-GCM)",
            "Cifrar copia (AES-256-GCM)",
            "Chiffrer l'instantané (AES-256-GCM)",
            "Schnappschuss verschlüsseln (AES-256-GCM)",
        ],
        TitleDecryptSnap => [
            "Unlock / Decrypt Snapshot",
            "Mở khóa / Giải mã bản sao lưu",
            "解锁 / 解密快照",
            "スナップショットを復号",
            "스냅샷 잠금 해제 / 복호화",
            "Desbloquear / Descifrar copia",
            "Déverrouiller / Déchiffrer l'instantané",
            "Schnappschuss entschlüsseln",
        ],
        TitleDeleteSnap => [
            "Delete Snapshot",
            "Xóa bản sao lưu",
            "删除快照",
            "スナップショットを削除",
            "스냅샷 삭제",
            "Eliminar copia",
            "Supprimer l'instantané",
            "Schnappschuss löschen",
        ],
        TitleInvalidTime => [
            "Invalid Time",
            "Giờ không hợp lệ",
            "时间无效",
            "無効な時刻",
            "잘못된 시간",
            "Hora no válida",
            "Heure invalide",
            "Ungültige Zeit",
        ],
        TitleSaveCfgFailed => [
            "Save Config Failed",
            "Lưu cấu hình thất bại",
            "保存配置失败",
            "設定の保存に失敗",
            "설정 저장 실패",
            "Error al guardar config.",
            "Échec de sauvegarde config.",
            "Konfiguration speichern fehlgeschlagen",
        ],
        TitleAutoScheduled => [
            "Auto-Backup Scheduled",
            "Đã lên lịch sao lưu tự động",
            "自动备份已计划",
            "自動バックアップを設定しました",
            "자동 백업 예약됨",
            "Respaldo automático programado",
            "Sauvegarde auto planifiée",
            "Auto-Sicherung geplant",
        ],
        TitleSchedError => [
            "Scheduler Error",
            "Lỗi trình lập lịch",
            "计划程序错误",
            "スケジューラエラー",
            "스케줄러 오류",
            "Error del programador",
            "Erreur du planificateur",
            "Aufgabenplanungsfehler",
        ],
        TitleAutoComplete => [
            "Auto-Backup Complete",
            "Sao lưu tự động hoàn tất",
            "自动备份完成",
            "自動バックアップ完了",
            "자동 백업 완료",
            "Respaldo automático completo",
            "Sauvegarde auto terminée",
            "Auto-Sicherung abgeschlossen",
        ],
        TitleAutoFailed => [
            "Auto-Backup Failed",
            "Sao lưu tự động thất bại",
            "自动备份失败",
            "自動バックアップ失敗",
            "자동 백업 실패",
            "Error en respaldo automático",
            "Échec sauvegarde auto",
            "Auto-Sicherung fehlgeschlagen",
        ],
        LogAutoStarting => [
            "=== Running Auto-Backup Now ===",
            "=== Đang chạy sao lưu tự động ngay ===",
            "=== 正在立即运行自动备份 ===",
            "=== 自動バックアップを今すぐ実行中 ===",
            "=== 지금 자동 백업 실행 중 ===",
            "=== Ejecutando respaldo automático ahora ===",
            "=== Exécution de la sauvegarde auto ===",
            "=== Auto-Sicherung wird jetzt gestartet ===",
        ],
        LogAutoRemoved => [
            "[OK] Auto-backup scheduled task removed.",
            "[OK] Đã gỡ bỏ tác vụ sao lưu tự động theo lịch.",
            "[OK] 已移除自动备份计划任务。",
            "[OK] 自動バックアップのスケジュールタスクを削除しました。",
            "[OK] 자동 백업 예약 작업이 제거되었습니다.",
            "[OK] Tarea programada de respaldo eliminada.",
            "[OK] Tâche planifiée de sauvegarde supprimée.",
            "[OK] Geplante Auto-Sicherungsaufgabe entfernt.",
        ],
        TitleAutoLog => [
            "Auto-Backup Log",
            "Nhật ký sao lưu tự động",
            "自动备份日志",
            "自動バックアップログ",
            "자동 백업 로그",
            "Registro de respaldo automático",
            "Journal de sauvegarde auto",
            "Auto-Sicherungsprotokoll",
        ],
        MsgAutoLogMissing => [
            "No AutoBackup.log found yet. Run an auto-backup first.",
            "Chưa có tệp AutoBackup.log. Hãy chạy sao lưu tự động trước.",
            "尚未找到 AutoBackup.log。请先运行一次自动备份。",
            "AutoBackup.log がまだありません。先に自動バックアップを実行してください。",
            "아직 AutoBackup.log가 없습니다. 먼저 자동 백업을 실행하세요.",
            "Aún no existe AutoBackup.log. Ejecuta primero un respaldo automático.",
            "Aucun AutoBackup.log trouvé. Lancez d'abord une sauvegarde auto.",
            "Noch keine AutoBackup.log gefunden. Führen Sie zuerst eine Auto-Sicherung aus.",
        ],
        LockedTag => [
            "[LOCKED] ",
            "[ĐÃ KHÓA] ",
            "[已锁定] ",
            "[ロック] ",
            "[잠금] ",
            "[BLOQUEADO] ",
            "[VERROUILLÉ] ",
            "[GESPERRT] ",
        ],
        RefOnly => [
            "reference only",
            "chỉ tham khảo",
            "仅供参考",
            "参照のみ",
            "참조 전용",
            "solo referencia",
            "référence seule",
            "nur Referenz",
        ],
        NeedsAdmin => [
            "Needs Administrator",
            "Cần quyền Admin",
            "需要管理员权限",
            "管理者権限が必要",
            "관리자 권한 필요",
            "Requiere Administrador",
            "Admin requis",
            "Admin erforderlich",
        ],
        CatAppData => [
            "AppData",
            "AppData",
            "应用数据",
            "AppData",
            "AppData",
            "AppData",
            "AppData",
            "AppData",
        ],
        CatCustom => [
            "Custom",
            "Tùy chỉnh",
            "自定义",
            "カスタム",
            "사용자 지정",
            "Personalizado",
            "Personnalisé",
            "Benutzerdef.",
        ],
        ActionCopyAppDataRoaming => [
            "copy to AppData\\Roaming",
            "chép vào AppData\\Roaming",
            "复制到 AppData\\Roaming",
            "AppData\\Roaming へコピー",
            "AppData\\Roaming으로 복사",
            "copiar a AppData\\Roaming",
            "copier vers AppData\\Roaming",
            "nach AppData\\Roaming kopieren",
        ],
        ActionCopyAppDataLocal => [
            "copy to AppData\\Local",
            "chép vào AppData\\Local",
            "复制到 AppData\\Local",
            "AppData\\Local へコピー",
            "AppData\\Local로 복사",
            "copiar a AppData\\Local",
            "copier vers AppData\\Local",
            "nach AppData\\Local kopieren",
        ],
        ActionRestoreOrigPath => [
            "restore to original path",
            "khôi phục về đường dẫn gốc",
            "恢复到原始路径",
            "元のパスへ復元",
            "원래 경로로 복원",
            "restaurar a ruta original",
            "restaurer vers chemin d'origine",
            "an Originalpfad wiederherstellen",
        ],
        ErrSnapEncDelete => [
            "Snapshot is encrypted. Unlock/decrypt it first before deleting individual items.",
            "Bản sao lưu đang mã hóa. Hãy mở khóa/giải mã trước khi xóa từng mục.",
            "快照已加密。删除单个项目前请先解锁/解密。",
            "スナップショットが暗号化されています。個別項目を削除する前に復号してください。",
            "스냅샷이 암호화되어 있습니다. 개별 항목을 삭제하기 전에 먼저 잠금 해제/복호화하세요.",
            "La copia está cifrada. Desbloquéala primero antes de eliminar elementos.",
            "L'instantané est chiffré. Déchiffrez-le avant de supprimer des éléments.",
            "Schnappschuss ist verschlüsselt. Bitte zuerst entschlüsseln.",
        ],
        ErrEntryOutOfRange => [
            "Entry index out of range",
            "Chỉ mục mục vượt quá giới hạn",
            "条目索引超出范围",
            "項目のインデックスが範囲外です",
            "항목 인덱스가 범위를 벗어났습니다",
            "Índice de entrada fuera de rango",
            "Index d'entrée hors limites",
            "Eintragsindex außerhalb des Bereichs",
        ],
        ErrTargetEmpty => [
            "Target path cannot be empty",
            "Đường dẫn đích không được để trống",
            "目标路径不能为空",
            "復元先パスは空にできません",
            "대상 경로는 비워 둘 수 없습니다",
            "La ruta de destino no puede estar vacía",
            "Le chemin cible ne peut pas être vide",
            "Zielpfad darf nicht leer sein",
        ],
        ErrOnlyCustomEditable => [
            "Only Custom Path entries have an editable target path",
            "Chỉ các mục đường dẫn tùy chỉnh mới sửa được đường dẫn đích",
            "只有自定义路径条目可以编辑目标路径",
            "カスタムパス項目のみ復元先パスを編集できます",
            "사용자 지정 경로 항목만 대상 경로를 편집할 수 있습니다",
            "Solo las entradas personalizadas tienen ruta editable",
            "Seuls les chemins personnalisés sont modifiables",
            "Nur benutzerdefinierte Pfade sind bearbeitbar",
        ],
        ErrNoManifestDelete => [
            "Refusing to delete directory without backup_manifest.json",
            "Từ chối xóa thư mục không chứa backup_manifest.json",
            "拒绝删除不含 backup_manifest.json 的目录",
            "backup_manifest.json がないディレクトリは削除できません",
            "backup_manifest.json이 없는 디렉터리는 삭제할 수 없습니다",
            "No se puede eliminar una carpeta sin backup_manifest.json",
            "Refus de supprimer un dossier sans backup_manifest.json",
            "Verweigere Löschen ohne backup_manifest.json",
        ],
        BadgeNotFound => [
            "not found",
            "không thấy",
            "未找到",
            "未検出",
            "없음",
            "no hallado",
            "introuvable",
            "nicht gef.",
        ],
        BadgeEmpty => [
            "empty",
            "trống",
            "空",
            "空",
            "비어 있음",
            "vacío",
            "vide",
            "leer",
        ],
        BadgeFound => [
            "found",
            "đã thấy",
            "已找到",
            "検出",
            "발견됨",
            "encontrado",
            "trouvé",
            "gefunden",
        ],
        BadgeReady => [
            "ready",
            "sẵn sàng",
            "就绪",
            "準備完了",
            "준비됨",
            "listo",
            "prêt",
            "bereit",
        ],
        BadgeNone => [
            "none",
            "không có",
            "无",
            "なし",
            "없음",
            "ninguno",
            "aucun",
            "keine",
        ],
        BadgeNoneWifi => [
            "none / no WiFi",
            "không có WiFi",
            "无 / 无 WiFi",
            "なし / WiFi なし",
            "없음 / WiFi 없음",
            "sin WiFi",
            "aucun / pas de WiFi",
            "kein WLAN",
        ],
        TraceAppDataSkip => [
            "app data · skip trace",
            "dữ liệu app · bỏ qua dò sâu",
            "应用数据 · 跳过深层扫描",
            "アプリデータ · 走査スキップ",
            "앱 데이터 · 추적 건너뜀",
            "datos app · omitir subárbol",
            "données app · ignorer sous-arbre",
            "App-Daten · nicht vertiefen",
        ],
        TraceOneDataType => [
            "1 data type",
            "1 loại dữ liệu",
            "单一数据类型",
            "単一データ型",
            "단일 데이터 유형",
            "1 tipo de datos",
            "1 type de données",
            "1 Datentyp",
        ],
        TraceOneDataTypeSkip => [
            "1 data type · skip trace",
            "1 loại dữ liệu · bỏ qua dò sâu",
            "单一数据类型 · 跳过深层扫描",
            "単一データ型 · 走査スキップ",
            "단일 데이터 유형 · 추적 건너뜀",
            "1 tipo · omitir subárbol",
            "1 type · ignorer sous-arbre",
            "1 Datentyp · nicht vertiefen",
        ],
        StatusAvailable => [
            "available",
            "có sẵn",
            "可用",
            "利用可能",
            "사용 가능",
            "disponible",
            "disponible",
            "verfügbar",
        ],
        StatusNotInstalled => [
            "not installed",
            "chưa cài đặt",
            "未安装",
            "未インストール",
            "설치되지 않음",
            "no instalado",
            "non installé",
            "nicht installiert",
        ],
        SubBookmarksLabel => [
            "Data: Bookmarks",
            "Dữ liệu: Dấu trang (Bookmarks)",
            "数据: 书签",
            "データ: ブックマーク",
            "데이터: 북마크",
            "Datos: Marcadores",
            "Données : Favoris",
            "Daten: Lesezeichen",
        ],
        SubBookmarksDesc => [
            "Bookmarks & .bak",
            "Bookmarks & .bak",
            "Bookmarks 与 .bak",
            "Bookmarks と .bak",
            "Bookmarks 및 .bak",
            "Marcadores y .bak",
            "Favoris et .bak",
            "Lesezeichen & .bak",
        ],
        SubPrefsLabel => [
            "Data: Preferences & Settings",
            "Dữ liệu: Tùy chọn & Cài đặt",
            "数据: 首选项与设置",
            "データ: 設定とプリファレンス",
            "데이터: 환경설정",
            "Datos: Preferencias y ajustes",
            "Données : Préférences et paramètres",
            "Daten: Einstellungen",
        ],
        SubPrefsDesc => [
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
            "Preferences, Secure Preferences",
        ],
        SubExtsLabel => [
            "Data: Extensions & Storage",
            "Dữ liệu: Tiện ích & Bộ nhớ mở rộng",
            "数据: 扩展程序与存储",
            "データ: 拡張機能とストレージ",
            "데이터: 확장 프로그램 및 저장소",
            "Datos: Extensiones y almacenamiento",
            "Données : Extensions et stockage",
            "Daten: Erweiterungen & Speicher",
        ],
        SubExtsDesc => [
            "Extensions & extension settings",
            "Tiện ích và cài đặt tiện ích",
            "扩展程序及扩展设置",
            "拡張機能と設定",
            "확장 프로그램 및 설정",
            "Extensiones y sus ajustes",
            "Extensions et paramètres",
            "Erweiterungen & Einstellungen",
        ],
        SubMiscLabel => [
            "Data: Shortcuts, Favicons & Web Data",
            "Dữ liệu: Lối tắt, Biểu tượng & Web Data",
            "数据: 快捷方式、图标与网页数据",
            "データ: ショートカット・アイコン・Web Data",
            "데이터: 바로가기, 파비콘 및 웹 데이터",
            "Datos: Accesos, iconos y Web Data",
            "Données : Raccourcis, icônes et Web Data",
            "Daten: Verknüpfungen, Favicons & Web Data",
        ],
        SubMiscDesc => [
            "Site icons & autofill DB",
            "Biểu tượng trang & tự động điền",
            "站点图标与自动填充数据库",
            "サイトアイコンと自動入力 DB",
            "사이트 아이콘 및 자동 완성 DB",
            "Iconos de sitios y autocompletado",
            "Icônes de sites et saisie auto",
            "Website-Icons & Autofill-DB",
        ],
        SteamConfigLabel => [
            "config (Steam settings)",
            "config (Cài đặt Steam)",
            "config (Steam 设置)",
            "config (Steam 設定)",
            "config (Steam 설정)",
            "config (Ajustes de Steam)",
            "config (Paramètres Steam)",
            "config (Steam-Einstellungen)",
        ],
        SteamUserdataLabel => [
            "userdata (Local saves & screenshots)",
            "userdata (Save game & ảnh chụp)",
            "userdata (本地存档与截图)",
            "userdata (ローカルセーブとスクショ)",
            "userdata (로컬 저장 및 스크린샷)",
            "userdata (Partidas y capturas)",
            "userdata (Sauvegardes et captures)",
            "userdata (Spielstände & Screenshots)",
        ],
        SteamGamesListLabel => [
            "InstalledSteamGames.txt (Reference list)",
            "InstalledSteamGames.txt (Danh sách tham khảo)",
            "InstalledSteamGames.txt (参考列表)",
            "InstalledSteamGames.txt (参照リスト)",
            "InstalledSteamGames.txt (참조 목록)",
            "InstalledSteamGames.txt (Lista de ref.)",
            "InstalledSteamGames.txt (Liste réf.)",
            "InstalledSteamGames.txt (Referenzliste)",
        ],
        SteamGamesManifests => [
            "game manifests",
            "manifest trò chơi",
            "游戏清单",
            "ゲームマニフェスト",
            "게임 매니페스트",
            "manifiestos de juegos",
            "manifestes de jeux",
            "Spiel-Manifeste",
        ],
        AppsRegLabel => [
            "Installed Apps List (CSV + TXT)",
            "Danh sách ứng dụng đã cài (CSV + TXT)",
            "已安装应用列表 (CSV + TXT)",
            "インストール済みアプリ一覧 (CSV + TXT)",
            "설치된 앱 목록 (CSV + TXT)",
            "Lista de apps instaladas (CSV + TXT)",
            "Liste des apps installées (CSV + TXT)",
            "Installierte Apps (CSV + TXT)",
        ],
        AppsRegDesc => [
            "Windows Registry Uninstall",
            "Khóa Uninstall trong Registry",
            "Windows 注册表卸载列表",
            "Windows レジストリ Uninstall",
            "Windows 레지스트리 제거 목록",
            "Registro Uninstall de Windows",
            "Registre Uninstall Windows",
            "Windows-Registrierung Uninstall",
        ],
        AppsWingetLabel => [
            "Winget Packages (WingetApps.json)",
            "Gói Winget (WingetApps.json)",
            "Winget 软件包 (WingetApps.json)",
            "Winget パッケージ (WingetApps.json)",
            "Winget 패키지 (WingetApps.json)",
            "Paquetes Winget (WingetApps.json)",
            "Paquets Winget (WingetApps.json)",
            "Winget-Pakete (WingetApps.json)",
        ],
        AppsScoopLabel => [
            "Scoop Packages (ScoopApps.json)",
            "Gói Scoop (ScoopApps.json)",
            "Scoop 软件包 (ScoopApps.json)",
            "Scoop パッケージ (ScoopApps.json)",
            "Scoop 패키지 (ScoopApps.json)",
            "Paquetes Scoop (ScoopApps.json)",
            "Paquets Scoop (ScoopApps.json)",
            "Scoop-Pakete (ScoopApps.json)",
        ],
        AppsChocoLabel => [
            "Chocolatey Packages (ChocoApps.json)",
            "Gói Chocolatey (ChocoApps.json)",
            "Chocolatey 软件包 (ChocoApps.json)",
            "Chocolatey パッケージ (ChocoApps.json)",
            "Chocolatey 패키지 (ChocoApps.json)",
            "Paquetes Chocolatey (ChocoApps.json)",
            "Paquets Chocolatey (ChocoApps.json)",
            "Chocolatey-Pakete (ChocoApps.json)",
        ],
        RegHkcuRun => [
            "HKCU Startup Apps (Run)",
            "Ứng dụng khởi động HKCU (Run)",
            "HKCU 启动项 (Run)",
            "HKCU スタートアップ (Run)",
            "HKCU 시작 앱 (Run)",
            "Apps de inicio HKCU (Run)",
            "Apps démarrage HKCU (Run)",
            "HKCU-Autostart-Apps (Run)",
        ],
        RegHklmRun => [
            "HKLM Startup Apps (Run)",
            "Ứng dụng khởi động HKLM (Run)",
            "HKLM 启动项 (Run)",
            "HKLM スタートアップ (Run)",
            "HKLM 시작 앱 (Run)",
            "Apps de inicio HKLM (Run)",
            "Apps démarrage HKLM (Run)",
            "HKLM-Autostart-Apps (Run)",
        ],
        RegExplorer => [
            "File Explorer Settings",
            "Cài đặt File Explorer",
            "文件资源管理器设置",
            "エクスプローラー設定",
            "파일 탐색기 설정",
            "Ajustes del Explorador",
            "Paramètres Explorateur",
            "Explorer-Einstellungen",
        ],
        RegThemes => [
            "Dark/Light Theme & Colors",
            "Chủ đề Sáng/Tối & Màu sắc",
            "深浅主题与颜色",
            "ダーク/ライトテーマと色",
            "다크/라이트 테마 및 색상",
            "Tema claro/oscuro y colores",
            "Thème sombre/clair et couleurs",
            "Hell/Dunkel-Design & Farben",
        ],
        RegDesktop => [
            "Desktop & Mouse/Window Settings",
            "Cài đặt Màn hình, Chuột & Cửa sổ",
            "桌面及鼠标/窗口设置",
            "デスクトップ・マウス・ウィンドウ設定",
            "바탕 화면 및 마우스/창 설정",
            "Ajustes de escritorio y ratón",
            "Bureau, souris et fenêtres",
            "Desktop- & Maus-/Fenstereinstellungen",
        ],
        WifiProfileKey => [
            "WiFi profile + key",
            "Hồ sơ WiFi + mật khẩu",
            "WiFi 配置与密钥",
            "WiFi プロファイル + キー",
            "WiFi 프로필 + 키",
            "Perfil WiFi + clave",
            "Profil WiFi + clé",
            "WLAN-Profil + Schlüssel",
        ],
        CodeExtsLabel => [
            "extensions.txt (CLI extension list)",
            "extensions.txt (Danh sách tiện ích CLI)",
            "extensions.txt (CLI 扩展列表)",
            "extensions.txt (CLI 拡張機能一覧)",
            "extensions.txt (CLI 확장 목록)",
            "extensions.txt (Lista CLI de ext.)",
            "extensions.txt (Liste CLI d'ext.)",
            "extensions.txt (CLI-Erweiterungsliste)",
        ],
        CodeExtsDesc => [
            "reinstallable via CLI",
            "cài lại qua CLI",
            "可通过 CLI 重新安装",
            "CLI から再インストール可",
            "CLI로 다시 설치 가능",
            "reinstalable por CLI",
            "réinstallable via CLI",
            "per CLI neu installierbar",
        ],
        OutFirefoxNotFound => [
            "Firefox profile not found",
            "không tìm thấy hồ sơ Firefox",
            "未找到 Firefox 配置",
            "Firefox プロファイルが見つかりません",
            "Firefox 프로필을 찾을 수 없음",
            "perfil de Firefox no encontrado",
            "profil Firefox introuvable",
            "Firefox-Profil nicht gefunden",
        ],
        OutFirefoxBackedUp => [
            "Firefox profile backed up",
            "đã sao lưu hồ sơ Firefox",
            "已备份 Firefox 配置",
            "Firefox プロファイルをバックアップ",
            "Firefox 프로필 백업됨",
            "perfil de Firefox respaldado",
            "profil Firefox sauvegardé",
            "Firefox-Profil gesichert",
        ],
        OutBackupSrcMissing => [
            "backup source folder missing",
            "thiếu thư mục nguồn sao lưu",
            "备份源文件夹缺失",
            "バックアップ元フォルダがありません",
            "백업 원본 폴더가 없음",
            "falta carpeta de origen del respaldo",
            "dossier source de sauvegarde manquant",
            "Sicherungs-Quellordner fehlt",
        ],
        OutFirefoxRunning => [
            "firefox.exe is running -- close Firefox and retry this item",
            "firefox.exe đang chạy -- hãy đóng Firefox rồi thử lại mục này",
            "firefox.exe 正在运行 -- 请关闭 Firefox 后重试此项",
            "firefox.exe が実行中です -- Firefox を閉じて再試行してください",
            "firefox.exe가 실행 중입니다 -- Firefox를 닫고 다시 시도하세요",
            "firefox.exe está ejecutándose -- cierra Firefox y reintenta",
            "firefox.exe est en cours d'exécution -- fermez Firefox et réessayez",
            "firefox.exe läuft -- Firefox schließen und erneut versuchen",
        ],
        OutFirefoxRestored => [
            "Firefox profile restored",
            "đã khôi phục hồ sơ Firefox",
            "已恢复 Firefox 配置",
            "Firefox プロファイルを復元",
            "Firefox 프로필 복원됨",
            "perfil de Firefox restaurado",
            "profil Firefox restauré",
            "Firefox-Profil wiederhergestellt",
        ],
        OutBackupFolderMissing => [
            "backup folder missing",
            "thiếu thư mục sao lưu",
            "备份文件夹缺失",
            "バックアップフォルダがありません",
            "백업 폴더가 없음",
            "falta la carpeta de respaldo",
            "dossier de sauvegarde manquant",
            "Sicherungsordner fehlt",
        ],
        OutMissingTargetName => [
            "missing target_name in manifest",
            "thiếu target_name trong manifest",
            "清单中缺少 target_name",
            "マニフェストに target_name がありません",
            "매니페스트에 target_name이 없음",
            "falta target_name en el manifiesto",
            "target_name manquant dans le manifeste",
            "target_name fehlt im Manifest",
        ],
        OutMissingOrigPath => [
            "missing original_path in manifest",
            "thiếu original_path trong manifest",
            "清单中缺少 original_path",
            "マニフェストに original_path がありません",
            "매니페스트에 original_path가 없음",
            "falta original_path en el manifiesto",
            "original_path manquant dans le manifeste",
            "original_path fehlt im Manifest",
        ],
        OutUnexpectedBuiltin => [
            "unexpected BuiltIn kind",
            "loại BuiltIn không hợp lệ",
            "意外的 BuiltIn 类型",
            "予期しない BuiltIn 種別です",
            "예기치 않은 BuiltIn 유형",
            "tipo BuiltIn inesperado",
            "type BuiltIn inattendu",
            "unerwarteter BuiltIn-Typ",
        ],
        OutNothingToCopy => [
            "nothing found to copy",
            "không có gì để sao chép",
            "未找到可复制的内容",
            "コピー対象が見つかりません",
            "복사할 항목이 없음",
            "no se encontró nada para copiar",
            "rien à copier",
            "nichts zum Kopieren gefunden",
        ],
        VerbCopied => [
            "copied",
            "đã chép",
            "已复制",
            "コピー済み",
            "복사됨",
            "copiado",
            "copié",
            "kopiert",
        ],
        VerbRestored => [
            "restored",
            "đã khôi phục",
            "已恢复",
            "復元済み",
            "복원됨",
            "restaurado",
            "restauré",
            "wiederhergestellt",
        ],
        OutSrcPathNotFound => [
            "source path not found",
            "không tìm thấy đường dẫn nguồn",
            "未找到源路径",
            "ソースパスが見つかりません",
            "원본 경로를 찾을 수 없음",
            "ruta de origen no encontrada",
            "chemin source introuvable",
            "Quellpfad nicht gefunden",
        ],
        OutNothingInBackup => [
            "nothing in backup for this item",
            "không có dữ liệu sao lưu cho mục này",
            "备份中没有此项的数据",
            "この項目のバックアップがありません",
            "이 항목의 백업 데이터가 없음",
            "no hay datos en el respaldo para este elemento",
            "aucune donnée sauvegardée pour cet élément",
            "keine Sicherungsdaten für dieses Element",
        ],
        OutBrowserDataNotFound => [
            "browser User Data not found",
            "không tìm thấy thư mục User Data trình duyệt",
            "未找到浏览器 User Data",
            "ブラウザの User Data が見つかりません",
            "브라우저 User Data를 찾을 수 없음",
            "User Data del navegador no encontrado",
            "User Data du navigateur introuvable",
            "Browser-User Data nicht gefunden",
        ],
        OutNoBrowserProfiles => [
            "no browser profiles selected or found",
            "không chọn hoặc không thấy hồ sơ trình duyệt",
            "未选择或未找到浏览器配置",
            "ブラウザプロファイルが未選択または未検出",
            "선택되었거나 발견된 브라우저 프로필이 없음",
            "no hay perfiles de navegador seleccionados",
            "aucun profil de navigateur sélectionné",
            "keine Browser-Profile ausgewählt oder gefunden",
        ],
        OutBrowserRestored => [
            "browser profile restored",
            "đã khôi phục hồ sơ trình duyệt",
            "已恢复浏览器配置",
            "ブラウザプロファイルを復元",
            "브라우저 프로필 복원됨",
            "perfil de navegador restaurado",
            "profil navigateur restauré",
            "Browser-Profil wiederhergestellt",
        ],
        OutSteamNotFound => [
            "Steam not found",
            "không tìm thấy Steam",
            "未找到 Steam",
            "Steam が見つかりません",
            "Steam을 찾을 수 없음",
            "Steam no encontrado",
            "Steam introuvable",
            "Steam nicht gefunden",
        ],
        OutSteamBackedUp => [
            "Steam config backed up",
            "đã sao lưu cấu hình Steam",
            "已备份 Steam 配置",
            "Steam 設定をバックアップ",
            "Steam 설정 백업됨",
            "configuración de Steam respaldada",
            "configuration Steam sauvegardée",
            "Steam-Konfiguration gesichert",
        ],
        OutSteamRunning => [
            "steam.exe is running -- close Steam and retry",
            "steam.exe đang chạy -- hãy đóng Steam rồi thử lại",
            "steam.exe 正在运行 -- 请关闭 Steam 后重试",
            "steam.exe が実行中です -- Steam を閉じて再試行してください",
            "steam.exe가 실행 중입니다 -- Steam을 닫고 다시 시도하세요",
            "steam.exe está ejecutándose -- cierra Steam y reintenta",
            "steam.exe est en cours d'exécution -- fermez Steam et réessayez",
            "steam.exe läuft -- Steam schließen und erneut versuchen",
        ],
        OutSteamNotInstalled => [
            "Steam is not installed yet; install Steam first then restore",
            "Steam chưa được cài; hãy cài Steam trước rồi khôi phục",
            "尚未安装 Steam；请先安装 Steam 再恢复",
            "Steam がまだインストールされていません。先にインストールしてください",
            "Steam이 아직 설치되지 않았습니다. 먼저 설치 후 복원하세요",
            "Steam aún no está instalado; instálalo primero y luego restaura",
            "Steam n'est pas encore installé ; installez-le d'abord",
            "Steam ist noch nicht installiert; zuerst installieren",
        ],
        OutSteamRestored => [
            "Steam config restored",
            "đã khôi phục cấu hình Steam",
            "已恢复 Steam 配置",
            "Steam 設定を復元",
            "Steam 설정 복원됨",
            "configuración de Steam restaurada",
            "configuration Steam restaurée",
            "Steam-Konfiguration wiederhergestellt",
        ],
        SuffixPartial => [
            " (partial)",
            " (một phần)",
            " (部分)",
            " (一部)",
            " (일부)",
            " (parcial)",
            " (partiel)",
            " (teilweise)",
        ],
        OutAppsNoTargets => [
            "no app export targets enabled",
            "chưa bật mục xuất ứng dụng nào",
            "未启用任何应用导出目标",
            "アプリ出力対象が有効ではありません",
            "활성화된 앱 내보내기 대상이 없음",
            "sin objetivos de exportación activos",
            "aucune cible d'exportation activée",
            "keine App-Exportziele aktiviert",
        ],
        OutNoPkgsSelected => [
            "no packages selected",
            "chưa chọn gói nào",
            "未选择软件包",
            "パッケージが選択されていません",
            "선택된 패키지가 없음",
            "no hay paquetes seleccionados",
            "aucun paquet sélectionné",
            "keine Pakete ausgewählt",
        ],
        OutStoreUnsupported => [
            "Store apps not supported on this Windows version",
            "Ứng dụng Store không hỗ trợ trên bản Windows này",
            "此 Windows 版本不支持 Store 应用",
            "この Windows バージョンは Store アプリ非対応です",
            "이 Windows 버전에서는 Store 앱을 지원하지 않음",
            "Apps de Store no compatibles en este Windows",
            "Applications Store non prises en charge sur ce Windows",
            "Store-Apps auf dieser Windows-Version nicht unterstützt",
        ],
        OutEnvNotFound => [
            "User_EnvVars.json not found",
            "không tìm thấy User_EnvVars.json",
            "未找到 User_EnvVars.json",
            "User_EnvVars.json が見つかりません",
            "User_EnvVars.json을 찾을 수 없음",
            "User_EnvVars.json no encontrado",
            "User_EnvVars.json introuvable",
            "User_EnvVars.json nicht gefunden",
        ],
        OutEnvEmpty => [
            "no user env vars in JSON",
            "không có biến môi trường người dùng trong JSON",
            "JSON 中没有用户环境变量",
            "JSON にユーザー環境変数がありません",
            "JSON에 사용자 환경 변수가 없음",
            "no hay variables de entorno de usuario en JSON",
            "aucune variable d'environnement utilisateur dans le JSON",
            "keine Benutzer-Umgebungsvariablen im JSON",
        ],
        OutHostsCopied => [
            "hosts file copied",
            "đã chép tệp hosts",
            "已复制 hosts 文件",
            "hosts ファイルをコピー",
            "hosts 파일 복사됨",
            "archivo hosts copiado",
            "fichier hosts copié",
            "hosts-Datei kopiert",
        ],
        OutHostsMissing => [
            "hosts file missing in backup",
            "thiếu tệp hosts trong bản sao lưu",
            "备份中缺少 hosts 文件",
            "バックアップ内に hosts ファイルがありません",
            "백업에 hosts 파일이 없음",
            "falta el archivo hosts en el respaldo",
            "fichier hosts manquant dans la sauvegarde",
            "hosts-Datei fehlt in der Sicherung",
        ],
        OutHostsRestored => [
            "hosts file restored",
            "đã khôi phục tệp hosts",
            "已恢复 hosts 文件",
            "hosts ファイルを復元",
            "hosts 파일 복원됨",
            "archivo hosts restaurado",
            "fichier hosts restauré",
            "hosts-Datei wiederhergestellt",
        ],
        OutRegNoneExported => [
            "no registry keys exported",
            "không có khóa registry nào được xuất",
            "未导出任何注册表项",
            "レジストリキーはエクスポートされませんでした",
            "내보낸 레지스트리 키가 없음",
            "no se exportaron claves del registro",
            "aucune clé de registre exportée",
            "keine Registrierungsschlüssel exportiert",
        ],
        OutRegFolderMissing => [
            "registry folder missing",
            "thiếu thư mục registry",
            "注册表文件夹缺失",
            "レジストリフォルダがありません",
            "레지스트리 폴더가 없음",
            "falta la carpeta del registro",
            "dossier de registre manquant",
            "Registrierungsordner fehlt",
        ],
        OutRegNoneFound => [
            "no .reg files found",
            "không tìm thấy tệp .reg nào",
            "未找到 .reg 文件",
            ".reg ファイルが見つかりません",
            ".reg 파일을 찾을 수 없음",
            "no se encontraron archivos .reg",
            "aucun fichier .reg trouvé",
            "keine .reg-Dateien gefunden",
        ],
        OutFontsFolderMissing => [
            "no user fonts folder found",
            "không tìm thấy thư mục phông chữ người dùng",
            "未找到用户字体文件夹",
            "ユーザーフォントフォルダが見つかりません",
            "사용자 글꼴 폴더를 찾을 수 없음",
            "carpeta de fuentes de usuario no encontrada",
            "dossier de polices utilisateur introuvable",
            "Benutzer-Schriftartenordner nicht gefunden",
        ],
        OutFontsBackedUp => [
            "user fonts backed up",
            "đã sao lưu phông chữ người dùng",
            "已备份用户字体",
            "ユーザーフォントをバックアップ",
            "사용자 글꼴 백업됨",
            "fuentes de usuario respaldadas",
            "polices utilisateur sauvegardées",
            "Benutzerschriftarten gesichert",
        ],
        OutFontsMissing => [
            "no font files in backup",
            "không có tệp phông chữ trong bản sao lưu",
            "备份中没有字体文件",
            "バックアップにフォントファイルがありません",
            "백업에 글꼴 파일이 없음",
            "no hay archivos de fuentes en el respaldo",
            "aucun fichier de police dans la sauvegarde",
            "keine Schriftartdateien in der Sicherung",
        ],
        OutFontsRestored => [
            "user fonts restored",
            "đã khôi phục phông chữ người dùng",
            "已恢复用户字体",
            "ユーザーフォントを復元",
            "사용자 글꼴 복원됨",
            "fuentes de usuario restauradas",
            "polices utilisateur restaurées",
            "Benutzerschriftarten wiederhergestellt",
        ],
        OutTasksFallback => [
            "exported ScheduledTasks.csv (legacy Windows fallback)",
            "đã xuất ScheduledTasks.csv (chế độ tương thích Windows cũ)",
            "已导出 ScheduledTasks.csv (旧版 Windows 兼容模式)",
            "ScheduledTasks.csv を出力 (旧 Windows 互換)",
            "ScheduledTasks.csv 내보냄 (레거시 Windows 호환)",
            "exportado ScheduledTasks.csv (modo compatible)",
            "exporté ScheduledTasks.csv (mode compatibilité)",
            "ScheduledTasks.csv exportiert (Legacy-Modus)",
        ],
        OutTasksNone => [
            "no custom scheduled tasks found",
            "không tìm thấy tác vụ hẹn giờ tùy chỉnh",
            "未找到自定义计划任务",
            "カスタムスケジュールタスクが見つかりません",
            "사용자 지정 예약 작업이 없음",
            "no se encontraron tareas programadas personalizadas",
            "aucune tâche planifiée personnalisée trouvée",
            "keine benutzerdefinierten Aufgaben gefunden",
        ],
        OutSysRefOk => [
            "exported drivers, services, power plan & systeminfo",
            "đã xuất driver, dịch vụ, gói nguồn & thông tin hệ thống",
            "已导出驱动、服务、电源计划和系统信息",
            "ドライバー・サービス・電源プラン・システム情報を出力",
            "드라이버, 서비스, 전원 관리 및 시스템 정보 내보냄",
            "exportados controladores, servicios, energía e info",
            "exporté pilotes, services, alimentation et infos système",
            "Treiber, Dienste, Energieplan & Systeminfo exportiert",
        ],
        OutWifiNone => [
            "no WiFi profiles found or selected",
            "không tìm thấy hoặc chưa chọn hồ sơ WiFi",
            "未找到或未选择 WiFi 配置",
            "WiFi プロファイルが見つからないか未選択です",
            "WiFi 프로필이 없거나 선택되지 않음",
            "no hay perfiles WiFi seleccionados o encontrados",
            "aucun profil WiFi trouvé ou sélectionné",
            "keine WLAN-Profile gefunden oder ausgewählt",
        ],
        OutWifiExportNone => [
            "no WiFi profiles exported",
            "không xuất được hồ sơ WiFi nào",
            "未导出任何 WiFi 配置",
            "WiFi プロファイルは出力されませんでした",
            "내보낸 WiFi 프로필이 없음",
            "no se exportaron perfiles WiFi",
            "aucun profil WiFi exporté",
            "keine WLAN-Profile exportiert",
        ],
        OutWifiNoXmlInBak => [
            "no WiFi profile XMLs in backup",
            "không có tệp XML hồ sơ WiFi trong bản sao lưu",
            "备份中没有 WiFi 配置 XML",
            "バックアップに WiFi プロファイル XML がありません",
            "백업에 WiFi 프로필 XML이 없음",
            "no hay XML de perfiles WiFi en el respaldo",
            "aucun XML de profil WiFi dans la sauvegarde",
            "keine WLAN-Profil-XMLs in der Sicherung",
        ],
        OutWifiNoXml => [
            "no WiFi XML files found",
            "không tìm thấy tệp WiFi XML",
            "未找到 WiFi XML 文件",
            "WiFi XML ファイルが見つかりません",
            "WiFi XML 파일을 찾을 수 없음",
            "no se encontraron archivos XML WiFi",
            "aucun fichier XML WiFi trouvé",
            "keine WLAN-XML-Dateien gefunden",
        ],
        OutNetRefOk => [
            "exported IP, adapter & DNS config",
            "đã xuất cấu hình IP, card mạng & DNS",
            "已导出 IP、网卡与 DNS 配置",
            "IP・アダプター・DNS 設定を出力",
            "IP, 어댑터 및 DNS 구성 내보냄",
            "exportada config. de IP, adaptador y DNS",
            "exporté config. IP, carte réseau et DNS",
            "IP-, Adapter- & DNS-Konfiguration exportiert",
        ],
        OutActivationOk => [
            "exported Windows/Office activation status",
            "đã xuất trạng thái kích hoạt Windows/Office",
            "已导出 Windows/Office 激活状态",
            "Windows/Office ライセンス認証状態を出力",
            "Windows/Office 정품 인증 상태 내보냄",
            "exportado estado de activación de Windows/Office",
            "exporté l'état d'activation Windows/Office",
            "Windows/Office-Aktivierungsstatus exportiert",
        ],
        ProgCompressing => [
            "Compressing & encrypting backup (AES-256-GCM)...",
            "Đang nén & mã hóa bản sao lưu (AES-256-GCM)...",
            "正在压缩并加密备份 (AES-256-GCM)...",
            "バックアップを圧縮・暗号化中 (AES-256-GCM)...",
            "백업 압축 및 암호화 중 (AES-256-GCM)...",
            "Comprimiendo y cifrando respaldo (AES-256-GCM)...",
            "Compression et chiffrement (AES-256-GCM)...",
            "Komprimiere & verschlüssele (AES-256-GCM)...",
        ],
        LogCompressing => [
            "[...] Compressing & encrypting snapshot with AES-256-GCM...",
            "[...] Đang nén & mã hóa bản sao lưu bằng AES-256-GCM...",
            "[...] 正在使用 AES-256-GCM 压缩并加密快照...",
            "[...] AES-256-GCM でスナップショットを圧縮・暗号化中...",
            "[...] AES-256-GCM으로 스냅샷 압축 및 암호화 중...",
            "[...] Comprimiendo y cifrando copia con AES-256-GCM...",
            "[...] Compression et chiffrement AES-256-GCM...",
            "[...] Komprimiere & verschlüssele Schnappschuss mit AES-256-GCM...",
        ],
        TitleBackupComplete => [
            "Backup Complete",
            "Sao lưu hoàn tất",
            "备份完成",
            "バックアップ完了",
            "백업 완료",
            "Respaldo completado",
            "Sauvegarde terminée",
            "Sicherung abgeschlossen",
        ],
        TitleBackupFailed => [
            "Backup Failed",
            "Sao lưu thất bại",
            "备份失败",
            "バックアップ失敗",
            "백업 실패",
            "Error en el respaldo",
            "Échec de la sauvegarde",
            "Sicherung fehlgeschlagen",
        ],
        LogPwMissing => [
            "[ERR] Backup is password-protected; no password provided.",
            "[ERR] Bản sao lưu có mật khẩu bảo vệ nhưng chưa nhập mật khẩu.",
            "[ERR] 备份受密码保护，未提供密码。",
            "[ERR] バックアップはパスワード保護されていますが入力がありません。",
            "[ERR] 백업이 암호로 보호되어 있으나 암호가 제공되지 않았습니다.",
            "[ERR] El respaldo tiene contraseña y no se proporcionó ninguna.",
            "[ERR] Sauvegarde protégée ; aucun mot de passe fourni.",
            "[ERR] Sicherung ist passwortgeschützt; kein Passwort angegeben.",
        ],
        TitleRestoreCancelled => [
            "Restore Cancelled",
            "Đã hủy khôi phục",
            "已取消恢复",
            "復元をキャンセルしました",
            "복원 취소됨",
            "Restauración cancelada",
            "Restauration annulée",
            "Wiederherstellung abgebrochen",
        ],
        MsgPwRequiredDecrypt => [
            "Password required to decrypt protected snapshot.",
            "Cần mật khẩu để giải mã bản sao lưu được bảo vệ.",
            "需要密码才能解密受保护的快照。",
            "保護されたスナップショットを復号するにはパスワードが必要です。",
            "보호된 스냅샷을 복호화하려면 암호가 필요합니다.",
            "Se requiere contraseña para descifrar la copia.",
            "Mot de passe requis pour déchiffrer l'instantané.",
            "Passwort zum Entschlüsseln des Schnappschusses erforderlich.",
        ],
        ProgDecrypting => [
            "Decrypting protected snapshot...",
            "Đang giải mã bản sao lưu được bảo vệ...",
            "正在解密受保护的快照...",
            "保護されたスナップショットを復号中...",
            "보호된 스냅샷 복호화 중...",
            "Descifrando copia protegida...",
            "Déchiffrement de l'instantané...",
            "Entschlüssele geschützten Schnappschuss...",
        ],
        LogDecrypting => [
            "[...] Decrypting & verifying AES-256-GCM snapshot archive...",
            "[...] Đang giải mã & xác thực kho lưu trữ AES-256-GCM...",
            "[...] 正在解密并验证 AES-256-GCM 快照归档...",
            "[...] AES-256-GCM スナップショットアーカイブを復号・検証中...",
            "[...] AES-256-GCM 스냅샷 아카이브 복호화 및 검증 중...",
            "[...] Descifrando y verificando archivo AES-256-GCM...",
            "[...] Déchiffrement et vérification AES-256-GCM...",
            "[...] Entschlüssele & prüfe AES-256-GCM-Archiv...",
        ],
        TitleDecryptionFailed => [
            "Decryption Failed",
            "Giải mã thất bại",
            "解密失败",
            "復号失敗",
            "복호화 실패",
            "Error al descifrar",
            "Échec du déchiffrement",
            "Entschlüsselung fehlgeschlagen",
        ],
        LogRestoreFinished => [
            "=== Restore Finished ===",
            "=== Khôi phục hoàn tất ===",
            "=== 恢复已完成 ===",
            "=== 復元が完了しました ===",
            "=== 복원 완료 ===",
            "=== Restauración finalizada ===",
            "=== Restauration terminée ===",
            "=== Wiederherstellung beendet ===",
        ],
        TitleRestoreComplete => [
            "Restore Complete",
            "Khôi phục hoàn tất",
            "恢复完成",
            "復元完了",
            "복원 완료",
            "Restauración completada",
            "Restauration terminée",
            "Wiederherstellung abgeschlossen",
        ],
        MsgRestoreComplete => [
            "Selected restore actions finished.\nCheck the log box below for details.",
            "Các tác vụ khôi phục đã chọn đã xong.\nXem chi tiết ở khung nhật ký bên dưới.",
            "所选恢复操作已完成。\n请查看下方日志框了解详情。",
            "選択した復元処理が完了しました。\n詳細は下のログ欄をご確認ください。",
            "선택한 복원 작업이 완료되었습니다.\n자세한 내용은 아래 로그 창을 확인하세요.",
            "Las acciones de restauración seleccionadas terminaron.\nRevisa el registro inferior.",
            "Les actions de restauration sélectionnées sont terminées.\nConsultez le journal ci-dessous.",
            "Ausgewählte Wiederherstellungen abgeschlossen.\nDetails siehe Protokollfeld unten.",
        ],
        OpEncrypting => [
            "Encrypting",
            "Đang mã hóa",
            "正在加密",
            "暗号化中",
            "암호화 중",
            "Cifrando",
            "Chiffrement",
            "Verschlüsselung",
        ],
        OpUnlocking => [
            "Unlocking",
            "Đang mở khóa",
            "正在解锁",
            "ロック解除中",
            "잠금 해제 중",
            "Desbloqueando",
            "Déverrouillage",
            "Entsperrung",
        ],
        ProgDone => [
            "Done",
            "Xong",
            "完成",
            "完了",
            "완료",
            "Hecho",
            "Terminé",
            "Fertig",
        ],
        ErrSnapAlreadyEncrypted => [
            "Snapshot is already encrypted.",
            "Bản sao lưu đã được mã hóa rồi.",
            "快照已经加密。",
            "スナップショットは既に暗号化されています。",
            "스냅샷이 이미 암호화되어 있습니다.",
            "La copia ya está cifrada.",
            "L'instantané est déjà chiffré.",
            "Schnappschuss ist bereits verschlüsselt.",
        ],
        ErrSnapNoArchive => [
            "Snapshot does not contain snapshot.rrbak.",
            "Bản sao lưu không chứa tệp snapshot.rrbak.",
            "快照中不包含 snapshot.rrbak。",
            "スナップショットに snapshot.rrbak が含まれていません。",
            "스냅샷에 snapshot.rrbak이 없습니다.",
            "La copia no contiene snapshot.rrbak.",
            "L'instantané ne contient pas snapshot.rrbak.",
            "Schnappschuss enthält kein snapshot.rrbak.",
        ],
        TitleSnapEncrypted => [
            "Snapshot Encrypted",
            "Đã mã hóa bản sao lưu",
            "快照已加密",
            "スナップショットを暗号化しました",
            "스냅샷 암호화됨",
            "Copia cifrada",
            "Instantané chiffré",
            "Schnappschuss verschlüsselt",
        ],
        TitleSnapUnlocked => [
            "Snapshot Unlocked",
            "Đã mở khóa bản sao lưu",
            "快照已解锁",
            "スナップショットを復号しました",
            "스냅샷 잠금 해제됨",
            "Copia desbloqueada",
            "Instantané déverrouillé",
            "Schnappschuss entsperrt",
        ],
        TitleSnapOpFailed => [
            "Snapshot Operation Failed",
            "Thao tác bản sao lưu thất bại",
            "快照操作失败",
            "スナップショット操作失敗",
            "스냅샷 작업 실패",
            "Error en operación de copia",
            "Échec sur l'instantané",
            "Schnappschuss-Vorgang fehlgeschlagen",
        ],
        SummaryDpapi1 => [
            "NOTE: Chromium browser passwords (Login Data) are encrypted by Windows DPAPI.",
            "LƯU Ý: Mật khẩu trình duyệt Chromium (Login Data) được mã hóa bằng Windows DPAPI.",
            "注意: Chromium 浏览器密码 (Login Data) 由 Windows DPAPI 加密。",
            "注意: Chromium 系ブラウザのパスワード (Login Data) は Windows DPAPI で保護されています。",
            "참고: Chromium 브라우저 암호(Login Data)는 Windows DPAPI로 암호화되어 있습니다.",
            "NOTA: Las contraseñas de Chromium (Login Data) están cifradas con Windows DPAPI.",
            "NOTE : Les mots de passe Chromium (Login Data) sont chiffrés via Windows DPAPI.",
            "HINWEIS: Chromium-Passwörter (Login Data) sind mit Windows DPAPI verschlüsselt.",
        ],
        SummaryDpapi2 => [
            "      Export passwords to CSV or use browser Sync before wiping C:.",
            "      Hãy xuất mật khẩu ra CSV hoặc bật Đồng bộ trình duyệt trước khi xóa ổ C:.",
            "      在格式化 C 盘前，请导出密码为 CSV 或开启浏览器同步。",
            "      C: を消去する前にパスワードを CSV 出力するかブラウザ同期を有効にしてください。",
            "      C:를 지우기 전에 비밀번호를 CSV로 내보내거나 브라우저 동기화를 켜세요.",
            "      Exporta contraseñas a CSV o usa la sincronización antes de formatear C:.",
            "      Exportez les mots de passe en CSV ou activez la synchro avant d'effacer C:.",
            "      Passwörter vor dem Löschen von C: als CSV exportieren oder Sync nutzen.",
        ],
        ErrTimeFormat => [
            "Time must be HH:MM (24-hour, e.g. 22:00)",
            "Giờ phải theo dạng HH:MM (24 giờ, vd. 22:00)",
            "时间格式必须为 HH:MM (24小时制，例如 22:00)",
            "時刻は HH:MM (24時間形式、例: 22:00) で指定してください",
            "시간은 HH:MM(24시간 형식, 예: 22:00)이어야 합니다",
            "La hora debe ser HH:MM (24h, ej. 22:00)",
            "L'heure doit être HH:MM (24h, ex. 22:00)",
            "Zeit muss HH:MM sein (24h, z. B. 22:00)",
        ],
        ErrTimeRange => [
            "Time out of range (must be 00:00..23:59)",
            "Giờ vượt quá phạm vi (phải từ 00:00..23:59)",
            "时间超出范围 (必须在 00:00..23:59 之间)",
            "時刻が範囲外です (00:00..23:59)",
            "시간이 범위를 벗어났습니다 (00:00..23:59)",
            "Hora fuera de rango (debe ser 00:00..23:59)",
            "Heure hors plage (00:00..23:59)",
            "Zeit außerhalb des Bereichs (00:00..23:59)",
        ],
        SchedUnavailable => [
            "Schedule: unavailable",
            "Lịch trình: không khả dụng",
            "计划任务: 不可用",
            "スケジュール: 利用不可",
            "예약: 사용 불가",
            "Programación: no disponible",
            "Planification : indisponible",
            "Zeitplan: nicht verfügbar",
        ],
        SchedNotConfigured => [
            "Schedule: Not configured",
            "Lịch trình: Chưa cấu hình",
            "计划任务: 未配置",
            "スケジュール: 未設定",
            "예약: 설정되지 않음",
            "Programación: Sin configurar",
            "Planification : Non configurée",
            "Zeitplan: Nicht eingerichtet",
        ],
        SchedUnknown => [
            "Unknown",
            "Không rõ",
            "未知",
            "不明",
            "알 수 없음",
            "Desconocido",
            "Inconnu",
            "Unbekannt",
        ],
        SchedStatusReady => [
            "Ready",
            "Sẵn sàng",
            "就绪",
            "準備完了",
            "준비됨",
            "Listo",
            "Prêt",
            "Bereit",
        ],
    };
    pick(lang, row)
}

#[derive(Clone, Copy)]
pub struct BuiltinItemText {
    pub short_name: &'static str,
    pub category: &'static str,
    pub restore_note: &'static str,
}

/// Look up localized `(short_name, category, restore_note)` for any of the 32 built-in target IDs.
pub fn builtin_item_texts(lang: Lang, id: &str) -> Option<BuiltinItemText> {
    let (name_row, cat_key, note_row): ([&'static str; 8], &str, [&'static str; 8]) = match id {
        "apps_list" => (
            [
                "Installed Apps List (CSV + TXT + Winget)",
                "Danh sách ứng dụng đã cài (CSV + TXT + Winget)",
                "已安装应用列表 (CSV + TXT + Winget)",
                "インストール済みアプリ一覧 (CSV + TXT + Winget)",
                "설치된 앱 목록 (CSV + TXT + Winget)",
                "Lista de apps instaladas (CSV + TXT + Winget)",
                "Liste des apps installées (CSV + TXT + Winget)",
                "Installierte Apps (CSV + TXT + Winget)",
            ],
            "Apps",
            [
                "winget reinstall picker",
                "chọn cài lại qua winget",
                "winget 批量重装选择器",
                "winget 再インストール選択",
                "winget 재설치 선택기",
                "selector de reinstalación winget",
                "réinstallation via winget",
                "Winget-Neuinstallationsauswahl",
            ],
        ),
        "store_apps" => (
            [
                "Microsoft Store Apps List",
                "Danh sách ứng dụng Microsoft Store",
                "Microsoft Store 应用列表",
                "Microsoft Store アプリ一覧",
                "Microsoft Store 앱 목록",
                "Lista de apps de Microsoft Store",
                "Liste des apps Microsoft Store",
                "Microsoft Store-Apps-Liste",
            ],
            "Apps",
            [
                "reference only",
                "chỉ tham khảo",
                "仅供参考",
                "参照のみ",
                "참조 전용",
                "solo referencia",
                "référence seule",
                "nur Referenz",
            ],
        ),
        "desktop" => (
            [
                "Desktop",
                "Màn hình nền (Desktop)",
                "桌面",
                "デスクトップ",
                "바탕 화면",
                "Escritorio",
                "Bureau",
                "Desktop",
            ],
            "User Folders",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "documents" => (
            [
                "Documents",
                "Tài liệu (Documents)",
                "文档",
                "ドキュメント",
                "문서",
                "Documentos",
                "Documents",
                "Dokumente",
            ],
            "User Folders",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "downloads" => (
            [
                "Downloads",
                "Tải xuống (Downloads)",
                "下载",
                "ダウンロード",
                "다운로드",
                "Descargas",
                "Téléchargements",
                "Downloads",
            ],
            "User Folders",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "pictures" => (
            [
                "Pictures",
                "Hình ảnh (Pictures)",
                "图片",
                "ピクチャ",
                "사진",
                "Imágenes",
                "Images",
                "Bilder",
            ],
            "User Folders",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "brave" => (
            [
                "Brave Browser (Bookmarks, Extensions, Settings)",
                "Trình duyệt Brave (Dấu trang, Tiện ích, Cài đặt)",
                "Brave 浏览器 (书签、扩展、设置)",
                "Brave ブラウザ (ブックマーク・拡張・設定)",
                "Brave 브라우저 (북마크, 확장, 설정)",
                "Navegador Brave (Marcadores, ext., ajustes)",
                "Navigateur Brave (Favoris, ext., réglages)",
                "Brave Browser (Lesezeichen, Erw., Einst.)",
            ],
            "Browsers",
            [
                "copy back (close browser first)",
                "chép lại (đóng trình duyệt trước)",
                "复制恢复 (请先关闭浏览器)",
                "書き戻し (先にブラウザを閉じる)",
                "복사 복원 (브라우저 먼저 종료)",
                "copiar (cierra el navegador antes)",
                "recopier (fermer le navigateur)",
                "zurückkopieren (Browser schließen)",
            ],
        ),
        "chrome" => (
            [
                "Google Chrome (Bookmarks, Extensions, Settings)",
                "Google Chrome (Dấu trang, Tiện ích, Cài đặt)",
                "Google Chrome (书签、扩展、设置)",
                "Google Chrome (ブックマーク・拡張・設定)",
                "Google Chrome (북마크, 확장, 설정)",
                "Google Chrome (Marcadores, ext., ajustes)",
                "Google Chrome (Favoris, ext., réglages)",
                "Google Chrome (Lesezeichen, Erw., Einst.)",
            ],
            "Browsers",
            [
                "copy back (close browser first)",
                "chép lại (đóng trình duyệt trước)",
                "复制恢复 (请先关闭浏览器)",
                "書き戻し (先にブラウザを閉じる)",
                "복사 복원 (브라우저 먼저 종료)",
                "copiar (cierra el navegador antes)",
                "recopier (fermer le navigateur)",
                "zurückkopieren (Browser schließen)",
            ],
        ),
        "edge" => (
            [
                "Microsoft Edge (Bookmarks, Extensions, Settings)",
                "Microsoft Edge (Dấu trang, Tiện ích, Cài đặt)",
                "Microsoft Edge (书签、扩展、设置)",
                "Microsoft Edge (ブックマーク・拡張・設定)",
                "Microsoft Edge (북마크, 확장, 설정)",
                "Microsoft Edge (Marcadores, ext., ajustes)",
                "Microsoft Edge (Favoris, ext., réglages)",
                "Microsoft Edge (Lesezeichen, Erw., Einst.)",
            ],
            "Browsers",
            [
                "copy back (close browser first)",
                "chép lại (đóng trình duyệt trước)",
                "复制恢复 (请先关闭浏览器)",
                "書き戻し (先にブラウザを閉じる)",
                "복사 복원 (브라우저 먼저 종료)",
                "copiar (cierra el navegador antes)",
                "recopier (fermer le navigateur)",
                "zurückkopieren (Browser schließen)",
            ],
        ),
        "coccoc" => (
            [
                "Coc Coc Browser (Bookmarks, Extensions, Settings)",
                "Trình duyệt Cốc Cốc (Dấu trang, Tiện ích, Cài đặt)",
                "Coc Coc 浏览器 (书签、扩展、设置)",
                "Coc Coc ブラウザ (ブックマーク・拡張・設定)",
                "Coc Coc 브라우저 (북마크, 확장, 설정)",
                "Navegador Coc Coc (Marcadores, ext., ajustes)",
                "Navigateur Coc Coc (Favoris, ext., réglages)",
                "Coc Coc Browser (Lesezeichen, Erw., Einst.)",
            ],
            "Browsers",
            [
                "copy back (close browser first)",
                "chép lại (đóng trình duyệt trước)",
                "复制恢复 (请先关闭浏览器)",
                "書き戻し (先にブラウザを閉じる)",
                "복사 복원 (브라우저 먼저 종료)",
                "copiar (cierra el navegador antes)",
                "recopier (fermer le navigateur)",
                "zurückkopieren (Browser schließen)",
            ],
        ),
        "firefox" => (
            [
                "Firefox Profile",
                "Hồ sơ Firefox",
                "Firefox 配置文件",
                "Firefox プロファイル",
                "Firefox 프로필",
                "Perfil de Firefox",
                "Profil Firefox",
                "Firefox-Profil",
            ],
            "Browsers",
            [
                "copy back (close browser first)",
                "chép lại (đóng trình duyệt trước)",
                "复制恢复 (请先关闭浏览器)",
                "書き戻し (先にブラウザを閉じる)",
                "복사 복원 (브라우저 먼저 종료)",
                "copiar (cierra el navegador antes)",
                "recopier (fermer le navigateur)",
                "zurückkopieren (Browser schließen)",
            ],
        ),
        "steam" => (
            [
                "Steam Config, Userdata & Library List",
                "Cấu hình Steam, Userdata & Thư viện game",
                "Steam 配置、用户数据与库列表",
                "Steam 設定・ユーザーデータ・ライブラリ一覧",
                "Steam 설정, Userdata 및 라이브러리 목록",
                "Config. Steam, Userdata y biblioteca",
                "Config Steam, Userdata et bibliothèque",
                "Steam-Konfig, Userdata & Bibliothek",
            ],
            "Gaming",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "game_saves" => (
            [
                "Game Saves (Saved Games, My Games, Wukong)",
                "Dữ liệu save game (Saved Games, My Games, Wukong)",
                "游戏存档 (Saved Games, My Games, 黑神话)",
                "ゲームセーブデータ (Saved Games, My Games, 悟空)",
                "게임 세이브 (Saved Games, My Games, 오공)",
                "Partidas guardadas (Saved Games, My Games, Wukong)",
                "Sauvegardes jeux (Saved Games, My Games, Wukong)",
                "Spielstände (Saved Games, My Games, Wukong)",
            ],
            "Gaming",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "env_vars" => (
            [
                "Environment Variables & PATH",
                "Biến môi trường & PATH",
                "环境变量与 PATH",
                "環境変数と PATH",
                "환경 변수 및 PATH",
                "Variables de entorno y PATH",
                "Variables d'environnement et PATH",
                "Umgebungsvariablen & PATH",
            ],
            "System",
            [
                "apply user vars + merge PATH",
                "áp dụng biến User + gộp PATH",
                "应用用户变量 + 合并 PATH",
                "ユーザー変数適用 + PATH 結合",
                "사용자 변수 적용 + PATH 병합",
                "aplicar vars usuario + unir PATH",
                "appliquer vars + fusionner PATH",
                "Benutzer-Vars anwenden + PATH",
            ],
        ),
        "hosts" => (
            [
                "Hosts File",
                "Tệp Hosts hệ thống",
                "Hosts 文件",
                "Hosts ファイル",
                "Hosts 파일",
                "Archivo Hosts",
                "Fichier Hosts",
                "Hosts-Datei",
            ],
            "System",
            [
                "copy back (needs Admin)",
                "chép lại (cần Admin)",
                "复制恢复 (需管理员)",
                "書き戻し (管理者権限必要)",
                "복사 복원 (관리자 필요)",
                "copiar (req. Admin)",
                "recopier (Admin requis)",
                "zurückkopieren (Admin nötig)",
            ],
        ),
        "registry" => (
            [
                "Windows Setup Registry (Explorer, Theme, Startup)",
                "Registry cài đặt Windows (Explorer, Giao diện, Khởi động)",
                "Windows 设置注册表 (资源管理器、主题、启动项)",
                "Windows 設定レジストリ (エクスプローラー・テーマ・起動)",
                "Windows 설정 레지스트리 (탐색기, 테마, 시작)",
                "Registro de Windows (Explorador, tema, inicio)",
                "Registre Windows (Explorateur, thème, démarrage)",
                "Windows-Registrierung (Explorer, Design, Start)",
            ],
            "System",
            [
                "reg import (HKLM needs Admin)",
                "nhập .reg (HKLM cần Admin)",
                "导入 reg (HKLM 需管理员)",
                "reg インポート (HKLM 管理者必要)",
                "reg 가져오기 (HKLM 관리자 필요)",
                "importar reg (HKLM req. Admin)",
                "importer reg (HKLM Admin req.)",
                "Reg-Import (HKLM Admin nötig)",
            ],
        ),
        "fonts" => (
            [
                "Custom User Fonts",
                "Phông chữ người dùng cài thêm",
                "用户自定义字体",
                "ユーザーフォント",
                "사용자 지정 글꼴",
                "Fuentes de usuario",
                "Polices utilisateur",
                "Benutzerschriftarten",
            ],
            "System",
            [
                "copy + register",
                "chép + đăng ký",
                "复制并注册",
                "コピー + 登録",
                "복사 + 등록",
                "copiar + registrar",
                "copier + enregistrer",
                "kopieren + registrieren",
            ],
        ),
        "scheduled_tasks" => (
            [
                "Custom Scheduled Tasks (XML)",
                "Tác vụ hẹn giờ tùy chỉnh (XML)",
                "自定义计划任务 (XML)",
                "カスタムタスクスケジューラ (XML)",
                "사용자 지정 예약 작업 (XML)",
                "Tareas programadas (XML)",
                "Tâches planifiées (XML)",
                "Geplante Aufgaben (XML)",
            ],
            "System",
            [
                "reference / manual import",
                "tham khảo / nhập thủ công",
                "参考 / 手动导入",
                "参照 / 手動インポート",
                "참조 / 수동 가져오기",
                "referencia / importación manual",
                "référence / import manuel",
                "Referenz / manueller Import",
            ],
        ),
        "sys_ref" => (
            [
                "Drivers, Services & Power Plan Info",
                "Thông tin Driver, Dịch vụ & Gói nguồn",
                "驱动、服务与电源计划信息",
                "ドライバー・サービス・電源プラン情報",
                "드라이버, 서비스 및 전원 계획 정보",
                "Info de controladores, servicios y energía",
                "Infos pilotes, services et alimentation",
                "Treiber-, Dienst- & Energieplan-Info",
            ],
            "System",
            [
                "reference only",
                "chỉ tham khảo",
                "仅供参考",
                "参照のみ",
                "참조 전용",
                "solo referencia",
                "référence seule",
                "nur Referenz",
            ],
        ),
        "wifi" => (
            [
                "WiFi Profiles & Passwords",
                "Hồ sơ WiFi & Mật khẩu",
                "WiFi 配置与密码",
                "WiFi プロファイルとパスワード",
                "WiFi 프로필 및 암호",
                "Perfiles WiFi y contraseñas",
                "Profils WiFi et mots de passe",
                "WLAN-Profile & Passwörter",
            ],
            "Network",
            [
                "netsh wlan import (needs Admin)",
                "nhập netsh wlan (cần Admin)",
                "netsh wlan 导入 (需管理员)",
                "netsh wlan インポート (管理者必要)",
                "netsh wlan 가져오기 (관리자 필요)",
                "importar netsh wlan (req. Admin)",
                "import netsh wlan (Admin requis)",
                "netsh wlan Import (Admin nötig)",
            ],
        ),
        "network_ref" => (
            [
                "Network Adapter, IP & DNS Config",
                "Cấu hình Card mạng, IP & DNS",
                "网络适配器、IP 与 DNS 配置",
                "ネットワークアダプター・IP・DNS 設定",
                "네트워크 어댑터, IP 및 DNS 구성",
                "Configuración de red, IP y DNS",
                "Config carte réseau, IP et DNS",
                "Netzwerkadapter, IP & DNS-Konfig",
            ],
            "Network",
            [
                "reference only",
                "chỉ tham khảo",
                "仅供参考",
                "参照のみ",
                "참조 전용",
                "solo referencia",
                "référence seule",
                "nur Referenz",
            ],
        ),
        "ssh" => (
            [
                "SSH Keys (.ssh)",
                "Khóa SSH (.ssh)",
                "SSH 密钥 (.ssh)",
                "SSH キー (.ssh)",
                "SSH 키 (.ssh)",
                "Claves SSH (.ssh)",
                "Clés SSH (.ssh)",
                "SSH-Schlüssel (.ssh)",
            ],
            "Dev",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "git" => (
            [
                "Git Config (.gitconfig, .gitignore_global)",
                "Cấu hình Git (.gitconfig, .gitignore_global)",
                "Git 配置 (.gitconfig, .gitignore_global)",
                "Git 設定 (.gitconfig, .gitignore_global)",
                "Git 설정 (.gitconfig, .gitignore_global)",
                "Config. Git (.gitconfig, .gitignore_global)",
                "Config Git (.gitconfig, .gitignore_global)",
                "Git-Konfig (.gitconfig, .gitignore_global)",
            ],
            "Dev",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "vscode" => (
            [
                "VS Code Settings & Extensions List",
                "Cài đặt VS Code & Danh sách Extension",
                "VS Code 设置与扩展列表",
                "VS Code 設定と拡張機能一覧",
                "VS Code 설정 및 확장 목록",
                "Ajustes y extensiones de VS Code",
                "Paramètres et extensions VS Code",
                "VS Code Einstellungen & Erweiterungen",
            ],
            "Dev",
            [
                "copy + install extensions",
                "chép + cài extension",
                "复制 + 安装扩展",
                "コピー + 拡張インストール",
                "복사 + 확장 설치",
                "copiar + instalar ext.",
                "copier + installer ext.",
                "kopieren + Erw. installieren",
            ],
        ),
        "cursor" => (
            [
                "Cursor Settings & Extensions List",
                "Cài đặt Cursor & Danh sách Extension",
                "Cursor 设置与扩展列表",
                "Cursor 設定と拡張機能一覧",
                "Cursor 설정 및 확장 목록",
                "Ajustes y extensiones de Cursor",
                "Paramètres et extensions Cursor",
                "Cursor Einstellungen & Erweiterungen",
            ],
            "Dev",
            [
                "copy + install extensions",
                "chép + cài extension",
                "复制 + 安装扩展",
                "コピー + 拡張インストール",
                "복사 + 확장 설치",
                "copiar + instalar ext.",
                "copier + installer ext.",
                "kopieren + Erw. installieren",
            ],
        ),
        "gemini" => (
            [
                "Gemini / Antigravity Config (.gemini)",
                "Cấu hình Gemini / Antigravity (.gemini)",
                "Gemini / Antigravity 配置 (.gemini)",
                "Gemini / Antigravity 設定 (.gemini)",
                "Gemini / Antigravity 설정 (.gemini)",
                "Config. Gemini / Antigravity (.gemini)",
                "Config Gemini / Antigravity (.gemini)",
                "Gemini / Antigravity Konfig (.gemini)",
            ],
            "Dev",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "terminal_ps" => (
            [
                "Windows Terminal & PowerShell Profiles",
                "Windows Terminal & Hồ sơ PowerShell",
                "Windows Terminal 与 PowerShell 配置",
                "Windows Terminal と PowerShell プロファイル",
                "Windows Terminal 및 PowerShell 프로필",
                "Perfiles Windows Terminal y PowerShell",
                "Profils Windows Terminal et PowerShell",
                "Windows Terminal & PowerShell-Profile",
            ],
            "Dev",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "windhawk" => (
            [
                "Windhawk Mods & Config",
                "Mod & Cấu hình Windhawk",
                "Windhawk 模组与配置",
                "Windhawk Mod と設定",
                "Windhawk 모드 및 설정",
                "Mods y config. de Windhawk",
                "Mods et config Windhawk",
                "Windhawk Mods & Konfig",
            ],
            "AppData",
            [
                "copy back (needs Admin for ProgramData)",
                "chép lại (ProgramData cần Admin)",
                "复制恢复 (ProgramData 需管理员)",
                "書き戻し (ProgramData 管理者必要)",
                "복사 복원 (ProgramData 관리자 필요)",
                "copiar (ProgramData req. Admin)",
                "recopier (ProgramData Admin req.)",
                "zurückkopieren (ProgramData Admin)",
            ],
        ),
        "uniget" => (
            [
                "UniGetUI Config",
                "Cấu hình UniGetUI",
                "UniGetUI 配置",
                "UniGetUI 設定",
                "UniGetUI 설정",
                "Configuración de UniGetUI",
                "Configuration UniGetUI",
                "UniGetUI-Konfiguration",
            ],
            "AppData",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "localsend" => (
            [
                "LocalSend Config",
                "Cấu hình LocalSend",
                "LocalSend 配置",
                "LocalSend 設定",
                "LocalSend 설정",
                "Configuración de LocalSend",
                "Configuration LocalSend",
                "LocalSend-Konfiguration",
            ],
            "AppData",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "sticky_notes" => (
            [
                "Windows Sticky Notes",
                "Ghi chú Windows (Sticky Notes)",
                "Windows 便笺 (Sticky Notes)",
                "Windows 付箋 (Sticky Notes)",
                "Windows 스티커 메모",
                "Notas rápidas (Sticky Notes)",
                "Pense-bête Windows (Sticky Notes)",
                "Windows Kurznotizen (Sticky Notes)",
            ],
            "AppData",
            [
                "copy back",
                "chép trả lại",
                "复制恢复",
                "書き戻し",
                "복사 복원",
                "copiar de vuelta",
                "recopier",
                "zurückkopieren",
            ],
        ),
        "licenses" => (
            [
                "Windows & Office Activation Info",
                "Thông tin bản quyền Windows & Office",
                "Windows 与 Office 激活信息",
                "Windows / Office ライセンス情報",
                "Windows 및 Office 정품 인증 정보",
                "Info de activación Windows y Office",
                "Infos d'activation Windows et Office",
                "Windows & Office Aktivierungsinfo",
            ],
            "Licenses",
            [
                "reference only",
                "chỉ tham khảo",
                "仅供参考",
                "参照のみ",
                "참조 전용",
                "solo referencia",
                "référence seule",
                "nur Referenz",
            ],
        ),
        _ => return None,
    };

    Some(BuiltinItemText {
        short_name: pick(lang, name_row),
        category: category_label(lang, cat_key),
        restore_note: pick(lang, note_row),
    })
}

pub fn category_label(lang: Lang, cat: &str) -> &str {
    let row = match cat {
        "Apps" => [
            "Apps",
            "Ứng dụng",
            "应用",
            "アプリ",
            "앱",
            "Apps",
            "Apps",
            "Apps",
        ],
        "User Folders" => [
            "User Folders",
            "Thư mục",
            "用户文件夹",
            "ユーザー",
            "사용자 폴더",
            "Carpetas",
            "Dossiers",
            "Benutzerordner",
        ],
        "Browsers" => [
            "Browsers",
            "Trình duyệt",
            "浏览器",
            "ブラウザ",
            "브라우저",
            "Navegadores",
            "Navigateurs",
            "Browser",
        ],
        "Gaming" => [
            "Gaming",
            "Trò chơi",
            "游戏",
            "ゲーム",
            "게임",
            "Juegos",
            "Jeux",
            "Spiele",
        ],
        "System" => [
            "System",
            "Hệ thống",
            "系统",
            "システム",
            "시스템",
            "Sistema",
            "Système",
            "System",
        ],
        "Network" => [
            "Network",
            "Mạng",
            "网络",
            "ネットワーク",
            "네트워크",
            "Red",
            "Réseau",
            "Netzwerk",
        ],
        "Dev" => [
            "Dev",
            "Lập trình",
            "开发",
            "開発",
            "개발",
            "Desarrollo",
            "Dév",
            "Entwicklung",
        ],
        "AppData" => [
            "AppData",
            "AppData",
            "应用数据",
            "AppData",
            "AppData",
            "AppData",
            "AppData",
            "AppData",
        ],
        "Licenses" => [
            "Licenses",
            "Bản quyền",
            "许可证",
            "ライセンス",
            "라이선스",
            "Licencias",
            "Licences",
            "Lizenzen",
        ],
        "Custom" => [
            "Custom",
            "Tùy chỉnh",
            "自定义",
            "カスタム",
            "사용자 지정",
            "Personalizado",
            "Perso",
            "Benutzerdef.",
        ],
        _ => return cat,
    };
    pick(lang, row)
}

// ═══════════════════════════════════════════════════════════════════════════
// Parameterized Formatters
// ═══════════════════════════════════════════════════════════════════════════

pub fn fmt_appdata_btn(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("+ AppData ({count})..."),
        Lang::Vi => format!("+ AppData ({count})..."),
        Lang::Zh => format!("+ 应用数据 ({count})..."),
        Lang::Ja => format!("+ AppData ({count})..."),
        Lang::Ko => format!("+ AppData ({count})..."),
        Lang::Es => format!("+ AppData ({count})..."),
        Lang::Fr => format!("+ AppData ({count})..."),
        Lang::De => format!("+ AppData ({count})..."),
    }
}

pub fn fmt_custom_btn(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("+ Custom Paths ({count})..."),
        Lang::Vi => format!("+ Đường dẫn riêng ({count})..."),
        Lang::Zh => format!("+ 自定义路径 ({count})..."),
        Lang::Ja => format!("+ カスタムパス ({count})..."),
        Lang::Ko => format!("+ 사용자 경로 ({count})..."),
        Lang::Es => format!("+ Rutas propias ({count})..."),
        Lang::Fr => format!("+ Chemins perso ({count})..."),
        Lang::De => format!("+ Eigene Pfade ({count})..."),
    }
}

pub fn fmt_reinstall_btn(lang: Lang, selected: usize, total: usize) -> String {
    match lang {
        Lang::En => format!("Reinstall Apps ({selected}/{total})..."),
        Lang::Vi => format!("Cài lại app ({selected}/{total})..."),
        Lang::Zh => format!("重装应用 ({selected}/{total})..."),
        Lang::Ja => format!("アプリ再導入 ({selected}/{total})..."),
        Lang::Ko => format!("앱 재설치 ({selected}/{total})..."),
        Lang::Es => format!("Reinstalar apps ({selected}/{total})..."),
        Lang::Fr => format!("Réinstaller apps ({selected}/{total})..."),
        Lang::De => format!("Apps installieren ({selected}/{total})..."),
    }
}

pub fn fmt_backup_summary(
    lang: Lang,
    total: usize,
    builtin: usize,
    appdata: usize,
    custom: usize,
    mode_lbl: &str,
) -> String {
    match lang {
        Lang::En => format!(
            "{total} selected ({builtin} built-in, {appdata} AppData, {custom} custom)  |  Mode: {mode_lbl}"
        ),
        Lang::Vi => format!(
            "Đã chọn {total} ({builtin} có sẵn, {appdata} AppData, {custom} tùy chỉnh)  |  Chế độ: {mode_lbl}"
        ),
        Lang::Zh => format!(
            "已选 {total} 项 ({builtin} 内置, {appdata} AppData, {custom} 自定义)  |  模式: {mode_lbl}"
        ),
        Lang::Ja => format!(
            "{total} 件選択 ({builtin} 標準, {appdata} AppData, {custom} カスタム)  |  モード: {mode_lbl}"
        ),
        Lang::Ko => format!(
            "{total}개 선택 ({builtin} 기본, {appdata} AppData, {custom} 사용자)  |  모드: {mode_lbl}"
        ),
        Lang::Es => format!(
            "{total} selec. ({builtin} integr., {appdata} AppData, {custom} pers.)  |  Modo: {mode_lbl}"
        ),
        Lang::Fr => format!(
            "{total} sélect. ({builtin} intégrés, {appdata} AppData, {custom} perso)  |  Mode : {mode_lbl}"
        ),
        Lang::De => format!(
            "{total} gewählt ({builtin} Standard, {appdata} AppData, {custom} eigen)  |  Modus: {mode_lbl}"
        ),
    }
}

pub fn fmt_restore_summary(lang: Lang, count: usize, snap_name: &str, encrypted: bool) -> String {
    let enc_tag = if encrypted {
        tr(lang, K::EncryptedTag)
    } else {
        ""
    };
    match lang {
        Lang::En => format!("{count} item(s) selected from {snap_name}{enc_tag}"),
        Lang::Vi => format!("Đã chọn {count} mục từ {snap_name}{enc_tag}"),
        Lang::Zh => format!("已从 {snap_name}{enc_tag} 选择 {count} 项"),
        Lang::Ja => format!("{snap_name}{enc_tag} から {count} 件選択"),
        Lang::Ko => format!("{snap_name}{enc_tag}에서 {count}개 선택됨"),
        Lang::Es => format!("{count} elemento(s) de {snap_name}{enc_tag}"),
        Lang::Fr => format!("{count} élément(s) de {snap_name}{enc_tag}"),
        Lang::De => format!("{count} Element(e) aus {snap_name}{enc_tag}"),
    }
}

pub fn fmt_scope_level(lang: Lang, level: u8) -> String {
    match lang {
        Lang::En => format!("level {level}"),
        Lang::Vi => format!("cấp {level}"),
        Lang::Zh => format!("第 {level} 级"),
        Lang::Ja => format!("階層 {level}"),
        Lang::Ko => format!("{level}단계"),
        Lang::Es => format!("nivel {level}"),
        Lang::Fr => format!("niveau {level}"),
        Lang::De => format!("Ebene {level}"),
    }
}

pub fn fmt_scope_selected(lang: Lang, picked: usize, total: usize, base: &str) -> String {
    match lang {
        Lang::En => format!("[{picked}/{total} selected] {base}"),
        Lang::Vi => format!("[đã chọn {picked}/{total}] {base}"),
        Lang::Zh => format!("[已选 {picked}/{total}] {base}"),
        Lang::Ja => format!("[{picked}/{total} 選択] {base}"),
        Lang::Ko => format!("[{picked}/{total} 선택] {base}"),
        Lang::Es => format!("[{picked}/{total} selec.] {base}"),
        Lang::Fr => format!("[{picked}/{total} sélect.] {base}"),
        Lang::De => format!("[{picked}/{total} gewählt] {base}"),
    }
}

pub fn fmt_scope_partial(lang: Lang, base: &str) -> String {
    match lang {
        Lang::En => format!("[partial] {base}"),
        Lang::Vi => format!("[một phần] {base}"),
        Lang::Zh => format!("[部分] {base}"),
        Lang::Ja => format!("[一部] {base}"),
        Lang::Ko => format!("[일부] {base}"),
        Lang::Es => format!("[parcial] {base}"),
        Lang::Fr => format!("[partiel] {base}"),
        Lang::De => format!("[teilweise] {base}"),
    }
}

pub fn fmt_scope_subitems(lang: Lang, picked: usize, total: usize, base: &str) -> String {
    match lang {
        Lang::En => format!("[{picked}/{total} sub-items] {base}"),
        Lang::Vi => format!("[{picked}/{total} mục con] {base}"),
        Lang::Zh => format!("[{picked}/{total} 子项] {base}"),
        Lang::Ja => format!("[{picked}/{total} サブ項目] {base}"),
        Lang::Ko => format!("[하위 {picked}/{total}] {base}"),
        Lang::Es => format!("[{picked}/{total} subelem.] {base}"),
        Lang::Fr => format!("[{picked}/{total} sous-élém.] {base}"),
        Lang::De => format!("[{picked}/{total} Unterel.] {base}"),
    }
}

pub fn fmt_scope_partial_subitems(lang: Lang, base: &str) -> String {
    match lang {
        Lang::En => format!("[partial sub-items] {base}"),
        Lang::Vi => format!("[chọn một phần mục con] {base}"),
        Lang::Zh => format!("[部分子项] {base}"),
        Lang::Ja => format!("[一部サブ項目] {base}"),
        Lang::Ko => format!("[일부 하위 항목] {base}"),
        Lang::Es => format!("[subelem. parciales] {base}"),
        Lang::Fr => format!("[sous-élém. partiels] {base}"),
        Lang::De => format!("[Unterel. teilweise] {base}"),
    }
}

pub fn fmt_badge_files(lang: Lang, files: usize, truncated: bool, size: &str) -> String {
    let plus = if truncated { "+" } else { "" };
    match lang {
        Lang::En => format!("{files}{plus} files, {plus}{size}"),
        Lang::Vi => format!("{files}{plus} tệp, {plus}{size}"),
        Lang::Zh => format!("{files}{plus} 个文件, {plus}{size}"),
        Lang::Ja => format!("{files}{plus} 件, {plus}{size}"),
        Lang::Ko => format!("{files}{plus}개 파일, {plus}{size}"),
        Lang::Es => format!("{files}{plus} arch., {plus}{size}"),
        Lang::Fr => format!("{files}{plus} fich., {plus}{size}"),
        Lang::De => format!("{files}{plus} Dat., {plus}{size}"),
    }
}

pub fn fmt_trace_ext_one_type(lang: Lang, ext: &str) -> String {
    let base = tr(lang, K::TraceOneDataType);
    format!(".{ext} · {base}")
}

pub fn fmt_custom_entries(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("{count} custom entries"),
        Lang::Vi => format!("{count} dòng tùy chỉnh"),
        Lang::Zh => format!("{count} 条自定义记录"),
        Lang::Ja => format!("{count} 件のカスタム項目"),
        Lang::Ko => format!("사용자 항목 {count}개"),
        Lang::Es => format!("{count} entradas propias"),
        Lang::Fr => format!("{count} entrées perso"),
        Lang::De => format!("{count} eigene Einträge"),
    }
}

pub fn fmt_ext_label(lang: Lang, name: &str, short_id: &str) -> String {
    let tag = match lang {
        Lang::En => "Ext",
        Lang::Vi => "Tiện ích",
        Lang::Zh => "扩展",
        Lang::Ja => "拡張",
        Lang::Ko => "확장",
        Lang::Es => "Ext",
        Lang::Fr => "Ext",
        Lang::De => "Erw",
    };
    format!("[{tag}] {name} ({short_id})")
}

pub fn fmt_folder_label(lang: Lang, name: &str) -> String {
    let tag = match lang {
        Lang::En => "Folder",
        Lang::Vi => "Thư mục",
        Lang::Zh => "文件夹",
        Lang::Ja => "フォルダ",
        Lang::Ko => "폴더",
        Lang::Es => "Carpeta",
        Lang::Fr => "Dossier",
        Lang::De => "Ordner",
    };
    format!("[{tag}] {name}")
}

pub fn fmt_profile_label(lang: Lang, prof: &str) -> String {
    match lang {
        Lang::En => format!("Profile: {prof}"),
        Lang::Vi => format!("Hồ sơ: {prof}"),
        Lang::Zh => format!("配置文件: {prof}"),
        Lang::Ja => format!("プロファイル: {prof}"),
        Lang::Ko => format!("프로필: {prof}"),
        Lang::Es => format!("Perfil: {prof}"),
        Lang::Fr => format!("Profil : {prof}"),
        Lang::De => format!("Profil: {prof}"),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn fmt_combo_snapshot(
    lang: Lang,
    encrypted: bool,
    display_name: &str,
    items_count: usize,
    size: &str,
    username: &str,
    hostname: &str,
    date: &str,
) -> String {
    let lock_tag = if encrypted {
        tr(lang, K::LockedTag)
    } else {
        ""
    };
    let items_txt = match lang {
        Lang::En => format!("{items_count} items"),
        Lang::Vi => format!("{items_count} mục"),
        Lang::Zh => format!("{items_count} 项"),
        Lang::Ja => format!("{items_count} 項目"),
        Lang::Ko => format!("{items_count}개 항목"),
        Lang::Es => format!("{items_count} elem."),
        Lang::Fr => format!("{items_count} élém."),
        Lang::De => format!("{items_count} Elem."),
    };
    format!("{lock_tag}{display_name}  —  {items_txt}, {size}, {username}@{hostname} ({date})")
}

pub fn fmt_pkg_count_note(lang: Lang, total: usize, w: usize, s: usize, c: usize) -> String {
    match lang {
        Lang::En => format!("{total} pkg(s) (W:{w}, S:{s}, C:{c})"),
        Lang::Vi => format!("{total} gói (W:{w}, S:{s}, C:{c})"),
        Lang::Zh => format!("{total} 个包 (W:{w}, S:{s}, C:{c})"),
        Lang::Ja => format!("{total} 個 (W:{w}, S:{s}, C:{c})"),
        Lang::Ko => format!("{total}개 패키지 (W:{w}, S:{s}, C:{c})"),
        Lang::Es => format!("{total} paq. (W:{w}, S:{s}, C:{c})"),
        Lang::Fr => format!("{total} paq. (W:{w}, S:{s}, C:{c})"),
        Lang::De => format!("{total} Pak. (W:{w}, S:{s}, C:{c})"),
    }
}

pub fn fmt_encrypted_subdir(lang: Lang, subdir: &str) -> String {
    match lang {
        Lang::En => format!("{subdir} (encrypted)"),
        Lang::Vi => format!("{subdir} (đã mã hóa)"),
        Lang::Zh => format!("{subdir} (已加密)"),
        Lang::Ja => format!("{subdir} (暗号化)"),
        Lang::Ko => format!("{subdir} (암호화됨)"),
        Lang::Es => format!("{subdir} (cifrado)"),
        Lang::Fr => format!("{subdir} (chiffré)"),
        Lang::De => format!("{subdir} (verschlüsselt)"),
    }
}

pub fn fmt_cli_tools_status(lang: Lang, wg: &str, sc_st: &str, ch_st: &str) -> String {
    match lang {
        Lang::En => {
            format!("CLI Tools:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
        Lang::Vi => {
            format!("Công cụ CLI:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
        Lang::Zh => {
            format!("CLI 工具:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
        Lang::Ja => {
            format!("CLI ツール:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
        Lang::Ko => {
            format!("CLI 도구:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
        Lang::Es => format!(
            "Herramientas CLI:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}"
        ),
        Lang::Fr => {
            format!("Outils CLI :  Winget : {wg}   |   Scoop : {sc_st}   |   Chocolatey : {ch_st}")
        }
        Lang::De => {
            format!("CLI-Tools:  Winget: {wg}   |   Scoop: {sc_st}   |   Chocolatey: {ch_st}")
        }
    }
}

pub fn fmt_confirm_backup(lang: Lang, total: usize, dir: &str, mode_desc: &str) -> String {
    match lang {
        Lang::En => format!("Back up {total} selected item(s) to:\n\n{dir}\n\nMode: {mode_desc}\nProceed?"),
        Lang::Vi => format!("Sao lưu {total} mục đã chọn tới:\n\n{dir}\n\nChế độ: {mode_desc}\nTiếp tục?"),
        Lang::Zh => format!("将选中的 {total} 项备份至:\n\n{dir}\n\n模式: {mode_desc}\n是否继续?"),
        Lang::Ja => format!("選択した {total} 項目を次にバックアップします:\n\n{dir}\n\nモード: {mode_desc}\n続行しますか?"),
        Lang::Ko => format!("선택한 {total}개 항목을 다음 위치에 백업할까요?\n\n{dir}\n\n모드: {mode_desc}\n계속하시겠습니까?"),
        Lang::Es => format!("¿Respaldar {total} elemento(s) en:\n\n{dir}\n\nModo: {mode_desc}\n¿Continuar?"),
        Lang::Fr => format!("Sauvegarder {total} élément(s) vers :\n\n{dir}\n\nMode : {mode_desc}\nContinuer ?"),
        Lang::De => format!("{total} ausgewählte(s) Element(e) sichern nach:\n\n{dir}\n\nModus: {mode_desc}\nFortfahren?"),
    }
}

pub fn fmt_log_starting_backup(lang: Lang, total: usize, mode_desc: &str, dir: &str) -> String {
    match lang {
        Lang::En => format!("=== Starting backup ({total} items, {mode_desc}) -> {dir} ==="),
        Lang::Vi => format!("=== Bắt đầu sao lưu ({total} mục, {mode_desc}) -> {dir} ==="),
        Lang::Zh => format!("=== 开始备份 ({total} 项, {mode_desc}) -> {dir} ==="),
        Lang::Ja => format!("=== バックアップ開始 ({total} 項目, {mode_desc}) -> {dir} ==="),
        Lang::Ko => format!("=== 백업 시작 ({total}개 항목, {mode_desc}) -> {dir} ==="),
        Lang::Es => format!("=== Iniciando respaldo ({total} elem., {mode_desc}) -> {dir} ==="),
        Lang::Fr => format!("=== Démarrage sauvegarde ({total} élém., {mode_desc}) -> {dir} ==="),
        Lang::De => format!("=== Starte Sicherung ({total} Elem., {mode_desc}) -> {dir} ==="),
    }
}

pub fn fmt_unlock_snap_prompt(lang: Lang, snap_name: &str) -> String {
    match lang {
        Lang::En => format!("Enter password for protected snapshot '{snap_name}':"),
        Lang::Vi => format!("Nhập mật khẩu cho bản sao lưu '{snap_name}':"),
        Lang::Zh => format!("输入受保护快照“{snap_name}”的密码:"),
        Lang::Ja => format!("保護されたスナップショット '{snap_name}' のパスワードを入力:"),
        Lang::Ko => format!("보호된 스냅샷 '{snap_name}'의 암호를 입력하세요:"),
        Lang::Es => format!("Introduce la contraseña para la copia '{snap_name}':"),
        Lang::Fr => format!("Mot de passe pour l'instantané « {snap_name} » :"),
        Lang::De => format!("Passwort für geschützten Schnappschuss '{snap_name}' eingeben:"),
    }
}

pub fn fmt_log_starting_restore(lang: Lang, count: usize, dir: &str) -> String {
    match lang {
        Lang::En => format!("=== Starting restore ({count} items) from {dir} ==="),
        Lang::Vi => format!("=== Bắt đầu khôi phục ({count} mục) từ {dir} ==="),
        Lang::Zh => format!("=== 开始恢复 ({count} 项) 从 {dir} ==="),
        Lang::Ja => format!("=== 復元開始 ({count} 項目) <- {dir} ==="),
        Lang::Ko => format!("=== 복원 시작 ({count}개 항목) <- {dir} ==="),
        Lang::Es => format!("=== Iniciando restauración ({count} elem.) desde {dir} ==="),
        Lang::Fr => format!("=== Démarrage restauration ({count} élém.) depuis {dir} ==="),
        Lang::De => format!("=== Starte Wiederherstellung ({count} Elem.) aus {dir} ==="),
    }
}

pub fn fmt_edit_target_prompt(lang: Lang, label: &str) -> String {
    match lang {
        Lang::En => format!("Target path on C: for '{label}':"),
        Lang::Vi => format!("Đường dẫn đích trên C: cho '{label}':"),
        Lang::Zh => format!("“{label}”在 C 盘的目标路径:"),
        Lang::Ja => format!("'{label}' の C: 上の復元先パス:"),
        Lang::Ko => format!("'{label}'의 C: 대상 경로:"),
        Lang::Es => format!("Ruta de destino en C: para '{label}':"),
        Lang::Fr => format!("Chemin cible sur C: pour « {label} » :"),
        Lang::De => format!("Zielpfad auf C: für '{label}':"),
    }
}

pub fn fmt_log_updated_target(lang: Lang, path: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Updated target path -> {path}"),
        Lang::Vi => format!("[OK] Đã cập nhật đường dẫn đích -> {path}"),
        Lang::Zh => format!("[OK] 已更新目标路径 -> {path}"),
        Lang::Ja => format!("[OK] 復元先パスを更新しました -> {path}"),
        Lang::Ko => format!("[OK] 대상 경로 업데이트됨 -> {path}"),
        Lang::Es => format!("[OK] Ruta de destino actualizada -> {path}"),
        Lang::Fr => format!("[OK] Chemin cible mis à jour -> {path}"),
        Lang::De => format!("[OK] Zielpfad aktualisiert -> {path}"),
    }
}

pub fn fmt_confirm_delete_item(lang: Lang, item_name: &str) -> String {
    match lang {
        Lang::En => format!(
            "Permanently delete '{item_name}' from this snapshot?\n\nThis removes its backed-up files on disk and updates backup_manifest.json."
        ),
        Lang::Vi => format!(
            "Xóa vĩnh viễn '{item_name}' khỏi bản sao lưu này?\n\nThao tác sẽ xóa các tệp đã sao lưu trên ổ đĩa và cập nhật backup_manifest.json."
        ),
        Lang::Zh => format!(
            "确定从此快照永久删除“{item_name}”吗？\n\n这会删除磁盘上的备份文件并更新 backup_manifest.json。"
        ),
        Lang::Ja => format!(
            "このスナップショットから '{item_name}' を完全に削除しますか?\n\nディスク上のファイルが削除され、backup_manifest.json が更新されます。"
        ),
        Lang::Ko => format!(
            "이 스냅샷에서 '{item_name}'을(를) 영구 삭제할까요?\n\n디스크의 백업 파일이 삭제되고 backup_manifest.json이 업데이트됩니다."
        ),
        Lang::Es => format!(
            "¿Eliminar permanentemente '{item_name}' de esta copia?\n\nSe borrarán sus archivos del disco y se actualizará backup_manifest.json."
        ),
        Lang::Fr => format!(
            "Supprimer définitivement « {item_name} » de cet instantané ?\n\nCela supprime les fichiers du disque et met à jour backup_manifest.json."
        ),
        Lang::De => format!(
            "'{item_name}' dauerhaft aus diesem Schnappschuss löschen?\n\nDateien auf der Festplatte werden entfernt und backup_manifest.json aktualisiert."
        ),
    }
}

pub fn fmt_log_deleted_item(lang: Lang, item_name: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Deleted '{item_name}' from snapshot"),
        Lang::Vi => format!("[OK] Đã xóa '{item_name}' khỏi bản sao lưu"),
        Lang::Zh => format!("[OK] 已从快照删除“{item_name}”"),
        Lang::Ja => format!("[OK] スナップショットから '{item_name}' を削除しました"),
        Lang::Ko => format!("[OK] 스냅샷에서 '{item_name}' 삭제됨"),
        Lang::Es => format!("[OK] '{item_name}' eliminado de la copia"),
        Lang::Fr => format!("[OK] « {item_name} » supprimé de l'instantané"),
        Lang::De => format!("[OK] '{item_name}' aus Schnappschuss gelöscht"),
    }
}

pub fn fmt_encrypt_snap_prompt(lang: Lang, snap_name: &str) -> String {
    match lang {
        Lang::En => format!("Set a password to compress & AES-256 encrypt '{snap_name}':"),
        Lang::Vi => format!("Đặt mật khẩu để nén & mã hóa AES-256 '{snap_name}':"),
        Lang::Zh => format!("设置密码以压缩并使用 AES-256 加密“{snap_name}”:"),
        Lang::Ja => format!("'{snap_name}' を圧縮・AES-256 暗号化するパスワードを設定:"),
        Lang::Ko => format!("'{snap_name}'을(를) 압축 및 AES-256 암호화할 암호 설정:"),
        Lang::Es => format!("Fija una contraseña para comprimir y cifrar '{snap_name}':"),
        Lang::Fr => format!("Définir un mot de passe pour chiffrer « {snap_name} » :"),
        Lang::De => format!("Passwort zum Komprimieren & Verschlüsseln von '{snap_name}':"),
    }
}

pub fn fmt_decrypt_snap_prompt(lang: Lang, snap_name: &str) -> String {
    match lang {
        Lang::En => format!("Enter password to decrypt '{snap_name}' back to plain folders:"),
        Lang::Vi => format!("Nhập mật khẩu để giải mã '{snap_name}' về thư mục thường:"),
        Lang::Zh => format!("输入密码将“{snap_name}”解密为普通文件夹:"),
        Lang::Ja => format!("'{snap_name}' を通常フォルダへ復号するパスワードを入力:"),
        Lang::Ko => format!("'{snap_name}'을(를) 일반 폴더로 복호화할 암호 입력:"),
        Lang::Es => format!("Introduce la contraseña para descifrar '{snap_name}':"),
        Lang::Fr => format!("Mot de passe pour déchiffrer « {snap_name} » en dossiers clairs :"),
        Lang::De => format!("Passwort zum Entschlüsseln von '{snap_name}' in normale Ordner:"),
    }
}

pub fn fmt_confirm_delete_snap(lang: Lang, dir: &str) -> String {
    match lang {
        Lang::En => format!("Permanently delete the entire snapshot folder?\n\n{dir}\n\nThis cannot be undone."),
        Lang::Vi => format!("Xóa vĩnh viễn toàn bộ thư mục bản sao lưu?\n\n{dir}\n\nKhông thể hoàn tác."),
        Lang::Zh => format!("确定永久删除整个快照文件夹吗？\n\n{dir}\n\n此操作不可撤销。"),
        Lang::Ja => format!("このスナップショットフォルダ全体を完全に削除しますか?\n\n{dir}\n\n元に戻せません。"),
        Lang::Ko => format!("전체 스냅샷 폴더를 영구 삭제할까요?\n\n{dir}\n\n되돌릴 수 없습니다."),
        Lang::Es => format!("¿Eliminar permanentemente toda la carpeta de respaldo?\n\n{dir}\n\nNo se puede deshacer."),
        Lang::Fr => format!("Supprimer définitivement tout le dossier d'instantané ?\n\n{dir}\n\nAction irréversible."),
        Lang::De => format!("Gesamten Schnappschuss-Ordner dauerhaft löschen?\n\n{dir}\n\nDies kann nicht rückgängig gemacht werden."),
    }
}

pub fn fmt_log_deleted_snap(lang: Lang, dir: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Deleted snapshot: {dir}"),
        Lang::Vi => format!("[OK] Đã xóa bản sao lưu: {dir}"),
        Lang::Zh => format!("[OK] 已删除快照: {dir}"),
        Lang::Ja => format!("[OK] スナップショットを削除しました: {dir}"),
        Lang::Ko => format!("[OK] 스냅샷 삭제됨: {dir}"),
        Lang::Es => format!("[OK] Copia eliminada: {dir}"),
        Lang::Fr => format!("[OK] Instantané supprimé : {dir}"),
        Lang::De => format!("[OK] Schnappschuss gelöscht: {dir}"),
    }
}

pub fn fmt_auto_scheduled_msg(lang: Lang, msg: &str, target: &str, cfg_path: &str) -> String {
    match lang {
        Lang::En => format!("{msg}\n\nTarget: {target}\nConfig: {cfg_path}"),
        Lang::Vi => format!("{msg}\n\nĐích: {target}\nCấu hình: {cfg_path}"),
        Lang::Zh => format!("{msg}\n\n目标: {target}\n配置: {cfg_path}"),
        Lang::Ja => format!("{msg}\n\n保存先: {target}\n設定: {cfg_path}"),
        Lang::Ko => format!("{msg}\n\n대상: {target}\n설정: {cfg_path}"),
        Lang::Es => format!("{msg}\n\nDestino: {target}\nConfig.: {cfg_path}"),
        Lang::Fr => format!("{msg}\n\nCible : {target}\nConfig. : {cfg_path}"),
        Lang::De => format!("{msg}\n\nZiel: {target}\nKonfig: {cfg_path}"),
    }
}

pub fn fmt_sched_ok_log(lang: Lang, msg: &str, cfg_path: &str) -> String {
    match lang {
        Lang::En => format!("[OK] {msg} (config: {cfg_path})"),
        Lang::Vi => format!("[OK] {msg} (cấu hình: {cfg_path})"),
        Lang::Zh => format!("[OK] {msg} (配置: {cfg_path})"),
        Lang::Ja => format!("[OK] {msg} (設定: {cfg_path})"),
        Lang::Ko => format!("[OK] {msg} (설정: {cfg_path})"),
        Lang::Es => format!("[OK] {msg} (config.: {cfg_path})"),
        Lang::Fr => format!("[OK] {msg} (config. : {cfg_path})"),
        Lang::De => format!("[OK] {msg} (Konfig: {cfg_path})"),
    }
}

pub fn fmt_scheduled_task(lang: Lang, freq_lbl: &str, time: Option<&str>) -> String {
    match (lang, time) {
        (Lang::En, None) => format!("Scheduled: {freq_lbl}"),
        (Lang::En, Some(t)) => format!("Scheduled: {freq_lbl} at {t}"),
        (Lang::Vi, None) => format!("Đã đặt lịch: {freq_lbl}"),
        (Lang::Vi, Some(t)) => format!("Đã đặt lịch: {freq_lbl} lúc {t}"),
        (Lang::Zh, None) => format!("已计划: {freq_lbl}"),
        (Lang::Zh, Some(t)) => format!("已计划: {freq_lbl} {t}"),
        (Lang::Ja, None) => format!("設定済み: {freq_lbl}"),
        (Lang::Ja, Some(t)) => format!("設定済み: {freq_lbl} {t}"),
        (Lang::Ko, None) => format!("예약됨: {freq_lbl}"),
        (Lang::Ko, Some(t)) => format!("예약됨: {freq_lbl} {t}"),
        (Lang::Es, None) => format!("Programado: {freq_lbl}"),
        (Lang::Es, Some(t)) => format!("Programado: {freq_lbl} a las {t}"),
        (Lang::Fr, None) => format!("Planifié : {freq_lbl}"),
        (Lang::Fr, Some(t)) => format!("Planifié : {freq_lbl} à {t}"),
        (Lang::De, None) => format!("Geplant: {freq_lbl}"),
        (Lang::De, Some(t)) => format!("Geplant: {freq_lbl} um {t}"),
    }
}

pub fn fmt_sched_active(lang: Lang, status: &str, next_run: &str) -> String {
    match lang {
        Lang::En => format!("Schedule: Active ({status}) | Next run: {next_run}"),
        Lang::Vi => format!("Lịch trình: Đang bật ({status}) | Chạy tiếp: {next_run}"),
        Lang::Zh => format!("计划任务: 已启用 ({status}) | 下次运行: {next_run}"),
        Lang::Ja => format!("スケジュール: 有効 ({status}) | 次回実行: {next_run}"),
        Lang::Ko => format!("예약: 활성 ({status}) | 다음 실행: {next_run}"),
        Lang::Es => format!("Programación: Activa ({status}) | Próxima: {next_run}"),
        Lang::Fr => format!("Planification : Active ({status}) | Prochaine : {next_run}"),
        Lang::De => format!("Zeitplan: Aktiv ({status}) | Nächster Lauf: {next_run}"),
    }
}

pub fn fmt_auto_summary(
    lang: Lang,
    iso: &str,
    mode: &str,
    dir: &str,
    size: &str,
    pruned: usize,
) -> String {
    match lang {
        Lang::En => format!("[{iso}] Auto-backup ({mode}) -> {dir} ({size}, {pruned} pruned)"),
        Lang::Vi => format!("[{iso}] Sao lưu tự động ({mode}) -> {dir} ({size}, đã dọn {pruned})"),
        Lang::Zh => format!("[{iso}] 自动备份 ({mode}) -> {dir} ({size}, 已清理 {pruned} 份)"),
        Lang::Ja => format!("[{iso}] 自動バックアップ ({mode}) -> {dir} ({size}, {pruned} 件整理)"),
        Lang::Ko => format!("[{iso}] 자동 백업 ({mode}) -> {dir} ({size}, {pruned}개 정리)"),
        Lang::Es => format!("[{iso}] Respaldo auto ({mode}) -> {dir} ({size}, {pruned} depurados)"),
        Lang::Fr => format!("[{iso}] Sauvegarde auto ({mode}) -> {dir} ({size}, {pruned} purgés)"),
        Lang::De => {
            format!("[{iso}] Auto-Sicherung ({mode}) -> {dir} ({size}, {pruned} bereinigt)")
        }
    }
}

pub fn fmt_err_invalid_hour(lang: Lang, raw: &str) -> String {
    match lang {
        Lang::En => format!("Invalid hour in '{raw}'"),
        Lang::Vi => format!("Giờ không hợp lệ trong '{raw}'"),
        Lang::Zh => format!("“{raw}”中的小时无效"),
        Lang::Ja => format!("'{raw}' の時が無効です"),
        Lang::Ko => format!("'{raw}'의 시간이 잘못되었습니다"),
        Lang::Es => format!("Hora no válida en '{raw}'"),
        Lang::Fr => format!("Heure invalide dans « {raw} »"),
        Lang::De => format!("Ungültige Stunde in '{raw}'"),
    }
}

pub fn fmt_err_invalid_minute(lang: Lang, raw: &str) -> String {
    match lang {
        Lang::En => format!("Invalid minute in '{raw}'"),
        Lang::Vi => format!("Phút không hợp lệ trong '{raw}'"),
        Lang::Zh => format!("“{raw}”中的分钟无效"),
        Lang::Ja => format!("'{raw}' の分が無効です"),
        Lang::Ko => format!("'{raw}'의 분이 잘못되었습니다"),
        Lang::Es => format!("Minuto no válido en '{raw}'"),
        Lang::Fr => format!("Minute invalide dans « {raw} »"),
        Lang::De => format!("Ungültige Minute in '{raw}'"),
    }
}

pub fn fmt_prog_backing_up(lang: Lang, item: &str) -> String {
    match lang {
        Lang::En => format!("Backing up: {item}"),
        Lang::Vi => format!("Đang sao lưu: {item}"),
        Lang::Zh => format!("正在备份: {item}"),
        Lang::Ja => format!("バックアップ中: {item}"),
        Lang::Ko => format!("백업 중: {item}"),
        Lang::Es => format!("Respaldando: {item}"),
        Lang::Fr => format!("Sauvegarde : {item}"),
        Lang::De => format!("Sichere: {item}"),
    }
}

pub fn fmt_prog_copying(lang: Lang, item: &str) -> String {
    match lang {
        Lang::En => format!("Copying: {item}"),
        Lang::Vi => format!("Đang sao chép: {item}"),
        Lang::Zh => format!("正在复制: {item}"),
        Lang::Ja => format!("コピー中: {item}"),
        Lang::Ko => format!("복사 중: {item}"),
        Lang::Es => format!("Copiando: {item}"),
        Lang::Fr => format!("Copie : {item}"),
        Lang::De => format!("Kopiere: {item}"),
    }
}

pub fn fmt_prog_applying(lang: Lang, item: &str) -> String {
    match lang {
        Lang::En => format!("Applying: {item}"),
        Lang::Vi => format!("Đang áp dụng: {item}"),
        Lang::Zh => format!("正在恢复: {item}"),
        Lang::Ja => format!("適用中: {item}"),
        Lang::Ko => format!("적용 중: {item}"),
        Lang::Es => format!("Aplicando: {item}"),
        Lang::Fr => format!("Application : {item}"),
        Lang::De => format!("Wende an: {item}"),
    }
}

pub fn fmt_summary_created(lang: Lang, created_iso: &str) -> String {
    match lang {
        Lang::En => format!("Backup created: {created_iso}"),
        Lang::Vi => format!("Thời gian tạo: {created_iso}"),
        Lang::Zh => format!("备份创建时间: {created_iso}"),
        Lang::Ja => format!("バックアップ作成日時: {created_iso}"),
        Lang::Ko => format!("백업 생성 시간: {created_iso}"),
        Lang::Es => format!("Respaldo creado: {created_iso}"),
        Lang::Fr => format!("Sauvegarde créée : {created_iso}"),
        Lang::De => format!("Sicherung erstellt: {created_iso}"),
    }
}

pub fn fmt_summary_mode(lang: Lang, incremental: bool, encrypted: bool) -> String {
    let base = if incremental {
        tr(lang, K::ModeLabelInc)
    } else {
        tr(lang, K::ModeLabelSnap)
    };
    let enc = if encrypted {
        match lang {
            Lang::En => " + AES-256-GCM Encrypted",
            Lang::Vi => " + Mã hóa AES-256-GCM",
            Lang::Zh => " + AES-256-GCM 加密",
            Lang::Ja => " + AES-256-GCM 暗号化",
            Lang::Ko => " + AES-256-GCM 암호화",
            Lang::Es => " + Cifrado AES-256-GCM",
            Lang::Fr => " + Chiffré AES-256-GCM",
            Lang::De => " + AES-256-GCM verschlüsselt",
        }
    } else {
        ""
    };
    match lang {
        Lang::En => format!("Mode: {base}{enc}"),
        Lang::Vi => format!("Chế độ: {base}{enc}"),
        Lang::Zh => format!("模式: {base}{enc}"),
        Lang::Ja => format!("モード: {base}{enc}"),
        Lang::Ko => format!("모드: {base}{enc}"),
        Lang::Es => format!("Modo: {base}{enc}"),
        Lang::Fr => format!("Mode : {base}{enc}"),
        Lang::De => format!("Modus: {base}{enc}"),
    }
}

pub fn fmt_summary_machine(lang: Lang, host: &str, user: &str) -> String {
    match lang {
        Lang::En => format!("Machine: {host}  User: {user}"),
        Lang::Vi => format!("Máy: {host}  Người dùng: {user}"),
        Lang::Zh => format!("计算机: {host}  用户: {user}"),
        Lang::Ja => format!("PC: {host}  ユーザー: {user}"),
        Lang::Ko => format!("컴퓨터: {host}  사용자: {user}"),
        Lang::Es => format!("Equipo: {host}  Usuario: {user}"),
        Lang::Fr => format!("Machine : {host}  Utilisateur : {user}"),
        Lang::De => format!("Rechner: {host}  Benutzer: {user}"),
    }
}

pub fn fmt_summary_dest(lang: Lang, dest: &str) -> String {
    match lang {
        Lang::En => format!("Destination: {dest}"),
        Lang::Vi => format!("Đích lưu: {dest}"),
        Lang::Zh => format!("目标路径: {dest}"),
        Lang::Ja => format!("保存先: {dest}"),
        Lang::Ko => format!("저장 위치: {dest}"),
        Lang::Es => format!("Destino: {dest}"),
        Lang::Fr => format!("Destination : {dest}"),
        Lang::De => format!("Ziel: {dest}"),
    }
}

pub fn fmt_log_encrypted_files(lang: Lang, files: usize, raw: &str, arch: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Encrypted {files} file(s): {raw} -> {arch}"),
        Lang::Vi => format!("[OK] Đã mã hóa {files} tệp: {raw} -> {arch}"),
        Lang::Zh => format!("[OK] 已加密 {files} 个文件: {raw} -> {arch}"),
        Lang::Ja => format!("[OK] {files} ファイルを暗号化: {raw} -> {arch}"),
        Lang::Ko => format!("[OK] {files}개 파일 암호화됨: {raw} -> {arch}"),
        Lang::Es => format!("[OK] Cifrado(s) {files} archivo(s): {raw} -> {arch}"),
        Lang::Fr => format!("[OK] {files} fichier(s) chiffré(s) : {raw} -> {arch}"),
        Lang::De => format!("[OK] {files} Datei(en) verschlüsselt: {raw} -> {arch}"),
    }
}

pub fn fmt_backup_finished_msg(lang: Lang, dir: &str, size: &str, encrypted: bool) -> String {
    let prot = if encrypted {
        match lang {
            Lang::En => "\nProtection: Compressed + AES-256-GCM Encrypted",
            Lang::Vi => "\nBảo vệ: Nén + Mã hóa AES-256-GCM",
            Lang::Zh => "\n保护方式: 压缩 + AES-256-GCM 加密",
            Lang::Ja => "\n保護: 圧縮 + AES-256-GCM 暗号化",
            Lang::Ko => "\n보호: 압축 + AES-256-GCM 암호화",
            Lang::Es => "\nProtección: Comprimido + AES-256-GCM",
            Lang::Fr => "\nProtection : Compressé + AES-256-GCM",
            Lang::De => "\nSchutz: Komprimiert + AES-256-GCM",
        }
    } else {
        ""
    };
    match lang {
        Lang::En => format!("Backup finished!\n\nLocation: {dir}\nTotal size: {size}{prot}"),
        Lang::Vi => format!("Sao lưu hoàn tất!\n\nVị trí: {dir}\nTổng dung lượng: {size}{prot}"),
        Lang::Zh => format!("备份完成!\n\n位置: {dir}\n总大小: {size}{prot}"),
        Lang::Ja => format!("バックアップが完了しました!\n\n場所: {dir}\n合計サイズ: {size}{prot}"),
        Lang::Ko => format!("백업이 완료되었습니다!\n\n위치: {dir}\n전체 크기: {size}{prot}"),
        Lang::Es => {
            format!("¡Respaldo finalizado!\n\nUbicación: {dir}\nTamaño total: {size}{prot}")
        }
        Lang::Fr => {
            format!("Sauvegarde terminée !\n\nEmplacement : {dir}\nTaille totale : {size}{prot}")
        }
        Lang::De => format!("Sicherung abgeschlossen!\n\nOrt: {dir}\nGesamtgröße: {size}{prot}"),
    }
}

pub fn fmt_log_backup_complete(lang: Lang, size: &str) -> String {
    match lang {
        Lang::En => format!("=== Backup Complete ({size}) ==="),
        Lang::Vi => format!("=== Sao lưu hoàn tất ({size}) ==="),
        Lang::Zh => format!("=== 备份完成 ({size}) ==="),
        Lang::Ja => format!("=== バックアップ完了 ({size}) ==="),
        Lang::Ko => format!("=== 백업 완료 ({size}) ==="),
        Lang::Es => format!("=== Respaldo completado ({size}) ==="),
        Lang::Fr => format!("=== Sauvegarde terminée ({size}) ==="),
        Lang::De => format!("=== Sicherung abgeschlossen ({size}) ==="),
    }
}

pub fn fmt_log_backup_failed(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("[ERR] Backup failed: {err}"),
        Lang::Vi => format!("[ERR] Sao lưu thất bại: {err}"),
        Lang::Zh => format!("[ERR] 备份失败: {err}"),
        Lang::Ja => format!("[ERR] バックアップ失敗: {err}"),
        Lang::Ko => format!("[ERR] 백업 실패: {err}"),
        Lang::Es => format!("[ERR] Error en respaldo: {err}"),
        Lang::Fr => format!("[ERR] Échec sauvegarde : {err}"),
        Lang::De => format!("[ERR] Sicherung fehlgeschlagen: {err}"),
    }
}

pub fn fmt_msg_backup_failed(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("Backup failed:\n{err}"),
        Lang::Vi => format!("Sao lưu thất bại:\n{err}"),
        Lang::Zh => format!("备份失败:\n{err}"),
        Lang::Ja => format!("バックアップ失敗:\n{err}"),
        Lang::Ko => format!("백업 실패:\n{err}"),
        Lang::Es => format!("Error en el respaldo:\n{err}"),
        Lang::Fr => format!("Échec de la sauvegarde :\n{err}"),
        Lang::De => format!("Sicherung fehlgeschlagen:\n{err}"),
    }
}

pub fn fmt_log_decrypted_files(lang: Lang, files: usize, raw: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Decrypted {files} file(s) ({raw})"),
        Lang::Vi => format!("[OK] Đã giải mã {files} tệp ({raw})"),
        Lang::Zh => format!("[OK] 已解密 {files} 个文件 ({raw})"),
        Lang::Ja => format!("[OK] {files} ファイルを復号 ({raw})"),
        Lang::Ko => format!("[OK] {files}개 파일 복호화됨 ({raw})"),
        Lang::Es => format!("[OK] Descifrado(s) {files} archivo(s) ({raw})"),
        Lang::Fr => format!("[OK] {files} fichier(s) déchiffré(s) ({raw})"),
        Lang::De => format!("[OK] {files} Datei(en) entschlüsselt ({raw})"),
    }
}

pub fn fmt_log_decrypt_failed(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("[ERR] Decryption failed: {err}"),
        Lang::Vi => format!("[ERR] Giải mã thất bại: {err}"),
        Lang::Zh => format!("[ERR] 解密失败: {err}"),
        Lang::Ja => format!("[ERR] 復号失敗: {err}"),
        Lang::Ko => format!("[ERR] 복호화 실패: {err}"),
        Lang::Es => format!("[ERR] Error al descifrar: {err}"),
        Lang::Fr => format!("[ERR] Échec déchiffrement : {err}"),
        Lang::De => format!("[ERR] Entschlüsselung fehlgeschlagen: {err}"),
    }
}

pub fn fmt_msg_decrypt_failed(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("Could not unlock snapshot:\n{err}"),
        Lang::Vi => format!("Không thể mở khóa bản sao lưu:\n{err}"),
        Lang::Zh => format!("无法解锁快照:\n{err}"),
        Lang::Ja => format!("スナップショットを復号できませんでした:\n{err}"),
        Lang::Ko => format!("스냅샷을 잠금 해제할 수 없습니다:\n{err}"),
        Lang::Es => format!("No se pudo desbloquear la copia:\n{err}"),
        Lang::Fr => format!("Impossible de déverrouiller l'instantané :\n{err}"),
        Lang::De => format!("Schnappschuss konnte nicht entsperrt werden:\n{err}"),
    }
}

pub fn fmt_snap_crypto_progress(lang: Lang, encrypt: bool) -> String {
    let op = if encrypt {
        tr(lang, K::OpEncrypting)
    } else {
        tr(lang, K::OpUnlocking)
    };
    match lang {
        Lang::En => format!("{op} snapshot..."),
        Lang::Vi => format!("{op} bản sao lưu..."),
        Lang::Zh => format!("{op}快照..."),
        Lang::Ja => format!("スナップショットを{op}..."),
        Lang::Ko => format!("스냅샷 {op}..."),
        Lang::Es => format!("{op} copia..."),
        Lang::Fr => format!("{op} de l'instantané..."),
        Lang::De => format!("{op} des Schnappschusses..."),
    }
}

pub fn fmt_snap_crypto_log(lang: Lang, encrypt: bool, dir: &str) -> String {
    let op = if encrypt {
        tr(lang, K::OpEncrypting)
    } else {
        tr(lang, K::OpUnlocking)
    };
    match lang {
        Lang::En => format!("[...] {op} snapshot {dir}..."),
        Lang::Vi => format!("[...] {op} bản sao lưu {dir}..."),
        Lang::Zh => format!("[...] {op}快照 {dir}..."),
        Lang::Ja => format!("[...] {dir} を{op}..."),
        Lang::Ko => format!("[...] 스냅샷 {dir} {op}..."),
        Lang::Es => format!("[...] {op} copia {dir}..."),
        Lang::Fr => format!("[...] {op} de l'instantané {dir}..."),
        Lang::De => format!("[...] {op} von {dir}..."),
    }
}

pub fn fmt_snap_encrypted_msg(lang: Lang, files: usize, raw: &str, arch: &str) -> String {
    match lang {
        Lang::En => format!("Snapshot encrypted ({files} files: {raw} -> {arch})."),
        Lang::Vi => format!("Đã mã hóa bản sao lưu ({files} tệp: {raw} -> {arch})."),
        Lang::Zh => format!("快照已加密 ({files} 个文件: {raw} -> {arch})。"),
        Lang::Ja => format!("スナップショットを暗号化しました ({files} 件: {raw} -> {arch})。"),
        Lang::Ko => format!("스냅샷 암호화됨 ({files}개 파일: {raw} -> {arch})."),
        Lang::Es => format!("Copia cifrada ({files} archivos: {raw} -> {arch})."),
        Lang::Fr => format!("Instantané chiffré ({files} fichiers : {raw} -> {arch})."),
        Lang::De => format!("Schnappschuss verschlüsselt ({files} Dateien: {raw} -> {arch})."),
    }
}

pub fn fmt_snap_unlocked_msg(lang: Lang, files: usize, raw: &str) -> String {
    match lang {
        Lang::En => format!("Snapshot unlocked to plain folders ({files} files, {raw})."),
        Lang::Vi => format!("Đã giải mã bản sao lưu về thư mục thường ({files} tệp, {raw})."),
        Lang::Zh => format!("已将快照解密为普通文件夹 ({files} 个文件, {raw})。"),
        Lang::Ja => format!("スナップショットを通常フォルダに復号しました ({files} 件, {raw})。"),
        Lang::Ko => format!("스냅샷이 일반 폴더로 잠금 해제되었습니다 ({files}개 파일, {raw})."),
        Lang::Es => format!("Copia desbloqueada a carpetas normales ({files} archivos, {raw})."),
        Lang::Fr => format!("Instantané déchiffré en dossiers clairs ({files} fichiers, {raw})."),
        Lang::De => format!("Schnappschuss in normale Ordner entsperrt ({files} Dateien, {raw})."),
    }
}

pub fn fmt_restore_warning_text(
    lang: Lang,
    snap_name: &str,
    count: usize,
    admin_items: &[&str],
    is_admin: bool,
) -> String {
    let mut warn = match lang {
        Lang::En => format!(
            "Apply {count} selected item(s) from '{snap_name}' back onto drive C:?\n\n\
             WARNING: Existing files/settings at target locations will be overwritten."
        ),
        Lang::Vi => format!(
            "Áp dụng {count} mục đã chọn từ '{snap_name}' về ổ C:?\n\n\
             CẢNH BÁO: Các tệp và cài đặt hiện có tại đích sẽ bị ghi đè."
        ),
        Lang::Zh => format!(
            "将“{snap_name}”中选中的 {count} 项恢复到 C 盘吗？\n\n\
             警告: 目标位置的现有文件和设置将被覆盖。"
        ),
        Lang::Ja => format!(
            "'{snap_name}' から選択した {count} 項目を C: に適用しますか?\n\n\
             警告: 復元先の既存ファイル・設定は上書きされます。"
        ),
        Lang::Ko => format!(
            "'{snap_name}'에서 선택한 {count}개 항목을 C: 드라이브에 복원할까요?\n\n\
             경고: 대상 위치의 기존 파일 및 설정을 덮어씁니다."
        ),
        Lang::Es => format!(
            "¿Aplicar {count} elemento(s) de '{snap_name}' en la unidad C:?\n\n\
             ADVERTENCIA: Se sobrescribirán los archivos y ajustes existentes."
        ),
        Lang::Fr => format!(
            "Appliquer {count} élément(s) de « {snap_name} » sur le lecteur C: ?\n\n\
             ATTENTION : Les fichiers et réglages existants seront écrasés."
        ),
        Lang::De => format!(
            "{count} ausgewählte(s) Element(e) aus '{snap_name}' auf Laufwerk C: anwenden?\n\n\
             WARNUNG: Vorhandene Dateien und Einstellungen werden überschrieben."
        ),
    };
    if !admin_items.is_empty() && !is_admin {
        let admin_note = match lang {
            Lang::En => "\n\nNOTE: Not running as Administrator — these items may fail:\n- ",
            Lang::Vi => {
                "\n\nLƯU Ý: Chưa chạy với quyền Quản trị viên (Admin) — các mục sau có thể lỗi:\n- "
            }
            Lang::Zh => "\n\n注意: 未以管理员身份运行 — 以下项目可能失败:\n- ",
            Lang::Ja => {
                "\n\n注意: 管理者権限で実行していないため、次の項目は失敗する可能性があります:\n- "
            }
            Lang::Ko => {
                "\n\n참고: 관리자 권한으로 실행 중이 아니므로 다음 항목이 실패할 수 있습니다:\n- "
            }
            Lang::Es => {
                "\n\nNOTA: Sin permisos de Administrador — estos elementos pueden fallar:\n- "
            }
            Lang::Fr => "\n\nNOTE : Sans droits Administrateur, ces éléments peuvent échouer :\n- ",
            Lang::De => {
                "\n\nHINWEIS: Ohne Administratorrechte können folgende Elemente fehlschlagen:\n- "
            }
        };
        warn.push_str(admin_note);
        warn.push_str(&admin_items.join("\n- "));
    }
    warn
}

pub fn fmt_copy_summary(
    lang: Lang,
    prefix: &str,
    files: usize,
    size: &str,
    unchanged: usize,
    errors: &[String],
) -> (bool, String) {
    let summary = if unchanged > 0 {
        match lang {
            Lang::En => format!("{prefix} ({files} files, {size}; {unchanged} unchanged)"),
            Lang::Vi => format!("{prefix} ({files} tệp, {size}; {unchanged} không đổi)"),
            Lang::Zh => format!("{prefix} ({files} 个文件, {size}; {unchanged} 个未更改)"),
            Lang::Ja => format!("{prefix} ({files} 件, {size}; {unchanged} 件変更なし)"),
            Lang::Ko => format!("{prefix} ({files}개 파일, {size}; {unchanged}개 변경 없음)"),
            Lang::Es => format!("{prefix} ({files} arch., {size}; {unchanged} sin cambios)"),
            Lang::Fr => format!("{prefix} ({files} fich., {size} ; {unchanged} inchangés)"),
            Lang::De => format!("{prefix} ({files} Dat., {size}; {unchanged} unverändert)"),
        }
    } else {
        match lang {
            Lang::En => format!("{prefix} ({files} files, {size})"),
            Lang::Vi => format!("{prefix} ({files} tệp, {size})"),
            Lang::Zh => format!("{prefix} ({files} 个文件, {size})"),
            Lang::Ja => format!("{prefix} ({files} 件, {size})"),
            Lang::Ko => format!("{prefix} ({files}개 파일, {size})"),
            Lang::Es => format!("{prefix} ({files} arch., {size})"),
            Lang::Fr => format!("{prefix} ({files} fich., {size})"),
            Lang::De => format!("{prefix} ({files} Dat., {size})"),
        }
    };

    if errors.is_empty() {
        (true, summary)
    } else {
        let err_count = errors.len();
        let first = &errors[0];
        let full = match lang {
            Lang::En => format!("{summary} [{err_count} errors, e.g. {first}]"),
            Lang::Vi => format!("{summary} [{err_count} lỗi, vd. {first}]"),
            Lang::Zh => format!("{summary} [{err_count} 个错误, 例如 {first}]"),
            Lang::Ja => format!("{summary} [{err_count} 件のエラー, 例: {first}]"),
            Lang::Ko => format!("{summary} [{err_count}개 오류, 예: {first}]"),
            Lang::Es => format!("{summary} [{err_count} errores, ej. {first}]"),
            Lang::Fr => format!("{summary} [{err_count} erreurs, ex. {first}]"),
            Lang::De => format!("{summary} [{err_count} Fehler, z. B. {first}]"),
        };
        (false, full)
    }
}

pub fn fmt_copy_rw_summary(
    lang: Lang,
    prefix: &str,
    files: usize,
    size: &str,
    unchanged: usize,
    errors: &[String],
) -> (bool, String) {
    if errors.is_empty() {
        return fmt_copy_summary(lang, prefix, files, size, unchanged, errors);
    }
    let (_, base) = fmt_copy_summary(lang, prefix, files, size, unchanged, &[]);
    let err_count = errors.len();
    let first = &errors[0];
    let full = match lang {
        Lang::En => format!("{base} [{err_count} read/write errors, e.g. {first}]"),
        Lang::Vi => format!("{base} [{err_count} lỗi đọc/ghi, vd. {first}]"),
        Lang::Zh => format!("{base} [{err_count} 个读写错误, 例如 {first}]"),
        Lang::Ja => format!("{base} [{err_count} 件の読み書きエラー, 例: {first}]"),
        Lang::Ko => format!("{base} [{err_count}개 읽기/쓰기 오류, 예: {first}]"),
        Lang::Es => format!("{base} [{err_count} errores de lectura/escritura, ej. {first}]"),
        Lang::Fr => format!("{base} [{err_count} erreurs lecture/écriture, ex. {first}]"),
        Lang::De => format!("{base} [{err_count} Lese-/Schreibfehler, z. B. {first}]"),
    };
    (false, full)
}

pub fn fmt_restored_to(lang: Lang, path: &str) -> String {
    match lang {
        Lang::En => format!("restored to {path}"),
        Lang::Vi => format!("đã khôi phục tới {path}"),
        Lang::Zh => format!("已恢复到 {path}"),
        Lang::Ja => format!("{path} に復元済み"),
        Lang::Ko => format!("{path}(으)로 복원됨"),
        Lang::Es => format!("restaurado en {path}"),
        Lang::Fr => format!("restauré vers {path}"),
        Lang::De => format!("wiederhergestellt nach {path}"),
    }
}

pub fn fmt_backed_up_profiles(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("backed up {n} profile(s)"),
        Lang::Vi => format!("đã sao lưu {n} hồ sơ"),
        Lang::Zh => format!("已备份 {n} 个配置"),
        Lang::Ja => format!("{n} 件のプロファイルをバックアップ"),
        Lang::Ko => format!("{n}개 프로필 백업됨"),
        Lang::Es => format!("respaldado(s) {n} perfil(es)"),
        Lang::Fr => format!("{n} profil(s) sauvegardé(s)"),
        Lang::De => format!("{n} Profil(e) gesichert"),
    }
}

pub fn fmt_process_running(lang: Lang, exe: &str) -> String {
    match lang {
        Lang::En => format!("{exe} is running -- close browser and retry this item"),
        Lang::Vi => format!("{exe} đang chạy -- hãy đóng trình duyệt rồi thử lại mục này"),
        Lang::Zh => format!("{exe} 正在运行 -- 请关闭浏览器后重试此项"),
        Lang::Ja => format!("{exe} が実行中です -- ブラウザを閉じて再試行してください"),
        Lang::Ko => format!("{exe}가 실행 중입니다 -- 브라우저를 닫고 다시 시도하세요"),
        Lang::Es => format!("{exe} está en ejecución -- cierra el navegador y reintenta"),
        Lang::Fr => format!("{exe} est actif -- fermez le navigateur et réessayez"),
        Lang::De => format!("{exe} läuft -- Browser schließen und erneut versuchen"),
    }
}

pub fn fmt_cannot_create_dir(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("cannot create User Data dir: {err}"),
        Lang::Vi => format!("không thể tạo thư mục User Data: {err}"),
        Lang::Zh => format!("无法创建 User Data 目录: {err}"),
        Lang::Ja => format!("User Data フォルダを作成できません: {err}"),
        Lang::Ko => format!("User Data 폴더를 생성할 수 없음: {err}"),
        Lang::Es => format!("no se puede crear carpeta User Data: {err}"),
        Lang::Fr => format!("impossible de créer User Data : {err}"),
        Lang::De => format!("User Data-Ordner kann nicht erstellt werden: {err}"),
    }
}

pub fn fmt_apps_reg_count(lang: Lang, count: &str) -> String {
    match lang {
        Lang::En => format!("{count} registry apps"),
        Lang::Vi => format!("{count} ứng dụng registry"),
        Lang::Zh => format!("{count} 个注册表应用"),
        Lang::Ja => format!("{count} 件のレジストリアプリ"),
        Lang::Ko => format!("레지스트리 앱 {count}개"),
        Lang::Es => format!("{count} apps del registro"),
        Lang::Fr => format!("{count} apps registre"),
        Lang::De => format!("{count} Registry-Apps"),
    }
}

pub fn fmt_apps_partial_export(lang: Lang, notes: &str, err: &str) -> String {
    match lang {
        Lang::En => format!("partial export ({notes}): {err}"),
        Lang::Vi => format!("xuất một phần ({notes}): {err}"),
        Lang::Zh => format!("部分导出 ({notes}): {err}"),
        Lang::Ja => format!("一部エクスポート ({notes}): {err}"),
        Lang::Ko => format!("일부 내보내기 ({notes}): {err}"),
        Lang::Es => format!("exportación parcial ({notes}): {err}"),
        Lang::Fr => format!("export partiel ({notes}) : {err}"),
        Lang::De => format!("Teilexport ({notes}): {err}"),
    }
}

pub fn fmt_apps_exported(lang: Lang, notes: &str) -> String {
    match lang {
        Lang::En => format!("exported {notes}"),
        Lang::Vi => format!("đã xuất {notes}"),
        Lang::Zh => format!("已导出 {notes}"),
        Lang::Ja => format!("エクスポート済み: {notes}"),
        Lang::Ko => format!("내보냄: {notes}"),
        Lang::Es => format!("exportado: {notes}"),
        Lang::Fr => format!("exporté : {notes}"),
        Lang::De => format!("exportiert: {notes}"),
    }
}

pub fn fmt_pkg_install_log(lang: Lang, idx: usize, total: usize, src: &str, id: &str) -> String {
    match lang {
        Lang::En => format!("    [{idx}/{total}] {src} install {id} ..."),
        Lang::Vi => format!("    [{idx}/{total}] {src} đang cài {id} ..."),
        Lang::Zh => format!("    [{idx}/{total}] {src} 正在安装 {id} ..."),
        Lang::Ja => format!("    [{idx}/{total}] {src} インストール中: {id} ..."),
        Lang::Ko => format!("    [{idx}/{total}] {src} 설치 중: {id} ..."),
        Lang::Es => format!("    [{idx}/{total}] {src} instalando {id} ..."),
        Lang::Fr => format!("    [{idx}/{total}] {src} installation de {id} ..."),
        Lang::De => format!("    [{idx}/{total}] {src} installiere {id} ..."),
    }
}

pub fn fmt_pkg_installed(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("installed {count} package(s)"),
        Lang::Vi => format!("đã cài {count} gói"),
        Lang::Zh => format!("已安装 {count} 个软件包"),
        Lang::Ja => format!("{count} 個のパッケージをインストールしました"),
        Lang::Ko => format!("{count}개 패키지 설치됨"),
        Lang::Es => format!("instalado(s) {count} paquete(s)"),
        Lang::Fr => format!("{count} paquet(s) installé(s)"),
        Lang::De => format!("{count} Paket(e) installiert"),
    }
}

pub fn fmt_pkg_failed(lang: Lang, ok: usize, total: usize, failed: &str) -> String {
    match lang {
        Lang::En => format!("installed {ok}/{total}; failed or missing CLI: {failed}"),
        Lang::Vi => format!("đã cài {ok}/{total}; lỗi hoặc thiếu CLI: {failed}"),
        Lang::Zh => format!("已安装 {ok}/{total}; 失败或缺少 CLI: {failed}"),
        Lang::Ja => format!("{ok}/{total} インストール; 失敗または CLI 不足: {failed}"),
        Lang::Ko => format!("{ok}/{total} 설치됨; 실패 또는 CLI 없음: {failed}"),
        Lang::Es => format!("instalados {ok}/{total}; falló o falta CLI: {failed}"),
        Lang::Fr => format!("{ok}/{total} installés ; échec ou CLI manquant : {failed}"),
        Lang::De => format!("{ok}/{total} installiert; fehlgeschlagen/CLI fehlt: {failed}"),
    }
}

pub fn fmt_store_exported(lang: Lang, count: &str) -> String {
    match lang {
        Lang::En => format!("exported {count} Store packages"),
        Lang::Vi => format!("đã xuất {count} gói Microsoft Store"),
        Lang::Zh => format!("已导出 {count} 个 Store 应用包"),
        Lang::Ja => format!("{count} 個の Store アプリを出力"),
        Lang::Ko => format!("Store 패키지 {count}개 내보냄"),
        Lang::Es => format!("exportados {count} paquetes de Store"),
        Lang::Fr => format!("{count} paquets Store exportés"),
        Lang::De => format!("{count} Store-Pakete exportiert"),
    }
}

pub fn fmt_env_exported(lang: Lang, count: &str) -> String {
    match lang {
        Lang::En => format!("exported {count} user env vars + system env vars"),
        Lang::Vi => format!("đã xuất {count} biến môi trường user + biến hệ thống"),
        Lang::Zh => format!("已导出 {count} 个用户环境变量及系统环境变量"),
        Lang::Ja => format!("{count} 個のユーザー環境変数 + システム環境変数を出力"),
        Lang::Ko => format!("사용자 환경 변수 {count}개 + 시스템 환경 변수 내보냄"),
        Lang::Es => format!("exportadas {count} vars de usuario + vars de sistema"),
        Lang::Fr => format!("{count} vars utilisateur + vars système exportées"),
        Lang::De => format!("{count} Benutzer- & Systemvariablen exportiert"),
    }
}

pub fn fmt_env_read_err(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("cannot read User_EnvVars.json: {err}"),
        Lang::Vi => format!("không thể đọc User_EnvVars.json: {err}"),
        Lang::Zh => format!("无法读取 User_EnvVars.json: {err}"),
        Lang::Ja => format!("User_EnvVars.json を読めません: {err}"),
        Lang::Ko => format!("User_EnvVars.json을 읽을 수 없음: {err}"),
        Lang::Es => format!("no se puede leer User_EnvVars.json: {err}"),
        Lang::Fr => format!("impossible de lire User_EnvVars.json : {err}"),
        Lang::De => format!("User_EnvVars.json nicht lesbar: {err}"),
    }
}

pub fn fmt_env_json_err(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("invalid User_EnvVars.json: {err}"),
        Lang::Vi => format!("tệp User_EnvVars.json không hợp lệ: {err}"),
        Lang::Zh => format!("无效的 User_EnvVars.json: {err}"),
        Lang::Ja => format!("無効な User_EnvVars.json です: {err}"),
        Lang::Ko => format!("잘못된 User_EnvVars.json: {err}"),
        Lang::Es => format!("User_EnvVars.json no válido: {err}"),
        Lang::Fr => format!("User_EnvVars.json invalide : {err}"),
        Lang::De => format!("ungültige User_EnvVars.json: {err}"),
    }
}

pub fn fmt_env_applied(lang: Lang, count: &str) -> String {
    match lang {
        Lang::En => format!("applied {count} user env var(s) (PATH merged)"),
        Lang::Vi => format!("đã áp dụng {count} biến môi trường user (đã gộp PATH)"),
        Lang::Zh => format!("已应用 {count} 个用户环境变量 (已合并 PATH)"),
        Lang::Ja => format!("{count} 個のユーザー環境変数を適用 (PATH 結合済み)"),
        Lang::Ko => format!("사용자 환경 변수 {count}개 적용됨 (PATH 병합)"),
        Lang::Es => format!("aplicadas {count} vars de entorno (PATH combinado)"),
        Lang::Fr => format!("{count} variable(s) appliquée(s) (PATH fusionné)"),
        Lang::De => format!("{count} Benutzer-Umgebungsvariable(n) angewendet (PATH)"),
    }
}

pub fn fmt_hosts_admin_fail(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("failed (run as Administrator): {err}"),
        Lang::Vi => format!("thất bại (hãy chạy bằng quyền Admin): {err}"),
        Lang::Zh => format!("失败 (请以管理员身份运行): {err}"),
        Lang::Ja => format!("失敗 (管理者として実行してください): {err}"),
        Lang::Ko => format!("실패 (관리자 권한으로 실행하세요): {err}"),
        Lang::Es => format!("falló (ejecuta como Administrador): {err}"),
        Lang::Fr => format!("échec (exécuter en tant qu'Admin) : {err}"),
        Lang::De => format!("fehlgeschlagen (als Admin ausführen): {err}"),
    }
}

pub fn fmt_reg_exported(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("exported {n} registry files"),
        Lang::Vi => format!("đã xuất {n} tệp registry"),
        Lang::Zh => format!("已导出 {n} 个注册表文件"),
        Lang::Ja => format!("{n} 個のレジストリファイルを出力"),
        Lang::Ko => format!("레지스트리 파일 {n}개 내보냄"),
        Lang::Es => format!("exportados {n} archivos de registro"),
        Lang::Fr => format!("{n} fichiers de registre exportés"),
        Lang::De => format!("{n} Registrierungsdateien exportiert"),
    }
}

pub fn fmt_reg_imported(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("imported {n} .reg files"),
        Lang::Vi => format!("đã nhập {n} tệp .reg"),
        Lang::Zh => format!("已导入 {n} 个 .reg 文件"),
        Lang::Ja => format!("{n} 個の .reg ファイルをインポート"),
        Lang::Ko => format!(".reg 파일 {n}개 가져옴"),
        Lang::Es => format!("importados {n} archivos .reg"),
        Lang::Fr => format!("{n} fichiers .reg importés"),
        Lang::De => format!("{n} .reg-Dateien importiert"),
    }
}

pub fn fmt_reg_partial(lang: Lang, ok: usize, failed: &str) -> String {
    match lang {
        Lang::En => format!("imported {ok}; failed (likely needs Admin): {failed}"),
        Lang::Vi => format!("đã nhập {ok}; lỗi (thường cần quyền Admin): {failed}"),
        Lang::Zh => format!("已导入 {ok}; 失败 (可能需要管理员权限): {failed}"),
        Lang::Ja => format!("{ok} 件インポート; 失敗 (管理者権限が必要): {failed}"),
        Lang::Ko => format!("{ok}개 가져옴; 실패 (관리자 권한 필요): {failed}"),
        Lang::Es => format!("importados {ok}; falló (requiere Admin): {failed}"),
        Lang::Fr => format!("{ok} importés ; échec (Admin probable) : {failed}"),
        Lang::De => format!("{ok} importiert; fehlgeschlagen (Admin nötig): {failed}"),
    }
}

pub fn fmt_tasks_exported(lang: Lang, count: &str) -> String {
    match lang {
        Lang::En => format!("exported {count} custom task(s)"),
        Lang::Vi => format!("đã xuất {count} tác vụ tùy chỉnh"),
        Lang::Zh => format!("已导出 {count} 个自定义任务"),
        Lang::Ja => format!("{count} 個のカスタムタスクを出力"),
        Lang::Ko => format!("사용자 지정 작업 {count}개 내보냄"),
        Lang::Es => format!("exportadas {count} tareas personalizadas"),
        Lang::Fr => format!("{count} tâche(s) personnalisée(s) exportée(s)"),
        Lang::De => format!("{count} benutzerdefinierte Aufgabe(n) exportiert"),
    }
}

pub fn fmt_partial_export(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("partial export: {err}"),
        Lang::Vi => format!("xuất một phần: {err}"),
        Lang::Zh => format!("部分导出: {err}"),
        Lang::Ja => format!("一部エクスポート: {err}"),
        Lang::Ko => format!("일부 내보내기: {err}"),
        Lang::Es => format!("exportación parcial: {err}"),
        Lang::Fr => format!("export partiel : {err}"),
        Lang::De => format!("Teilexport: {err}"),
    }
}

pub fn fmt_wifi_exported(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("exported {n} WiFi profile(s) + keys"),
        Lang::Vi => format!("đã xuất {n} hồ sơ WiFi + mật khẩu"),
        Lang::Zh => format!("已导出 {n} 个 WiFi 配置与密码"),
        Lang::Ja => format!("{n} 件の WiFi プロファイルとキーを出力"),
        Lang::Ko => format!("WiFi 프로필 {n}개 + 키 내보냄"),
        Lang::Es => format!("exportados {n} perfiles WiFi + claves"),
        Lang::Fr => format!("{n} profil(s) WiFi + clés exportés"),
        Lang::De => format!("{n} WLAN-Profil(e) + Schlüssel exportiert"),
    }
}

pub fn fmt_wifi_imported(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("imported {n} WiFi profile(s)"),
        Lang::Vi => format!("đã nhập {n} hồ sơ WiFi"),
        Lang::Zh => format!("已导入 {n} 个 WiFi 配置"),
        Lang::Ja => format!("{n} 件の WiFi プロファイルをインポート"),
        Lang::Ko => format!("WiFi 프로필 {n}개 가져옴"),
        Lang::Es => format!("importados {n} perfiles WiFi"),
        Lang::Fr => format!("{n} profil(s) WiFi importés"),
        Lang::De => format!("{n} WLAN-Profil(e) importiert"),
    }
}

pub fn fmt_wifi_partial(lang: Lang, ok: usize, fail: usize) -> String {
    match lang {
        Lang::En => {
            format!("imported {ok} WiFi profile(s), {fail} failed (is WiFi adapter present?)")
        }
        Lang::Vi => format!("đã nhập {ok} hồ sơ WiFi, {fail} lỗi (máy có card WiFi không?)"),
        Lang::Zh => format!("已导入 {ok} 个 WiFi 配置，{fail} 个失败 (是否有无线网卡?)"),
        Lang::Ja => {
            format!("{ok} 件の WiFi をインポート、{fail} 件失敗 (WiFi アダプタはありますか?)")
        }
        Lang::Ko => format!("WiFi 프로필 {ok}개 가져옴, {fail}개 실패 (WiFi 어댑터 확인)"),
        Lang::Es => {
            format!("importados {ok} perfiles WiFi, {fail} fallaron (¿hay adaptador WiFi?)")
        }
        Lang::Fr => format!("{ok} profils WiFi importés, {fail} échoués (carte WiFi présente ?)"),
        Lang::De => {
            format!("{ok} WLAN-Profile importiert, {fail} fehlgeschlagen (WLAN-Adapter vorhanden?)")
        }
    }
}

pub fn fmt_editor_not_found(lang: Lang, name: &str) -> String {
    match lang {
        Lang::En => format!("{name} not found"),
        Lang::Vi => format!("không tìm thấy {name}"),
        Lang::Zh => format!("未找到 {name}"),
        Lang::Ja => format!("{name} が見つかりません"),
        Lang::Ko => format!("{name}을(를) 찾을 수 없음"),
        Lang::Es => format!("{name} no encontrado"),
        Lang::Fr => format!("{name} introuvable"),
        Lang::De => format!("{name} nicht gefunden"),
    }
}

pub fn fmt_editor_backed_up(lang: Lang, name: &str) -> String {
    match lang {
        Lang::En => format!("{name} config backed up"),
        Lang::Vi => format!("đã sao lưu cấu hình {name}"),
        Lang::Zh => format!("已备份 {name} 配置"),
        Lang::Ja => format!("{name} 設定をバックアップ"),
        Lang::Ko => format!("{name} 설정 백업됨"),
        Lang::Es => format!("config. de {name} respaldada"),
        Lang::Fr => format!("config {name} sauvegardée"),
        Lang::De => format!("{name}-Konfig gesichert"),
    }
}

pub fn fmt_editor_restored_ext(
    lang: Lang,
    name: &str,
    files: usize,
    ok: usize,
    fail: usize,
) -> String {
    match lang {
        Lang::En => {
            format!("{name} restored ({files} files, {ok} extensions installed, {fail} ext failed)")
        }
        Lang::Vi => format!("đã khôi phục {name} ({files} tệp, cài {ok} tiện ích, lỗi {fail})"),
        Lang::Zh => format!("已恢复 {name} ({files} 个文件, 已装 {ok} 个扩展, 失败 {fail} 个)"),
        Lang::Ja => format!("{name} を復元 ({files} 件, 拡張 {ok} 件導入, {fail} 件失敗)"),
        Lang::Ko => format!("{name} 복원됨 ({files}개 파일, 확장 {ok}개 설치, {fail}개 실패)"),
        Lang::Es => {
            format!("{name} restaurado ({files} arch., {ok} ext. instaladas, {fail} fallaron)")
        }
        Lang::Fr => format!("{name} restauré ({files} fich., {ok} ext. installées, {fail} échecs)"),
        Lang::De => {
            format!("{name} wiederhergestellt ({files} Dat., {ok} Erw. inst., {fail} fehlg.)")
        }
    }
}

pub fn fmt_editor_restored(lang: Lang, name: &str, files: usize) -> String {
    match lang {
        Lang::En => format!("{name} settings restored ({files} files)"),
        Lang::Vi => format!("đã khôi phục cài đặt {name} ({files} tệp)"),
        Lang::Zh => format!("已恢复 {name} 设置 ({files} 个文件)"),
        Lang::Ja => format!("{name} 設定を復元 ({files} 件)"),
        Lang::Ko => format!("{name} 설정 복원됨 ({files}개 파일)"),
        Lang::Es => format!("ajustes de {name} restaurados ({files} arch.)"),
        Lang::Fr => format!("paramètres {name} restaurés ({files} fich.)"),
        Lang::De => format!("{name}-Einstellungen wiederhergestellt ({files} Dat.)"),
    }
}

pub fn fmt_ref_only_path(lang: Lang, path: &str) -> String {
    let ref_only = tr(lang, K::RefOnly);
    format!("{ref_only} ({path})")
}

pub fn fmt_update_up_to_date(lang: Lang, current: &str, latest: &str) -> String {
    match lang {
        Lang::En => format!("You are already running the latest version (v{current}).\nLatest on GitHub: v{latest}"),
        Lang::Vi => format!("Bạn đang dùng phiên bản mới nhất (v{current}).\nBản mới nhất trên GitHub: v{latest}"),
        Lang::Zh => format!("当前已是最新版本 (v{current})。\nGitHub 最新版本: v{latest}"),
        Lang::Ja => format!("現在のバージョン (v{current}) は最新です。\nGitHub 最新版: v{latest}"),
        Lang::Ko => format!("현재 최신 버전(v{current})을 사용 중입니다.\nGitHub 최신 버전: v{latest}"),
        Lang::Es => format!("Ya estás usando la última versión (v{current}).\nÚltima en GitHub: v{latest}"),
        Lang::Fr => format!("Vous utilisez déjà la dernière version (v{current}).\nDernière sur GitHub : v{latest}"),
        Lang::De => format!("Sie verwenden bereits die neueste Version (v{current}).\nNeueste auf GitHub: v{latest}"),
    }
}

pub fn fmt_update_no_releases(lang: Lang, current: &str) -> String {
    format!("{}\n(v{current})", tr(lang, K::MsgNoReleasesYet))
}

pub fn fmt_update_available_prompt(
    lang: Lang,
    current: &str,
    latest: &str,
    release_name: &str,
    published_date: &str,
    notes_preview: &str,
) -> String {
    let date_suffix = if published_date.is_empty() {
        String::new()
    } else {
        format!(" ({published_date})")
    };
    let title_line = if release_name.is_empty()
        || release_name.eq_ignore_ascii_case(&format!("v{latest}"))
        || release_name == latest
    {
        format!("v{latest}{date_suffix}")
    } else {
        format!("{release_name} — v{latest}{date_suffix}")
    };
    let notes_block = if notes_preview.is_empty() {
        String::new()
    } else {
        format!("\n\n{notes_preview}")
    };
    match lang {
        Lang::En => format!(
            "A new portable version is available!\n\nCurrent: v{current}\nLatest: {title_line}{notes_block}\n\nDownload, verify SHA-256, update Rust Restore, and restart automatically?"
        ),
        Lang::Vi => format!(
            "Đã có phiên bản portable mới trên GitHub!\n\nHiện tại: v{current}\nMới nhất: {title_line}{notes_block}\n\nTải xuống, kiểm tra SHA-256, tự cập nhật và khởi động lại ngay?"
        ),
        Lang::Zh => format!(
            "GitHub 上有新的便携版可用！\n\n当前版本: v{current}\n最新版本: {title_line}{notes_block}\n\n是否立即下载、校验 SHA-256、更新并自动重启？"
        ),
        Lang::Ja => format!(
            "GitHub に新しいポータブル版があります！\n\n現在: v{current}\n最新: {title_line}{notes_block}\n\nダウンロードして SHA-256 を検証し、更新して自動再起動しますか？"
        ),
        Lang::Ko => format!(
            "GitHub에 새 포터블 버전이 있습니다!\n\n현재 버전: v{current}\n최신 버전: {title_line}{notes_block}\n\n지금 다운로드, SHA-256 검증 후 업데이트하고 자동으로 다시 시작할까요?"
        ),
        Lang::Es => format!(
            "¡Hay una nueva versión portable disponible!\n\nActual: v{current}\nÚltima: {title_line}{notes_block}\n\n¿Descargar, verificar SHA-256, actualizar y reiniciar automáticamente?"
        ),
        Lang::Fr => format!(
            "Une nouvelle version portable est disponible !\n\nActuelle : v{current}\nDernière : {title_line}{notes_block}\n\nTélécharger, vérifier SHA-256, mettre à jour et redémarrer automatiquement ?"
        ),
        Lang::De => format!(
            "Eine neue Portable-Version ist verfügbar!\n\nAktuell: v{current}\nNeu: {title_line}{notes_block}\n\nHerunterladen, SHA-256 prüfen, aktualisieren und automatisch neu starten?"
        ),
    }
}

pub fn fmt_update_check_failed(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("Could not check for updates on GitHub:\n\n{err}"),
        Lang::Vi => format!("Không thể kiểm tra bản cập nhật trên GitHub:\n\n{err}"),
        Lang::Zh => format!("无法检查 GitHub 更新:\n\n{err}"),
        Lang::Ja => format!("GitHub の更新確認に失敗しました:\n\n{err}"),
        Lang::Ko => format!("GitHub에서 업데이트를 확인하지 못했습니다:\n\n{err}"),
        Lang::Es => format!("No se pudo comprobar actualizaciones en GitHub:\n\n{err}"),
        Lang::Fr => format!("Impossible de vérifier les mises à jour sur GitHub :\n\n{err}"),
        Lang::De => format!("Update-Prüfung auf GitHub fehlgeschlagen:\n\n{err}"),
    }
}

pub fn fmt_update_applying_log(lang: Lang, tag: &str) -> String {
    match lang {
        Lang::En => format!("[Update] Downloading and verifying {tag} from GitHub..."),
        Lang::Vi => format!("[Cập nhật] Đang tải và xác minh {tag} từ GitHub..."),
        Lang::Zh => format!("[更新] 正在从 GitHub 下载并校验 {tag}..."),
        Lang::Ja => format!("[更新] GitHub から {tag} をダウンロードして検証中..."),
        Lang::Ko => format!("[업데이트] GitHub에서 {tag} 다운로드 및 검증 중..."),
        Lang::Es => format!("[Actualización] Descargando y verificando {tag} desde GitHub..."),
        Lang::Fr => {
            format!("[Mise à jour] Téléchargement et vérification de {tag} depuis GitHub...")
        }
        Lang::De => format!("[Update] Lade {tag} von GitHub herunter und prüfe..."),
    }
}

pub fn fmt_update_restarting_log(lang: Lang, tag: &str) -> String {
    match lang {
        Lang::En => format!("[OK] Update {tag} verified and staged. Restarting Rust Restore..."),
        Lang::Vi => {
            format!("[OK] Đã xác minh bản cập nhật {tag}. Đang khởi động lại Rust Restore...")
        }
        Lang::Zh => format!("[OK] 更新 {tag} 已校验并就绪。正在重启 Rust Restore..."),
        Lang::Ja => format!("[OK] 更新 {tag} の検証が完了しました。Rust Restore を再起動します..."),
        Lang::Ko => format!("[OK] 업데이트 {tag} 검증 완료. Rust Restore를 다시 시작합니다..."),
        Lang::Es => format!("[OK] Actualización {tag} verificada. Reiniciando Rust Restore..."),
        Lang::Fr => format!("[OK] Mise à jour {tag} vérifiée. Redémarrage de Rust Restore..."),
        Lang::De => {
            format!("[OK] Update {tag} geprüft und vorbereitet. Rust Restore wird neu gestartet...")
        }
    }
}

pub fn fmt_update_failed_msg(lang: Lang, err: &str) -> String {
    match lang {
        Lang::En => format!("Self-update failed (current executable was not modified):\n\n{err}"),
        Lang::Vi => format!("Tự cập nhật thất bại (tệp chạy hiện tại chưa bị thay đổi):\n\n{err}"),
        Lang::Zh => format!("自动更新失败（当前可执行文件未被修改）:\n\n{err}"),
        Lang::Ja => format!(
            "自己アップデートに失敗しました（現在の実行ファイルは変更されていません）:\n\n{err}"
        ),
        Lang::Ko => format!("자체 업데이트 실패(현재 실행 파일은 변경되지 않았습니다):\n\n{err}"),
        Lang::Es => {
            format!("Error al actualizar (el ejecutable actual no fue modificado):\n\n{err}")
        }
        Lang::Fr => {
            format!("Échec de la mise à jour (l'exécutable actuel n'a pas été modifié) :\n\n{err}")
        }
        Lang::De => {
            format!("Selbst-Update fehlgeschlagen (aktuelle Datei wurde nicht verändert):\n\n{err}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::SnapshotInfo;
    use crate::items::{build_builtin_items, EntryKind, Manifest, ManifestEntry};
    use crate::theme::CellTone;
    use std::collections::HashSet;

    #[test]
    fn eight_languages_roundtrip_and_unique() {
        assert_eq!(Lang::ALL.len(), 8);
        let mut codes = HashSet::new();
        let mut names = HashSet::new();
        for (idx, &lang) in Lang::ALL.iter().enumerate() {
            assert_eq!(lang.index(), idx);
            assert_eq!(Lang::from_index(idx), lang);
            assert!(codes.insert(lang.code()), "duplicate code {:?}", lang);
            assert!(
                names.insert(lang.native_name()),
                "duplicate name {:?}",
                lang
            );
            assert_eq!(Lang::from_code(lang.code()), Some(lang));
        }
        assert_eq!(Lang::from_code("vi-VN"), Some(Lang::Vi));
        assert_eq!(Lang::from_code("zh_CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("JA-jp"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("ko-KR"), Some(Lang::Ko));
        assert_eq!(Lang::from_code("es-ES"), Some(Lang::Es));
        assert_eq!(Lang::from_code("fr-FR"), Some(Lang::Fr));
        assert_eq!(Lang::from_code("de-DE"), Some(Lang::De));
        assert_eq!(Lang::from_code("xx"), None);
        assert_eq!(Lang::from_index(99), Lang::En);
    }

    #[test]
    fn win_langid_maps_supported_locales() {
        assert_eq!(lang_from_win_langid(0x0409), Lang::En);
        assert_eq!(lang_from_win_langid(0x042A), Lang::Vi);
        assert_eq!(lang_from_win_langid(0x0804), Lang::Zh);
        assert_eq!(lang_from_win_langid(0x0411), Lang::Ja);
        assert_eq!(lang_from_win_langid(0x0412), Lang::Ko);
        assert_eq!(lang_from_win_langid(0x0C0A), Lang::Es);
        assert_eq!(lang_from_win_langid(0x040C), Lang::Fr);
        assert_eq!(lang_from_win_langid(0x0407), Lang::De);
        assert_eq!(lang_from_win_langid(0x0419), Lang::En);
    }

    #[test]
    fn every_ui_key_non_empty_in_all_languages() {
        use K::*;
        let keys = [
            MainWindowTitle,
            PrivAdmin,
            PrivStd,
            ThemeDark,
            ThemeLight,
            BackupFolderLabel,
            BrowseBtn,
            OpenBtn,
            BtnCheckUpdate,
            SelectBackupRootTitle,
            TabBackup,
            TabRestore,
            TabAdvanced,
            TitleAppUpdate,
            StatusCheckingUpdate,
            LogCheckingUpdate,
            StatusDownloadingUpdate,
            StatusVerifyingUpdate,
            MsgNoReleasesYet,
            MsgUpdateCanceled,
            StartupErrTitle,
            StartupErrPrefix,
            Ready,
            StartupLogTip,
            OpRunningMsg,
            BtnRecommended,
            BtnAll,
            BtnNone,
            BtnRescan,
            BtnExpandCollapseAll,
            BtnStartBackup,
            ColBackupItem,
            ColCategory,
            ColDetectedOnC,
            ColRestoreInfoScope,
            SnapshotLabel,
            BtnRefresh,
            BtnRestorable,
            BtnRestoreSelected,
            NoSnapshotsFound,
            NoSnapshotSelected,
            ColRestoreItem,
            ColActionOnApply,
            ColTargetScope,
            EncryptedTag,
            AdvHdrSecurity,
            BackupModeLabel,
            ModeTimestamped,
            ModeIncremental,
            ChkEncryptBackups,
            BtnSetPassword,
            PwStatOff,
            PwStatSet,
            PwStatPrompt,
            BtnEncryptSnap,
            BtnDecryptSnap,
            BtnDeleteSnap,
            AdvHdrSchedule,
            FreqLabel,
            FreqDaily,
            FreqWeekly,
            FreqOnLogon,
            TimeLabel,
            AutoModeLabel,
            AutoIncRec,
            AutoSnapshot,
            KeepLastLabel,
            KeepAll,
            Keep3,
            Keep5,
            Keep10,
            BtnSaveEnable,
            BtnRunNow,
            BtnDisable,
            SchedChecking,
            AdvHdrTools,
            ToolsChecking,
            CheckingCliTools,
            ToolAvailable,
            ToolNotFound,
            BtnRefreshTools,
            BtnOpenAutoLog,
            ModeLabelInc,
            ModeLabelEncInc,
            ModeLabelEncSnap,
            ModeLabelSnap,
            ModeDescEncInc,
            ModeDescInc,
            ModeDescEncSnap,
            ModeDescSnap,
            SummaryModeInc,
            SummaryModeSnap,
            DlgCheckAll,
            DlgUncheckAll,
            DlgAddFolder,
            DlgAddFile,
            DlgOk,
            DlgCancel,
            DlgSelectAddFolder,
            DlgSelectAddFile,
            FileFilterAll,
            PromptConfirmPw,
            TitlePwRequired,
            MsgEnterPw,
            TitlePwMismatch,
            MsgPwMismatch,
            ScanningAppData,
            TitleAppDataPicker,
            ColAppDataFolder,
            ColDetectedSize,
            TitleCustomPicker,
            ColSourcePath,
            ColSize,
            TitlePackagesPicker,
            ColPackage,
            ColVersion,
            VerLatest,
            CtxCheck,
            CtxUncheck,
            CtxCollapse,
            CtxExpand,
            CtxBackupOne,
            CtxOpenSource,
            CtxRestoreOne,
            CtxOpenBackupSub,
            CtxOpenTarget,
            CtxEditCustomPath,
            CtxDeleteFromSnap,
            TitleTreeView,
            MsgRestoreTreeNoExpand,
            MsgChooseValidFolder,
            TitleSetProtectPw,
            PromptSetProtectPw,
            TitleSetPw,
            PromptSetPw,
            TitleConfirmBackup,
            TitleUnlockSnap,
            TitleConfirmRestore,
            TitleOpenSource,
            MsgNoLocalFolder,
            TitleOpenTarget,
            MsgTargetNotExist,
            TitleEditTargetPath,
            TitleUpdateFailed,
            TitleDeleteFromSnap,
            TitleDeleteFailed,
            TitleEncryptSnap,
            TitleDecryptSnap,
            TitleDeleteSnap,
            TitleInvalidTime,
            TitleSaveCfgFailed,
            TitleAutoScheduled,
            TitleSchedError,
            TitleAutoComplete,
            TitleAutoFailed,
            LogAutoStarting,
            LogAutoRemoved,
            TitleAutoLog,
            MsgAutoLogMissing,
            LockedTag,
            RefOnly,
            NeedsAdmin,
            CatAppData,
            CatCustom,
            ActionCopyAppDataRoaming,
            ActionCopyAppDataLocal,
            ActionRestoreOrigPath,
            ErrSnapEncDelete,
            ErrEntryOutOfRange,
            ErrTargetEmpty,
            ErrOnlyCustomEditable,
            ErrNoManifestDelete,
            BadgeNotFound,
            BadgeEmpty,
            BadgeFound,
            BadgeReady,
            BadgeNone,
            BadgeNoneWifi,
            TraceAppDataSkip,
            TraceOneDataType,
            TraceOneDataTypeSkip,
            StatusAvailable,
            StatusNotInstalled,
            SubBookmarksLabel,
            SubBookmarksDesc,
            SubPrefsLabel,
            SubPrefsDesc,
            SubExtsLabel,
            SubExtsDesc,
            SubMiscLabel,
            SubMiscDesc,
            SteamConfigLabel,
            SteamUserdataLabel,
            SteamGamesListLabel,
            SteamGamesManifests,
            AppsRegLabel,
            AppsRegDesc,
            AppsWingetLabel,
            AppsScoopLabel,
            AppsChocoLabel,
            RegHkcuRun,
            RegHklmRun,
            RegExplorer,
            RegThemes,
            RegDesktop,
            WifiProfileKey,
            CodeExtsLabel,
            CodeExtsDesc,
            OutFirefoxNotFound,
            OutFirefoxBackedUp,
            OutBackupSrcMissing,
            OutFirefoxRunning,
            OutFirefoxRestored,
            OutBackupFolderMissing,
            OutMissingTargetName,
            OutMissingOrigPath,
            OutUnexpectedBuiltin,
            OutNothingToCopy,
            VerbCopied,
            VerbRestored,
            OutSrcPathNotFound,
            OutNothingInBackup,
            OutBrowserDataNotFound,
            OutNoBrowserProfiles,
            OutBrowserRestored,
            OutSteamNotFound,
            OutSteamBackedUp,
            OutSteamRunning,
            OutSteamNotInstalled,
            OutSteamRestored,
            SuffixPartial,
            OutAppsNoTargets,
            OutNoPkgsSelected,
            OutStoreUnsupported,
            OutEnvNotFound,
            OutEnvEmpty,
            OutHostsCopied,
            OutHostsMissing,
            OutHostsRestored,
            OutRegNoneExported,
            OutRegFolderMissing,
            OutRegNoneFound,
            OutFontsFolderMissing,
            OutFontsBackedUp,
            OutFontsMissing,
            OutFontsRestored,
            OutTasksFallback,
            OutTasksNone,
            OutSysRefOk,
            OutWifiNone,
            OutWifiExportNone,
            OutWifiNoXmlInBak,
            OutWifiNoXml,
            OutNetRefOk,
            OutActivationOk,
            ProgCompressing,
            LogCompressing,
            TitleBackupComplete,
            TitleBackupFailed,
            LogPwMissing,
            TitleRestoreCancelled,
            MsgPwRequiredDecrypt,
            ProgDecrypting,
            LogDecrypting,
            TitleDecryptionFailed,
            LogRestoreFinished,
            TitleRestoreComplete,
            MsgRestoreComplete,
            OpEncrypting,
            OpUnlocking,
            ProgDone,
            ErrSnapAlreadyEncrypted,
            ErrSnapNoArchive,
            TitleSnapEncrypted,
            TitleSnapUnlocked,
            TitleSnapOpFailed,
            SummaryDpapi1,
            SummaryDpapi2,
            ErrTimeFormat,
            ErrTimeRange,
            SchedUnavailable,
            SchedNotConfigured,
            SchedUnknown,
            SchedStatusReady,
        ];
        for lang in Lang::ALL {
            assert!(
                tr(lang, K::MainWindowTitle).contains("Rust Restore"),
                "title for {:?} must keep product name",
                lang
            );
            for k in keys {
                assert!(
                    !tr(lang, k).trim().is_empty(),
                    "empty translation for {:?}",
                    lang
                );
            }
        }
    }

    #[test]
    fn every_builtin_item_translated_in_all_languages() {
        let items = build_builtin_items();
        assert_eq!(items.len(), 32);
        for lang in Lang::ALL {
            for item in &items {
                let txt = builtin_item_texts(lang, &item.id).unwrap_or_else(|| {
                    panic!("missing builtin text for {} in {:?}", item.id, lang)
                });
                assert!(!txt.short_name.trim().is_empty());
                assert!(!txt.category.trim().is_empty());
                assert!(!txt.restore_note.trim().is_empty());
                assert!(!category_label(lang, &item.category).trim().is_empty());
            }
        }
    }

    #[test]
    fn ui_prefs_roundtrip_handles_bom() {
        let root = std::env::temp_dir().join(format!("rr_i18n_test_{}", std::process::id()));
        let prefs = root.join(UI_PREFS_FILENAME);
        for lang in Lang::ALL {
            save_ui_lang_to(&prefs, lang).unwrap();
            assert_eq!(load_ui_lang_from(&prefs), Some(lang));
        }
        fs::write(&prefs, "\u{FEFF}{\"language\":\"vi\"}").unwrap();
        assert_eq!(load_ui_lang_from(&prefs), Some(Lang::Vi));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_row_localization_keeps_canonical_manifest_intact() {
        let snap = SnapshotInfo {
            snapshot_dir: PathBuf::from("E:\\Backups\\Backup_2026"),
            display_name: "Backup_2026".into(),
            size_bytes: 1024,
            encrypted: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
            manifest: Manifest {
                schema_version: 2,
                created_at: "2026-01-01 09:00".into(),
                hostname: "DEVPC".into(),
                username: "User".into(),
                encrypted: false,
                items: vec![ManifestEntry {
                    id: "ssh".into(),
                    display: "SSH | SSH Keys".into(),
                    category: "Dev".into(),
                    kind: EntryKind::BuiltIn,
                    subdir: "Dev\\SSH".into(),
                    restore_note: "copy back".into(),
                    restorable: true,
                    needs_admin: false,
                    target_name: None,
                    original_path: None,
                }],
            },
        };
        let label_vi = snap.combo_label_lang(Lang::Vi);
        assert!(label_vi.contains("1 mục"));
        let (short, cat, action, notes, c2, c3) =
            snap.format_restore_row_lang(&snap.manifest.items[0], Lang::Vi);
        assert_eq!(short, "Khóa SSH (.ssh)");
        assert_eq!(cat, "Lập trình");
        assert_eq!(action, "chép trả lại");
        assert!(notes.contains("Dev\\SSH"));
        assert_eq!(c2, CellTone::Green);
        assert_eq!(c3, CellTone::Muted);

        let warn_vi = crate::runner::build_restore_warning_lang(
            "Snap1",
            &snap.manifest.items,
            false,
            Lang::Vi,
        );
        assert!(warn_vi.contains("Snap1"));
        assert!(!warn_vi.contains("Apply 1 selected"));
    }
}
