use super::keys::K;
use super::prefs::Lang;
use super::translations::tr;

// ═══════════════════════════════════════════════════════════════════════════
// Parameterized Formatters
// ═══════════════════════════════════════════════════════════════════════════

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

pub fn fmt_snapshot_meta(
    lang: Lang,
    created_at: &str,
    hostname: &str,
    username: &str,
    items: usize,
    size_bytes: u64,
    encrypted: bool,
) -> String {
    let sz = crate::fs_ops::format_bytes(size_bytes);
    let date = if created_at.trim().is_empty() {
        "-"
    } else {
        created_at.trim()
    };
    let host = if hostname.trim().is_empty() {
        "-"
    } else {
        hostname.trim()
    };
    let user = if username.trim().is_empty() {
        "-"
    } else {
        username.trim()
    };
    match (lang, encrypted) {
        (Lang::En, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} items  •  {sz}  •  AES-256 Encrypted")
        }
        (Lang::En, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} items  •  {sz}  •  Plain")
        }
        (Lang::Vi, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} mục  •  {sz}  •  Mã hóa AES-256")
        }
        (Lang::Vi, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} mục  •  {sz}  •  Thường")
        }
        (Lang::Zh, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} 项  •  {sz}  •  AES-256 加密")
        }
        (Lang::Zh, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} 项  •  {sz}  •  未加密")
        }
        (Lang::Ja, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} 件  •  {sz}  •  AES-256 暗号化")
        }
        (Lang::Ja, false) => format!("{date}  •  {host}\\{user}  •  {items} 件  •  {sz}  •  標準"),
        (Lang::Ko, true) => {
            format!("{date}  •  {host}\\{user}  •  {items}개  •  {sz}  •  AES-256 암호화")
        }
        (Lang::Ko, false) => format!("{date}  •  {host}\\{user}  •  {items}개  •  {sz}  •  일반"),
        (Lang::Es, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} elem.  •  {sz}  •  Cifrado AES-256")
        }
        (Lang::Es, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} elem.  •  {sz}  •  Sin cifrar")
        }
        (Lang::Fr, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} élém.  •  {sz}  •  Chiffré AES-256")
        }
        (Lang::Fr, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} élém.  •  {sz}  •  Standard")
        }
        (Lang::De, true) => {
            format!("{date}  •  {host}\\{user}  •  {items} El.  •  {sz}  •  AES-256 Verschlüsselt")
        }
        (Lang::De, false) => {
            format!("{date}  •  {host}\\{user}  •  {items} El.  •  {sz}  •  Standard")
        }
    }
}

pub fn fmt_adv_sync_summary(lang: Lang, builtin: usize, appdata: usize, custom: usize) -> String {
    match lang {
        Lang::En => format!("Auto-Backup targets: {builtin} built-in, {appdata} AppData, {custom} custom (live from Backup tab)"),
        Lang::Vi => format!("Mục Auto-Backup hiện tại: {builtin} có sẵn, {appdata} AppData, {custom} tùy chỉnh (đồng bộ tab Sao lưu)"),
        Lang::Zh => format!("自动备份目标: {builtin} 内置, {appdata} AppData, {custom} 自定义 (实时同步备份页)"),
        Lang::Ja => format!("自動バックアップ対象: 標準 {builtin}, AppData {appdata}, カスタム {custom} (バックアップタブ連動)"),
        Lang::Ko => format!("자동 백업 대상: 기본 {builtin}, AppData {appdata}, 사용자 {custom} (백업 탭 연동)"),
        Lang::Es => format!("Objetivos Auto-Respaldo: {builtin} integr., {appdata} AppData, {custom} pers. (en vivo)"),
        Lang::Fr => format!("Cibles Auto-Sauvegarde : {builtin} intégrés, {appdata} AppData, {custom} perso"),
        Lang::De => format!("Auto-Backup-Ziele: {builtin} Standard, {appdata} AppData, {custom} eigene"),
    }
}

pub fn fmt_profile_applied(lang: Lang, name: &str, count: usize) -> String {
    match lang {
        Lang::En => format!("[Profile] Applied '{name}' ({count} targets selected)."),
        Lang::Vi => format!("[Hồ sơ] Đã áp dụng '{name}' (đã chọn {count} mục)."),
        Lang::Zh => format!("[配置] 已应用 '{name}' (已选择 {count} 项)。"),
        Lang::Ja => format!("[プロファイル] '{name}' を適用しました ({count} 件選択)。"),
        Lang::Ko => format!("[프로필] '{name}' 적용됨 ({count}개 선택)."),
        Lang::Es => format!("[Perfil] '{name}' aplicado ({count} elementos)."),
        Lang::Fr => format!("[Profil] '{name}' appliqué ({count} éléments)."),
        Lang::De => format!("[Profil] '{name}' angewendet ({count} Elemente)."),
    }
}

pub fn fmt_backup_summary_with_size(
    lang: Lang,
    total: usize,
    est_bytes: u64,
    free_bytes: Option<u64>,
    mode_lbl: &str,
) -> String {
    let est_str = crate::fs_ops::format_bytes(est_bytes);
    let free_part = free_bytes.map(crate::fs_ops::format_bytes);
    match (lang, free_part.as_deref()) {
        (Lang::En, Some(f)) => {
            format!("{total} selected (~{est_str})  |  Free: {f}  |  {mode_lbl}")
        }
        (Lang::En, None) => format!("{total} selected (~{est_str})  |  {mode_lbl}"),
        (Lang::Vi, Some(f)) => {
            format!("Đã chọn {total} (~{est_str})  |  Còn trống: {f}  |  {mode_lbl}")
        }
        (Lang::Vi, None) => format!("Đã chọn {total} (~{est_str})  |  {mode_lbl}"),
        (Lang::Zh, Some(f)) => {
            format!("已选 {total} 项 (约 {est_str})  |  可用: {f}  |  {mode_lbl}")
        }
        (Lang::Zh, None) => format!("已选 {total} 项 (约 {est_str})  |  {mode_lbl}"),
        (Lang::Ja, Some(f)) => {
            format!("{total} 件選択 (約 {est_str})  |  空き: {f}  |  {mode_lbl}")
        }
        (Lang::Ja, None) => format!("{total} 件選択 (約 {est_str})  |  {mode_lbl}"),
        (Lang::Ko, Some(f)) => {
            format!("{total}개 선택 (~{est_str})  |  여유: {f}  |  {mode_lbl}")
        }
        (Lang::Ko, None) => format!("{total}개 선택 (~{est_str})  |  {mode_lbl}"),
        (Lang::Es, Some(f)) => {
            format!("{total} selec. (~{est_str})  |  Libre: {f}  |  {mode_lbl}")
        }
        (Lang::Es, None) => format!("{total} selec. (~{est_str})  |  {mode_lbl}"),
        (Lang::Fr, Some(f)) => {
            format!("{total} sélect. (~{est_str})  |  Libre : {f}  |  {mode_lbl}")
        }
        (Lang::Fr, None) => format!("{total} sélect. (~{est_str})  |  {mode_lbl}"),
        (Lang::De, Some(f)) => {
            format!("{total} gewählt (~{est_str})  |  Frei: {f}  |  {mode_lbl}")
        }
        (Lang::De, None) => format!("{total} gewählt (~{est_str})  |  {mode_lbl}"),
    }
}

pub fn fmt_modal_summary(lang: Lang, selected: usize, total: usize, est_bytes: u64) -> String {
    let est = crate::fs_ops::format_bytes(est_bytes);
    match (lang, est_bytes > 0) {
        (Lang::En, true) => format!("{selected} / {total} selected (~{est})"),
        (Lang::En, false) => format!("{selected} / {total} selected"),
        (Lang::Vi, true) => format!("Đã chọn {selected} / {total} (~{est})"),
        (Lang::Vi, false) => format!("Đã chọn {selected} / {total}"),
        (Lang::Zh, true) => format!("已选 {selected} / {total} (约 {est})"),
        (Lang::Zh, false) => format!("已选 {selected} / {total}"),
        (Lang::Ja, true) => format!("{selected} / {total} 件選択 (約 {est})"),
        (Lang::Ja, false) => format!("{selected} / {total} 件選択"),
        (Lang::Ko, true) => format!("{selected} / {total}개 선택 (~{est})"),
        (Lang::Ko, false) => format!("{selected} / {total}개 선택"),
        (Lang::Es, true) => format!("{selected} / {total} selec. (~{est})"),
        (Lang::Es, false) => format!("{selected} / {total} selec."),
        (Lang::Fr, true) => format!("{selected} / {total} sélect. (~{est})"),
        (Lang::Fr, false) => format!("{selected} / {total} sélect."),
        (Lang::De, true) => format!("{selected} / {total} gewählt (~{est})"),
        (Lang::De, false) => format!("{selected} / {total} gewählt"),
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
    let one = files == 1 && !truncated;
    match lang {
        Lang::En => {
            if one {
                format!("1 file, {size}")
            } else {
                format!("{files}{plus} files, {plus}{size}")
            }
        }
        Lang::Vi => format!("{files}{plus} tệp, {plus}{size}"),
        Lang::Zh => format!("{files}{plus} 个文件, {plus}{size}"),
        Lang::Ja => format!("{files}{plus} 件, {plus}{size}"),
        Lang::Ko => format!("{files}{plus}개 파일, {plus}{size}"),
        Lang::Es => {
            if one {
                format!("1 archivo, {size}")
            } else {
                format!("{files}{plus} arch., {plus}{size}")
            }
        }
        Lang::Fr => {
            if one {
                format!("1 fichier, {size}")
            } else {
                format!("{files}{plus} fich., {plus}{size}")
            }
        }
        Lang::De => {
            if one {
                format!("1 Datei, {size}")
            } else {
                format!("{files}{plus} Dat., {plus}{size}")
            }
        }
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
        Lang::En => format!("Restore target path for '{label}':"),
        Lang::Vi => format!("Đường dẫn khôi phục cho '{label}':"),
        Lang::Zh => format!("“{label}”的恢复目标路径:"),
        Lang::Ja => format!("'{label}' の復元先パス:"),
        Lang::Ko => format!("'{label}'의 복원 대상 경로:"),
        Lang::Es => format!("Ruta de destino para '{label}':"),
        Lang::Fr => format!("Chemin cible pour « {label} » :"),
        Lang::De => format!("Zielpfad für '{label}':"),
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
            "Permanently delete '{item_name}' from this snapshot?\n\nThis removes its backed-up files on disk and updates the backup index."
        ),
        Lang::Vi => format!(
            "Xóa vĩnh viễn '{item_name}' khỏi bản sao lưu này?\n\nThao tác sẽ xóa các tệp đã sao lưu trên ổ đĩa và cập nhật mục lục sao lưu."
        ),
        Lang::Zh => format!(
            "确定从此快照永久删除“{item_name}”吗？\n\n这会删除磁盘上的备份文件并更新备份索引。"
        ),
        Lang::Ja => format!(
            "このスナップショットから '{item_name}' を完全に削除しますか?\n\nディスク上のファイルが削除され、バックアップ索引が更新されます。"
        ),
        Lang::Ko => format!(
            "이 스냅샷에서 '{item_name}'을(를) 영구 삭제할까요?\n\n디스크의 백업 파일이 삭제되고 백업 색인이 업데이트됩니다."
        ),
        Lang::Es => format!(
            "¿Eliminar permanentemente '{item_name}' de esta copia?\n\nSe borrarán sus archivos del disco y se actualizará el índice."
        ),
        Lang::Fr => format!(
            "Supprimer définitivement « {item_name} » de cet instantané ?\n\nCela supprime les fichiers du disque et met à jour l'index."
        ),
        Lang::De => format!(
            "'{item_name}' dauerhaft aus diesem Schnappschuss löschen?\n\nDateien auf der Festplatte werden entfernt und der Sicherungsindex aktualisiert."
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
            "Apply {count} selected item(s) from '{snap_name}' back to this PC?\n\n\
             WARNING: Existing files/settings at target locations will be overwritten."
        ),
        Lang::Vi => format!(
            "Áp dụng {count} mục đã chọn từ '{snap_name}' về máy tính này?\n\n\
             CẢNH BÁO: Các tệp và cài đặt hiện có tại đích sẽ bị ghi đè."
        ),
        Lang::Zh => format!(
            "将“{snap_name}”中选中的 {count} 项恢复到此电脑吗？\n\n\
             警告: 目标位置的现有文件和设置将被覆盖。"
        ),
        Lang::Ja => format!(
            "'{snap_name}' から選択した {count} 項目をこの PC に適用しますか?\n\n\
             警告: 復元先の既存ファイル・設定は上書きされます。"
        ),
        Lang::Ko => format!(
            "'{snap_name}'에서 선택한 {count}개 항목을 이 PC에 복원할까요?\n\n\
             경고: 대상 위치의 기존 파일 및 설정을 덮어씁니다."
        ),
        Lang::Es => format!(
            "¿Aplicar {count} elemento(s) de '{snap_name}' en este equipo?\n\n\
             ADVERTENCIA: Se sobrescribirán los archivos y ajustes existentes."
        ),
        Lang::Fr => format!(
            "Appliquer {count} élément(s) de « {snap_name} » sur ce PC ?\n\n\
             ATTENTION : Les fichiers et réglages existants seront écrasés."
        ),
        Lang::De => format!(
            "{count} ausgewählte(s) Element(e) aus '{snap_name}' auf diesem PC anwenden?\n\n\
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
            Lang::En => {
                let u = if files == 1 { "file" } else { "files" };
                format!("{prefix} ({files} {u}, {size}; {unchanged} unchanged)")
            }
            Lang::Vi => format!("{prefix} ({files} tệp, {size}; {unchanged} không đổi)"),
            Lang::Zh => format!("{prefix} ({files} 个文件, {size}; {unchanged} 个未更改)"),
            Lang::Ja => format!("{prefix} ({files} 件, {size}; {unchanged} 件変更なし)"),
            Lang::Ko => format!("{prefix} ({files}개 파일, {size}; {unchanged}개 변경 없음)"),
            Lang::Es => {
                let u = if files == 1 { "archivo" } else { "arch." };
                format!("{prefix} ({files} {u}, {size}; {unchanged} sin cambios)")
            }
            Lang::Fr => {
                let u = if files == 1 { "fichier" } else { "fich." };
                format!("{prefix} ({files} {u}, {size} ; {unchanged} inchangés)")
            }
            Lang::De => {
                let u = if files == 1 { "Datei" } else { "Dat." };
                format!("{prefix} ({files} {u}, {size}; {unchanged} unverändert)")
            }
        }
    } else {
        match lang {
            Lang::En => {
                let u = if files == 1 { "file" } else { "files" };
                format!("{prefix} ({files} {u}, {size})")
            }
            Lang::Vi => format!("{prefix} ({files} tệp, {size})"),
            Lang::Zh => format!("{prefix} ({files} 个文件, {size})"),
            Lang::Ja => format!("{prefix} ({files} 件, {size})"),
            Lang::Ko => format!("{prefix} ({files}개 파일, {size})"),
            Lang::Es => {
                let u = if files == 1 { "archivo" } else { "arch." };
                format!("{prefix} ({files} {u}, {size})")
            }
            Lang::Fr => {
                let u = if files == 1 { "fichier" } else { "fich." };
                format!("{prefix} ({files} {u}, {size})")
            }
            Lang::De => {
                let u = if files == 1 { "Datei" } else { "Dat." };
                format!("{prefix} ({files} {u}, {size})")
            }
        }
    };

    if errors.is_empty() {
        (true, summary)
    } else {
        let err_count = errors.len();
        let first = &errors[0];
        let full = match lang {
            Lang::En => format!(
                "{summary} [{err_count} {}, e.g. {first}]",
                if err_count == 1 { "error" } else { "errors" }
            ),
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

pub fn fmt_low_disk_space_confirm(lang: Lang, free_str: &str, est_str: &str, dest: &str) -> String {
    match lang {
        Lang::En => format!(
            "Target drive may not have enough free space.\n\nDestination: {dest}\nAvailable:   {free_str}\nEstimated:   {est_str}\n\nContinue anyway?"
        ),
        Lang::Vi => format!(
            "Ổ đĩa đích có thể không đủ dung lượng trống.\n\nThư mục đích: {dest}\nCòn trống:    {free_str}\nƯớc tính:     {est_str}\n\nVẫn tiếp tục?"
        ),
        Lang::Zh => format!(
            "目标驱动器可用空间可能不足。\n\n目标位置: {dest}\n可用空间: {free_str}\n预计需要: {est_str}\n\n是否仍要继续？"
        ),
        Lang::Ja => format!(
            "保存先ドライブの空き容量が不足している可能性があります。\n\n保存先:   {dest}\n空き容量: {free_str}\n推定必要: {est_str}\n\n続行しますか？"
        ),
        Lang::Ko => format!(
            "대상 드라이브의 여유 공간이 부족할 수 있습니다.\n\n대상 경로: {dest}\n사용 가능: {free_str}\n예상 크기: {est_str}\n\n그래도 계속할까요?"
        ),
        Lang::Es => format!(
            "Puede que la unidad destino no tenga espacio suficiente.\n\nDestino:    {dest}\nDisponible: {free_str}\nEstimado:   {est_str}\n\n¿Continuar de todos modos?"
        ),
        Lang::Fr => format!(
            "Le lecteur cible manque peut-être d'espace libre.\n\nDestination : {dest}\nDisponible :  {free_str}\nEstimé :      {est_str}\n\nContinuer quand même ?"
        ),
        Lang::De => format!(
            "Auf dem Ziellaufwerk ist möglicherweise nicht genug Platz frei.\n\nZiel:      {dest}\nVerfügbar: {free_str}\nGeschätzt: {est_str}\n\nTrotzdem fortfahren?"
        ),
    }
}

pub fn fmt_running_apps_warn(lang: Lang, apps_csv: &str) -> String {
    match lang {
        Lang::En => format!("Running apps detected (close them before restoring): {apps_csv}"),
        Lang::Vi => {
            format!("Phát hiện ứng dụng đang chạy (nên đóng trước khi khôi phục): {apps_csv}")
        }
        Lang::Zh => format!("检测到正在运行的应用（建议还原前关闭）: {apps_csv}"),
        Lang::Ja => format!("実行中のアプリを検出（復元前に終了を推奨）: {apps_csv}"),
        Lang::Ko => format!("실행 중인 앱 감지됨 (복원 전 종료 권장): {apps_csv}"),
        Lang::Es => {
            format!("Apps en ejecución detectadas (ciérrelas antes de restaurar): {apps_csv}")
        }
        Lang::Fr => format!(
            "Applications en cours d'exécution (fermez-les avant restauration) : {apps_csv}"
        ),
        Lang::De => format!("Laufende Apps erkannt (vor Wiederherstellung schließen): {apps_csv}"),
    }
}

pub fn fmt_dry_run_report(
    lang: Lang,
    dest: &str,
    mode: &str,
    selected_count: usize,
    est_files: usize,
    est_bytes: &str,
    free_bytes: &str,
) -> String {
    match lang {
        Lang::En => format!(
            "Dry Run Summary\n\nDestination:   {dest}\nBackup Mode:   {mode}\nItems Picked:  {selected_count}\nEst. Files:    {est_files} (~{est_bytes})\nDrive Free:    {free_bytes}\n\nNo files were modified during this preview."
        ),
        Lang::Vi => format!(
            "Kết quả Xem trước (Dry Run)\n\nThư mục đích:  {dest}\nChế độ:        {mode}\nSố mục chọn:   {selected_count}\nƯớc tính file: {est_files} (~{est_bytes})\nDung lượng dư: {free_bytes}\n\nKhông có tệp nào bị thay đổi khi xem trước."
        ),
        Lang::Zh => format!(
            "备份预览 (空运行)\n\n目标位置: {dest}\n模式:     {mode}\n选中项数: {selected_count}\n预计文件: {est_files} (~{est_bytes})\n可用空间: {free_bytes}\n\n预览不会修改任何文件。"
        ),
        Lang::Ja => format!(
            "バックアッププレビュー (ドライラン)\n\n保存先:   {dest}\nモード:   {mode}\n選択項目: {selected_count}\n推定数:   {est_files} (~{est_bytes})\n空き容量: {free_bytes}\n\nプレビュー中にファイルは変更されていません。"
        ),
        Lang::Ko => format!(
            "백업 미리보기 (드라이 런)\n\n대상 경로: {dest}\n백업 모드: {mode}\n선택 항목: {selected_count}\n예상 파일: {est_files} (~{est_bytes})\n남은 공간: {free_bytes}\n\n미리보기 중에는 파일이 변경되지 않습니다."
        ),
        Lang::Es => format!(
            "Resumen de vista previa\n\nDestino:    {dest}\nModo:       {mode}\nElementos:  {selected_count}\nArchivos:   {est_files} (~{est_bytes})\nLibre:      {free_bytes}\n\nNo se modificaron archivos."
        ),
        Lang::Fr => format!(
            "Résumé d'aperçu\n\nDestination : {dest}\nMode :        {mode}\nÉléments :    {selected_count}\nFichiers :    {est_files} (~{est_bytes})\nLibre :       {free_bytes}\n\nAucun fichier modifié."
        ),
        Lang::De => format!(
            "Vorschau-Zusammenfassung\n\nZiel:        {dest}\nModus:       {mode}\nElemente:    {selected_count}\nGesch. Dat.: {est_files} (~{est_bytes})\nFrei:        {free_bytes}\n\nKeine Dateien verändert."
        ),
    }
}

pub fn fmt_verify_snap_ok(lang: Lang, name: &str, files: usize, bytes: &str) -> String {
    match lang {
        Lang::En => format!("Verified '{name}' OK: {files} file(s), {bytes} intact."),
        Lang::Vi => format!("Kiểm tra '{name}' HỢP LỆ: {files} tệp ({bytes}) nguyên vẹn."),
        Lang::Zh => format!("校验 '{name}' 通过: {files} 个文件 ({bytes}) 完整无损。"),
        Lang::Ja => format!("'{name}' の検証成功: {files} ファイル ({bytes}) は正常です。"),
        Lang::Ko => format!("'{name}' 무결성 검증 성공: {files}개 파일 ({bytes}) 정상."),
        Lang::Es => format!("'{name}' verificado: {files} archivo(s) ({bytes}) intactos."),
        Lang::Fr => format!("'{name}' vérifié : {files} fichier(s) ({bytes}) intacts."),
        Lang::De => format!("'{name}' geprüft OK: {files} Datei(en) ({bytes}) intakt."),
    }
}

pub fn fmt_cmp_snap_line(
    lang: Lang,
    tag: char,
    name: &str,
    created: &str,
    size: &str,
    items: usize,
    pkgs: usize,
) -> String {
    match lang {
        Lang::En => format!("[{tag}] {name} ({created}, {size}, {items} items, {pkgs} pkgs)"),
        Lang::Vi => format!("[{tag}] {name} ({created}, {size}, {items} mục, {pkgs} gói)"),
        Lang::Zh => format!("[{tag}] {name} ({created}, {size}, {items} 项, {pkgs} 个包)"),
        Lang::Ja => format!("[{tag}] {name} ({created}, {size}, {items} 件, {pkgs} パッケージ)"),
        Lang::Ko => format!("[{tag}] {name} ({created}, {size}, {items}개 항목, {pkgs}개 패키지)"),
        Lang::Es => format!("[{tag}] {name} ({created}, {size}, {items} elem., {pkgs} paq.)"),
        Lang::Fr => format!("[{tag}] {name} ({created}, {size}, {items} élém., {pkgs} paq.)"),
        Lang::De => format!("[{tag}] {name} ({created}, {size}, {items} Elem., {pkgs} Pak.)"),
    }
}

pub fn fmt_cmp_summary_line(
    lang: Lang,
    common: usize,
    delta_sign: &str,
    delta_abs: &str,
) -> String {
    match lang {
        Lang::En => {
            format!("Common items: {common}   |   Size delta (A -> B): {delta_sign}{delta_abs}")
        }
        Lang::Vi => format!(
            "Mục chung: {common}   |   Chênh lệch dung lượng (A -> B): {delta_sign}{delta_abs}"
        ),
        Lang::Zh => format!("共同项目: {common}   |   大小变化 (A -> B): {delta_sign}{delta_abs}"),
        Lang::Ja => format!("共通項目: {common}   |   容量差 (A -> B): {delta_sign}{delta_abs}"),
        Lang::Ko => {
            format!("공통 항목: {common}   |   크기 차이 (A -> B): {delta_sign}{delta_abs}")
        }
        Lang::Es => {
            format!("En común: {common}   |   Diferencia (A -> B): {delta_sign}{delta_abs}")
        }
        Lang::Fr => {
            format!("Communs : {common}   |   Écart de taille (A -> B) : {delta_sign}{delta_abs}")
        }
        Lang::De => {
            format!("Gemeinsam: {common}   |   Größenänderung (A -> B): {delta_sign}{delta_abs}")
        }
    }
}

pub fn fmt_cmp_added_hdr(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("Added in [B] ({count}):"),
        Lang::Vi => format!("Có thêm ở [B] ({count}):"),
        Lang::Zh => format!("在 [B] 中新增 ({count}):"),
        Lang::Ja => format!("[B] で追加 ({count}):"),
        Lang::Ko => format!("[B]에 추가됨 ({count}):"),
        Lang::Es => format!("Añadido en [B] ({count}):"),
        Lang::Fr => format!("Ajouté dans [B] ({count}) :"),
        Lang::De => format!("Neu in [B] ({count}):"),
    }
}

pub fn fmt_cmp_removed_hdr(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En => format!("Removed from [A] ({count}):"),
        Lang::Vi => format!("Không còn so với [A] ({count}):"),
        Lang::Zh => format!("从 [A] 中移除 ({count}):"),
        Lang::Ja => format!("[A] から削除 ({count}):"),
        Lang::Ko => format!("[A]에서 제거됨 ({count}):"),
        Lang::Es => format!("Eliminado de [A] ({count}):"),
        Lang::Fr => format!("Supprimé de [A] ({count}) :"),
        Lang::De => format!("Aus [A] entfernt ({count}):"),
    }
}

pub fn weekday_label(lang: Lang, day: u8) -> &'static str {
    let idx = (day % 7) as usize;
    match lang {
        Lang::En => [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][idx],
        Lang::Vi => [
            "Chủ nhật",
            "Thứ hai",
            "Thứ ba",
            "Thứ tư",
            "Thứ năm",
            "Thứ sáu",
            "Thứ bảy",
        ][idx],
        Lang::Zh => ["周日", "周一", "周二", "周三", "周四", "周五", "周六"][idx],
        Lang::Ja => [
            "日曜日",
            "月曜日",
            "火曜日",
            "水曜日",
            "木曜日",
            "金曜日",
            "土曜日",
        ][idx],
        Lang::Ko => [
            "일요일",
            "월요일",
            "화요일",
            "수요일",
            "목요일",
            "금요일",
            "토요일",
        ][idx],
        Lang::Es => [
            "Domingo",
            "Lunes",
            "Martes",
            "Miércoles",
            "Jueves",
            "Viernes",
            "Sábado",
        ][idx],
        Lang::Fr => [
            "Dimanche", "Lundi", "Mardi", "Mercredi", "Jeudi", "Vendredi", "Samedi",
        ][idx],
        Lang::De => [
            "Sonntag",
            "Montag",
            "Dienstag",
            "Mittwoch",
            "Donnerstag",
            "Freitag",
            "Samstag",
        ][idx],
    }
}
