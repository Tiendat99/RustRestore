use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fs_ops::{
    copy_path_with_options, normalize_rel_key, CopyMode, CopyOptions, CopyStats, CACHE_DIR_EXCLUDES,
};
use crate::i18n::{
    fmt_editor_backed_up, fmt_editor_not_found, fmt_editor_restored, fmt_editor_restored_ext, tr,
    Lang, K,
};
use crate::win::{
    appdata_local, atomic_write, hidden_cmd, is_process_running, read_text_no_bom,
    reg_query_string, run_cmd_capture_timeout, shell_folder, validate_safe_cli_id, CancelToken,
};

use super::common::{
    backup_folder_pairs_ctx, restore_folder_pairs_opts, summarize_copy_stats_lang,
};
use super::tree::{entry_name_set, exclude_rel_set, subkey_allowed};
use super::{BackupExecCtx, ItemOutcome};

pub(super) fn query_reg_value(key: &str, value_name: &str) -> Option<String> {
    if let Some(sub) = key
        .strip_prefix(r"HKLM\")
        .or_else(|| key.strip_prefix(r"HKEY_LOCAL_MACHINE\"))
    {
        reg_query_string(true, sub, value_name)
    } else if let Some(sub) = key
        .strip_prefix(r"HKCU\")
        .or_else(|| key.strip_prefix(r"HKEY_CURRENT_USER\"))
    {
        reg_query_string(false, sub, value_name)
    } else {
        None
    }
}

pub fn find_steam_dir() -> Option<PathBuf> {
    let candidates = [
        query_reg_value(r"HKCU\Software\Valve\Steam", "SteamPath"),
        query_reg_value(r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        query_reg_value(r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
    ];
    for c in candidates.into_iter().flatten() {
        let p = PathBuf::from(c.replace('/', "\\"));
        if p.is_dir() {
            return Some(p);
        }
    }
    for base in crate::win::program_files_dirs() {
        let p = base.join("Steam");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

pub(super) fn backup_steam_ctx(
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let lang = ctx.lang;
    let Some(steam) = find_steam_dir() else {
        return ItemOutcome::skipped(tr(lang, K::OutSteamNotFound));
    };

    let excl_rels = exclude_rel_set(ctx.subkeys);
    let mut total = CopyStats::default();
    for sub in ["config", "userdata"] {
        if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if !subkey_allowed(ctx.subkeys, &format!("sub::{sub}")) {
            continue;
        }
        let sp = steam.join(sub);
        if sp.exists() {
            let copy_opts = CopyOptions {
                exclude_dirs: CACHE_DIR_EXCLUDES,
                exclude_exts: &["log"],
                exclude_rel_paths: &excl_rels,
                rel_prefix: sub,
                mode: ctx.mode,
                mirror: ctx.mirror,
                cancel: ctx.cancel,
            };
            total.merge(copy_path_with_options(
                &sp,
                &dest.join(sub),
                &copy_opts,
                on_bytes,
            ));
        }
    }
    if subkey_allowed(ctx.subkeys, "sub::libraryfolders.vdf") && !total.cancelled {
        let vdf = steam.join("steamapps").join("libraryfolders.vdf");
        if vdf.exists() {
            let copy_opts = CopyOptions {
                mode: ctx.mode,
                cancel: ctx.cancel,
                ..Default::default()
            };
            total.merge(copy_path_with_options(
                &vdf,
                &dest.join("libraryfolders.vdf"),
                &copy_opts,
                on_bytes,
            ));
        }
    }

    if subkey_allowed(ctx.subkeys, "sub::games_list") && !total.cancelled {
        let steamapps = steam.join("steamapps");
        if let Ok(entries) = fs::read_dir(&steamapps) {
            let mut games = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("appmanifest_") && name.ends_with(".acf") {
                    if let Ok(text) = fs::read_to_string(entry.path()) {
                        let game_name = text
                            .lines()
                            .find(|l| l.contains("\"name\""))
                            .and_then(|l| l.split('"').nth(3))
                            .unwrap_or(&name)
                            .to_string();
                        games.push(format!("{} ({})", game_name, name));
                    }
                }
            }
            games.sort();
            if !games.is_empty() {
                let _ = fs::write(dest.join("InstalledSteamGames.txt"), games.join("\r\n"));
            }
        }
    }

    summarize_copy_stats_lang(tr(lang, K::OutSteamBackedUp), total, lang)
}

pub(super) fn restore_steam_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    if is_process_running("steam.exe") {
        return ItemOutcome::warn(tr(lang, K::OutSteamRunning));
    }
    let Some(steam) = find_steam_dir() else {
        return ItemOutcome::warn(tr(lang, K::OutSteamNotInstalled));
    };
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for sub in ["config", "userdata"] {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if let Some(names) = &selected_names {
            if !names.contains(sub) {
                continue;
            }
        }
        if excl_rels.contains(&normalize_rel_key(sub)) {
            continue;
        }
        let sp = src.join(sub);
        if sp.exists() {
            let copy_opts = CopyOptions {
                exclude_dirs: &[],
                exclude_exts: &[],
                exclude_rel_paths: &excl_rels,
                rel_prefix: sub,
                mode: CopyMode::Full,
                mirror: false,
                cancel,
            };
            total.merge(copy_path_with_options(
                &sp,
                &steam.join(sub),
                &copy_opts,
                &mut |_| {},
            ));
        }
    }
    let vdf_src = src.join("libraryfolders.vdf");
    let vdf_allowed = selected_names
        .as_ref()
        .is_none_or(|names| names.contains("libraryfolders.vdf"))
        && !excl_rels.contains("libraryfolders.vdf");
    if !total.cancelled && vdf_allowed && vdf_src.is_file() {
        let vdf_dst = steam.join("steamapps").join("libraryfolders.vdf");
        super::common::pre_backup_file_if_exists("steam_libraryfolders", &vdf_dst);
        let copy_opts = CopyOptions {
            mode: CopyMode::Full,
            cancel,
            ..Default::default()
        };
        total.merge(copy_path_with_options(
            &vdf_src,
            &vdf_dst,
            &copy_opts,
            &mut |_| {},
        ));
    }
    summarize_copy_stats_lang(tr(lang, K::OutSteamRestored), total, lang)
}

pub(super) fn backup_code_editor_ctx(
    name: &str,
    user_dir: &Path,
    cli_cmd: &str,
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let lang = ctx.lang;
    if !user_dir.exists() {
        return ItemOutcome::skipped(fmt_editor_not_found(lang, name));
    }
    let excl_rels = exclude_rel_set(ctx.subkeys);
    let mut total = CopyStats::default();
    for item in ["settings.json", "keybindings.json", "snippets", "profiles"] {
        if ctx.cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if !subkey_allowed(ctx.subkeys, &format!("code::{item}")) {
            continue;
        }
        let sp = user_dir.join(item);
        if sp.exists() {
            let copy_opts = CopyOptions {
                exclude_dirs: &[],
                exclude_exts: &[],
                exclude_rel_paths: &excl_rels,
                rel_prefix: item,
                mode: ctx.mode,
                mirror: ctx.mirror,
                cancel: ctx.cancel,
            };
            total.merge(copy_path_with_options(
                &sp,
                &dest.join(item),
                &copy_opts,
                on_bytes,
            ));
        }
    }
    let mut wrote_ext = false;
    if subkey_allowed(ctx.subkeys, "code::extensions") && !total.cancelled {
        let mut cmd = hidden_cmd("cmd");
        cmd.args(["/c", cli_cmd, "--list-extensions"]);
        if let Ok((true, _, out, _)) =
            run_cmd_capture_timeout(cmd, Duration::from_secs(45), ctx.cancel)
        {
            if !out.is_empty() && atomic_write(&dest.join("extensions.txt"), out.as_bytes()).is_ok()
            {
                wrote_ext = true;
            }
        }
    }
    let out = summarize_copy_stats_lang(&fmt_editor_backed_up(lang, name), total, lang);
    if wrote_ext && matches!(out.status, super::OutcomeStatus::Skipped) {
        return ItemOutcome::ok(fmt_editor_backed_up(lang, name));
    }
    out
}

pub(super) fn restore_code_editor_opts(
    name: &str,
    user_dir: &Path,
    cli_cmd: &str,
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let proc_exe = match cli_cmd {
        "code" => "Code.exe",
        "cursor" => "Cursor.exe",
        _ => "",
    };
    if !proc_exe.is_empty() && is_process_running(proc_exe) {
        return ItemOutcome::warn(crate::i18n::fmt_process_running(lang, proc_exe));
    }
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut total = CopyStats::default();
    for item in ["settings.json", "keybindings.json", "snippets", "profiles"] {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            total.cancelled = true;
            break;
        }
        if let Some(names) = &selected_names {
            if !names.contains(item) {
                continue;
            }
        }
        if excl_rels.contains(&normalize_rel_key(item)) {
            continue;
        }
        let sp = src.join(item);
        if sp.exists() {
            let copy_opts = CopyOptions {
                exclude_dirs: &[],
                exclude_exts: &[],
                exclude_rel_paths: &excl_rels,
                rel_prefix: item,
                mode: CopyMode::Full,
                mirror: false,
                cancel,
            };
            total.merge(copy_path_with_options(
                &sp,
                &user_dir.join(item),
                &copy_opts,
                &mut |_| {},
            ));
        }
    }
    if total.cancelled {
        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
    }

    let mut ext_ok = 0usize;
    let mut ext_fail = 0usize;
    let ext_allowed = selected_names
        .as_ref()
        .is_none_or(|names| names.contains("extensions.txt"))
        && !excl_rels.contains("extensions.txt");
    let ext_file = src.join("extensions.txt");
    if ext_allowed && ext_file.exists() {
        let mut probe_cmd = hidden_cmd("cmd");
        probe_cmd.args(["/c", cli_cmd, "--version"]);
        let cli_available = run_cmd_capture_timeout(probe_cmd, Duration::from_secs(8), cancel)
            .map(|(s, _, _, _)| s)
            .unwrap_or(false);
        if let Ok(content) = read_text_no_bom(&ext_file) {
            let ids: Vec<&str> = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            if !cli_available {
                ext_fail = ids.len();
            } else {
                for line in ids {
                    if cancel.is_some_and(CancelToken::is_cancelled) {
                        return ItemOutcome::warn(tr(lang, K::TitleCancelled));
                    }
                    if validate_safe_cli_id(line).is_err() {
                        ext_fail += 1;
                        continue;
                    }
                    let mut cmd = hidden_cmd("cmd");
                    cmd.args(["/c", cli_cmd, "--install-extension", line]);
                    let ok = run_cmd_capture_timeout(cmd, Duration::from_secs(120), cancel)
                        .map(|(s, _, _, _)| s)
                        .unwrap_or(false);
                    if ok {
                        ext_ok += 1;
                    } else {
                        ext_fail += 1;
                    }
                }
            }
        }
    }

    if total.files == 0
        && total.unchanged == 0
        && total.errors.is_empty()
        && ext_ok == 0
        && ext_fail == 0
    {
        return ItemOutcome::skipped(tr(lang, K::OutNothingToCopy));
    }

    let note = if ext_ok + ext_fail > 0 {
        fmt_editor_restored_ext(lang, name, total.files, ext_ok, ext_fail)
    } else {
        fmt_editor_restored(lang, name, total.files)
    };
    if ext_fail > 0 || !total.errors.is_empty() {
        ItemOutcome::warn(note)
    } else {
        ItemOutcome::ok(note)
    }
}

pub(super) fn terminal_ps_pairs() -> Vec<(String, PathBuf)> {
    let local = appdata_local();
    let docs = shell_folder("Personal", "Documents");
    vec![
        (
            "WindowsTerminal_settings.json".into(),
            local
                .join("Packages")
                .join("Microsoft.WindowsTerminal_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
        ),
        (
            "WindowsTerminalPreview_settings.json".into(),
            local
                .join("Packages")
                .join("Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
        ),
        (
            "PS7_profile.ps1".into(),
            docs.join("PowerShell")
                .join("Microsoft.PowerShell_profile.ps1"),
        ),
        (
            "PS5_profile.ps1".into(),
            docs.join("WindowsPowerShell")
                .join("Microsoft.PowerShell_profile.ps1"),
        ),
    ]
}

pub(super) fn backup_terminal_ps_ctx(
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    backup_folder_pairs_ctx(&terminal_ps_pairs(), dest, false, ctx, on_bytes)
}

pub(super) fn restore_terminal_ps_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    restore_folder_pairs_opts(&terminal_ps_pairs(), src, subkeys, lang, cancel)
}
