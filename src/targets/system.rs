use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::fs_ops::{
    copy_path_with_mode, copy_path_with_options, copy_selected_entries_with_options,
    normalize_rel_key, CopyMode, CopyOptions, CopyStats,
};
use crate::i18n::{
    fmt_env_applied, fmt_env_exported, fmt_env_json_err, fmt_env_read_err, fmt_hosts_admin_fail,
    fmt_partial_export, fmt_reg_exported, fmt_reg_imported, fmt_reg_partial, fmt_tasks_exported,
    fmt_wifi_exported, fmt_wifi_imported, fmt_wifi_partial, tr, Lang, K,
};
use crate::win::{
    appdata_local, atomic_write, broadcast_font_change, broadcast_setting_change, hidden_cmd,
    merge_path_entries, ps_quote, read_text_no_bom, reg_enum_string_values, reg_query_string,
    reg_set_hkcu_string, register_font_file_live, run_cmd_capture_timeout, run_ps, wifi_native,
    CancelToken,
};

use super::common::{
    create_pre_restore_dir_in, pre_backup_bytes, pre_backup_file_if_exists, pre_restore_root,
    safe_file_stem, summarize_copy_stats_lang,
};
use super::tree::{entry_name_set, exclude_rel_set, subkey_allowed};
use super::{BackupExecCtx, ItemOutcome};

fn format_env_table(vars: &[(String, String, bool)]) -> String {
    let mut out = String::new();
    for (k, v, expand) in vars {
        let kind = if *expand { "EXPAND" } else { "SZ" };
        out.push_str(&format!("{k:<32} [{kind}] = {v}\r\n"));
    }
    out
}

pub(super) fn backup_env_vars(dest: &Path, lang: Lang) -> ItemOutcome {
    let user_vars = match reg_enum_string_values(false, "Environment") {
        Ok(v) => v,
        Err(e) => return ItemOutcome::err(e.to_string()),
    };
    let sys_vars = reg_enum_string_values(
        true,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    )
    .unwrap_or_default();

    let mut json_map = BTreeMap::<String, String>::new();
    let mut meta_expand = BTreeMap::<String, bool>::new();
    for (k, v, expand) in &user_vars {
        json_map.insert(k.clone(), v.clone());
        meta_expand.insert(k.clone(), *expand);
    }

    let json = match serde_json::to_string_pretty(&json_map) {
        Ok(j) => j,
        Err(e) => return ItemOutcome::err(e.to_string()),
    };
    if let Err(e) = atomic_write(&dest.join("User_EnvVars.json"), json.as_bytes()) {
        return ItemOutcome::err(e.to_string());
    }
    if let Ok(meta_json) = serde_json::to_string_pretty(&meta_expand) {
        let _ = atomic_write(&dest.join("User_EnvVars_meta.json"), meta_json.as_bytes());
    }
    let _ = atomic_write(
        &dest.join("User_EnvVars.txt"),
        format_env_table(&user_vars).as_bytes(),
    );
    let _ = atomic_write(
        &dest.join("System_EnvVars.txt"),
        format_env_table(&sys_vars).as_bytes(),
    );
    let path_entries: Vec<String> = std::env::var("PATH")
        .unwrap_or_default()
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let _ = atomic_write(
        &dest.join("PATH_entries.txt"),
        path_entries.join("\r\n").as_bytes(),
    );

    ItemOutcome::ok(fmt_env_exported(lang, &user_vars.len().to_string()))
}

pub(super) fn restore_env_vars(src: &Path, lang: Lang) -> ItemOutcome {
    let json_path = src.join("User_EnvVars.json");
    if !json_path.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutEnvNotFound));
    }
    let content = match read_text_no_bom(&json_path) {
        Ok(c) => c,
        Err(e) => return ItemOutcome::err(fmt_env_read_err(lang, &e.to_string())),
    };
    let map: Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => return ItemOutcome::err(fmt_env_json_err(lang, &e.to_string())),
    };
    let Some(obj) = map.as_object() else {
        return ItemOutcome::skipped(tr(lang, K::OutEnvEmpty));
    };
    if obj.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutEnvEmpty));
    }

    // Read optional REG_EXPAND_SZ metadata map from modern snapshots
    let meta_expand: BTreeMap<String, bool> = read_text_no_bom(&src.join("User_EnvVars_meta.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    // Pre-restore safety snapshot of current HKCU\Environment
    if let Ok(existing_vars) = reg_enum_string_values(false, "Environment") {
        if !existing_vars.is_empty() {
            let mut snap_map = BTreeMap::new();
            for (k, v, _) in existing_vars {
                snap_map.insert(k, v);
            }
            if let Ok(snap_json) = serde_json::to_string_pretty(&snap_map) {
                pre_backup_bytes("env", "User_EnvVars_before.json", snap_json.as_bytes());
            }
        }
    }

    let mut applied = 0usize;
    let mut errors = Vec::new();
    for (k, val) in obj {
        let v_str = match val {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        if k.eq_ignore_ascii_case("Path") {
            let current = reg_query_string(false, "Environment", "Path").unwrap_or_default();
            let merged = merge_path_entries(&current, &v_str);
            let expand = meta_expand
                .get(k)
                .copied()
                .unwrap_or_else(|| merged.contains('%'));
            match reg_set_hkcu_string("Environment", "Path", &merged, expand) {
                Ok(()) => applied += 1,
                Err(e) => errors.push(format!("Path: {e}")),
            }
        } else {
            let expand = meta_expand
                .get(k)
                .copied()
                .unwrap_or_else(|| v_str.contains('%'));
            match reg_set_hkcu_string("Environment", k, &v_str, expand) {
                Ok(()) => applied += 1,
                Err(e) => errors.push(format!("{k}: {e}")),
            }
        }
    }

    if applied > 0 {
        broadcast_setting_change("Environment");
    }

    if errors.is_empty() {
        ItemOutcome::ok(fmt_env_applied(lang, &applied.to_string()))
    } else if applied > 0 {
        ItemOutcome::warn(format!(
            "{} ({})",
            fmt_env_applied(lang, &applied.to_string()),
            errors.join("; ")
        ))
    } else {
        ItemOutcome::err(errors.join("; "))
    }
}

pub(super) fn backup_hosts(dest: &Path, mode: CopyMode, lang: Lang) -> ItemOutcome {
    let hosts = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    let stats = copy_path_with_mode(hosts, &dest.join("hosts"), &[], &[], mode);
    summarize_copy_stats_lang(tr(lang, K::OutHostsCopied), stats, lang)
}

pub(super) fn restore_hosts(src: &Path, lang: Lang) -> ItemOutcome {
    let src_file = src.join("hosts");
    if !src_file.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutHostsMissing));
    }
    let dst_file = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    pre_backup_file_if_exists("hosts", dst_file);
    match fs::copy(&src_file, dst_file) {
        Ok(_) => ItemOutcome::ok(tr(lang, K::OutHostsRestored)),
        Err(e) => ItemOutcome::err(fmt_hosts_admin_fail(lang, &e.to_string())),
    }
}

pub(super) fn backup_registry_opts(
    dest: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let keys = [
        (
            "HKCU_Run.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
        ),
        (
            "HKLM_Run.reg",
            r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run",
        ),
        (
            "Explorer_Advanced.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        ),
        (
            "Themes_Personalize.reg",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        ),
        ("Desktop.reg", r"HKCU\Control Panel\Desktop"),
    ];

    let mut exported = 0usize;
    for (file, key) in keys {
        if !subkey_allowed(subkeys, &format!("reg::{file}")) {
            continue;
        }
        let out_file = dest.join(file);
        let mut cmd = hidden_cmd("reg");
        cmd.args(["export", key, &out_file.to_string_lossy(), "/y"]);
        if let Ok((true, _, _, _)) = run_cmd_capture_timeout(cmd, Duration::from_secs(20), None) {
            exported += 1;
        }
    }

    if exported == 0 {
        ItemOutcome::warn(tr(lang, K::OutRegNoneExported))
    } else {
        ItemOutcome::ok(fmt_reg_exported(lang, exported))
    }
}

pub(super) fn restore_registry_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let Ok(entries) = fs::read_dir(src) else {
        return ItemOutcome::skipped(tr(lang, K::OutRegFolderMissing));
    };
    // Take pre-restore backup of standard HKCU registry keys before importing .reg
    if let Some(pre_dir) = create_pre_restore_dir_in(&pre_restore_root(), "registry") {
        for (fname, key) in [
            (
                "HKCU_Run_before.reg",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            ),
            (
                "Explorer_Advanced_before.reg",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
            ),
            (
                "Themes_Personalize_before.reg",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            ),
            ("Desktop_before.reg", r"HKCU\Control Panel\Desktop"),
        ] {
            let mut cmd = hidden_cmd("reg");
            cmd.args(["export", key, &pre_dir.join(fname).to_string_lossy(), "/y"]);
            let _ = run_cmd_capture_timeout(cmd, Duration::from_secs(10), None);
        }
    }
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut imported = 0usize;
    let mut failed: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("reg") {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(names) = &selected_names {
                if !names.contains(&name) {
                    continue;
                }
            }
            if excl_rels.contains(&normalize_rel_key(&name)) {
                continue;
            }
            let mut cmd = hidden_cmd("reg");
            cmd.args(["import", &p.to_string_lossy()]);
            let ok = run_cmd_capture_timeout(cmd, Duration::from_secs(20), None)
                .map(|(s, _, _, _)| s)
                .unwrap_or(false);
            if ok {
                imported += 1;
            } else {
                failed.push(name);
            }
        }
    }
    if failed.is_empty() && imported > 0 {
        broadcast_setting_change("Policy");
        ItemOutcome::ok(fmt_reg_imported(lang, imported))
    } else if imported == 0 && failed.is_empty() {
        ItemOutcome::skipped(tr(lang, K::OutRegNoneFound))
    } else {
        ItemOutcome::warn(fmt_reg_partial(lang, imported, &failed.join(", ")))
    }
}

pub(super) fn backup_fonts_ctx(
    dest: &Path,
    ctx: &BackupExecCtx<'_>,
    on_bytes: &mut dyn FnMut(&CopyStats),
) -> ItemOutcome {
    let dir = appdata_local()
        .join("Microsoft")
        .join("Windows")
        .join("Fonts");
    if !dir.exists() {
        return ItemOutcome::skipped(tr(ctx.lang, K::OutFontsFolderMissing));
    }
    let excl_rels = exclude_rel_set(ctx.subkeys);
    let copy_opts = CopyOptions {
        exclude_dirs: &[],
        exclude_exts: &[],
        exclude_rel_paths: &excl_rels,
        rel_prefix: "",
        mode: ctx.mode,
        mirror: ctx.mirror,
        cancel: ctx.cancel,
    };
    let stats = match entry_name_set(ctx.subkeys) {
        Some(names) => copy_selected_entries_with_options(
            &dir,
            &dest.join("Files"),
            &names,
            &copy_opts,
            on_bytes,
        ),
        None => copy_path_with_options(&dir, &dest.join("Files"), &copy_opts, on_bytes),
    };
    let reg_out = dest.join("HKCU_Fonts.reg");
    let mut reg_cmd = hidden_cmd("reg");
    reg_cmd.args([
        "export",
        r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts",
        &reg_out.to_string_lossy(),
        "/y",
    ]);
    let _ = run_cmd_capture_timeout(reg_cmd, Duration::from_secs(15), ctx.cancel);
    summarize_copy_stats_lang(tr(ctx.lang, K::OutFontsBackedUp), stats, ctx.lang)
}

fn decode_reg_file_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let s = String::from_utf8_lossy(bytes);
        s.trim_start_matches('\u{FEFF}').to_string()
    }
}

fn parse_reg_quoted_str(s: &str) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = 1usize;
    let mut chars = s[1..].char_indices();
    while let Some((off, ch)) = chars.next() {
        match ch {
            '\\' => {
                if let Some((_, esc)) = chars.next() {
                    out.push(esc);
                } else {
                    return None;
                }
            }
            '"' => {
                i += off + 1;
                return Some((out, &s[i..]));
            }
            other => out.push(other),
        }
    }
    None
}

pub(super) fn parse_fonts_reg_entries(bytes: &[u8]) -> Vec<(String, String)> {
    let text = decode_reg_file_text(bytes);
    let mut in_fonts_section = false;
    let mut entries = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            in_fonts_section = inner
                .to_ascii_lowercase()
                .ends_with(r"\windows nt\currentversion\fonts");
            continue;
        }
        if !in_fonts_section || !line.starts_with('"') {
            continue;
        }
        let Some((name, rest)) = parse_reg_quoted_str(line) else {
            continue;
        };
        let Some(after_eq) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        if let Some((val, _)) = parse_reg_quoted_str(after_eq.trim_start()) {
            if !name.is_empty() && !val.is_empty() {
                entries.push((name, val));
            }
        }
    }
    entries
}

pub(super) fn restore_fonts_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let files_src = src.join("Files");
    if !files_src.exists() {
        return ItemOutcome::skipped(tr(lang, K::OutFontsMissing));
    }
    let dir = appdata_local()
        .join("Microsoft")
        .join("Windows")
        .join("Fonts");
    let excl_rels = exclude_rel_set(subkeys);
    let copy_opts = CopyOptions {
        exclude_dirs: &[],
        exclude_exts: &[],
        exclude_rel_paths: &excl_rels,
        rel_prefix: "",
        mode: CopyMode::Full,
        mirror: false,
        cancel,
    };
    let stats = match entry_name_set(subkeys) {
        Some(names) => {
            copy_selected_entries_with_options(&files_src, &dir, &names, &copy_opts, &mut |_| {})
        }
        None => copy_path_with_options(&files_src, &dir, &copy_opts, &mut |_| {}),
    };

    const FONTS_REG_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
    let mut registered_files = HashSet::<String>::new();
    let reg_file = src.join("HKCU_Fonts.reg");
    if let Ok(bytes) = fs::read(&reg_file) {
        for (font_name, old_path) in parse_fonts_reg_entries(&bytes) {
            let Some(fname) = Path::new(&old_path).file_name().and_then(|f| f.to_str()) else {
                continue;
            };
            let new_path = dir.join(fname);
            if new_path.is_file() {
                let _ = reg_set_hkcu_string(
                    FONTS_REG_KEY,
                    &font_name,
                    &new_path.to_string_lossy(),
                    false,
                );
                register_font_file_live(&new_path);
                registered_files.insert(fname.to_ascii_lowercase());
            }
        }
    }

    // Fallback: ensure copied font binaries not listed in HKCU_Fonts.reg are also registered
    let mut live_added = 0usize;
    if let Ok(rd) = fs::read_dir(&dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            if matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc" | "fon")) {
                let fname = ent.file_name().to_string_lossy().to_string();
                let key = fname.to_ascii_lowercase();
                if !registered_files.contains(&key) && files_src.join(&fname).is_file() {
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(&fname);
                    let label = format!("{stem} (TrueType)");
                    let _ = reg_set_hkcu_string(FONTS_REG_KEY, &label, &p.to_string_lossy(), false);
                    register_font_file_live(&p);
                }
                live_added += 1;
            }
        }
    }
    if live_added > 0 || !registered_files.is_empty() {
        broadcast_font_change();
    }

    summarize_copy_stats_lang(tr(lang, K::OutFontsRestored), stats, lang)
}

pub(super) fn backup_scheduled_tasks(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
if (Get-Command Get-ScheduledTask -ErrorAction SilentlyContinue) {{
    $tasks = Get-ScheduledTask -ErrorAction SilentlyContinue |
        Where-Object {{ $_.TaskPath -notlike '\Microsoft\*' -and $_.TaskName -notlike 'User_*' }}
    $count = 0
    foreach ($t in $tasks) {{
        $prefix = ($t.TaskPath.Trim('\') -replace '[\\/:*?"<>|]', '_')
        $tname = ($t.TaskName -replace '[\\/:*?"<>|]', '_')
        $safe = if ($prefix) {{ $prefix + '__' + $tname }} else {{ $tname }}
        $xml = Export-ScheduledTask -TaskName $t.TaskName -TaskPath $t.TaskPath -ErrorAction SilentlyContinue
        if ($xml) {{
            $xml | Out-File (Join-Path $dest ($safe + '.xml')) -Encoding UTF8
            $count++
        }}
    }}
    Write-Output ("TASKS=" + $count)
}} else {{
    schtasks /query /fo CSV /v > (Join-Path $dest 'ScheduledTasks.csv') 2>$null
    Write-Output 'FALLBACK_CSV'
}}
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, out)) => {
            if out.lines().any(|l| l.trim() == "FALLBACK_CSV") {
                return ItemOutcome::ok(tr(lang, K::OutTasksFallback));
            }
            let count = out
                .lines()
                .find(|l| l.starts_with("TASKS="))
                .and_then(|l| l.strip_prefix("TASKS="))
                .unwrap_or("0");
            if count == "0" {
                ItemOutcome::skipped(tr(lang, K::OutTasksNone))
            } else {
                ItemOutcome::ok(fmt_tasks_exported(lang, count))
            }
        }
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

pub(super) fn backup_system_ref(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
dism /online /get-drivers /format:table > (Join-Path $dest 'DriversList.txt') 2>$null
pnputil /enum-drivers > (Join-Path $dest 'DriversDetailed.txt') 2>$null
Get-Service | Select-Object Name, DisplayName, Status, StartType | Export-Csv (Join-Path $dest 'Services.csv') -NoTypeInformation -Encoding UTF8
powercfg /list > (Join-Path $dest 'PowerPlans.txt') 2>$null
powercfg /query >> (Join-Path $dest 'PowerPlans.txt') 2>$null
systeminfo > (Join-Path $dest 'SystemInfo.txt') 2>$null
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutSysRefOk)),
        Ok((false, out)) => ItemOutcome::warn(fmt_partial_export(lang, &out)),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

pub(super) fn parse_netsh_profiles_output(text: &str) -> Vec<String> {
    let mut current_section = Vec::<String>::new();
    let mut last_non_empty = Vec::<String>::new();
    let mut saw_separator = false;

    for line in text.lines() {
        let trimmed = line.trim();
        let is_sep =
            trimmed.len() >= 4 && trimmed.chars().all(|c| c == '-' || c == '=' || c == '_');
        if is_sep {
            if !current_section.is_empty() {
                last_non_empty = std::mem::take(&mut current_section);
            }
            saw_separator = true;
            continue;
        }
        if !saw_separator {
            continue;
        }
        if let Some((lhs, rhs)) = line.split_once(':') {
            let l = lhs.trim();
            let r = rhs.trim();
            if !l.is_empty() && !r.is_empty() && !(r.starts_with('<') && r.ends_with('>')) {
                current_section.push(r.to_string());
            }
        }
    }
    if !current_section.is_empty() {
        current_section
    } else {
        last_non_empty
    }
}

pub(super) fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let val = xml[start..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

pub(super) fn list_wifi_ssids() -> Vec<String> {
    #[cfg(windows)]
    if let Some(native) = wifi_native::list_ssids() {
        return native;
    }
    let mut cmd = hidden_cmd("netsh");
    cmd.args(["wlan", "show", "profiles"]);
    let Ok((true, _, text, _)) = run_cmd_capture_timeout(cmd, Duration::from_secs(15), None) else {
        return Vec::new();
    };
    parse_netsh_profiles_output(&text)
}

pub(super) fn backup_wifi_opts(
    dest: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let profiles_dir = dest.join("profiles");
    let _ = fs::create_dir_all(&profiles_dir);
    let ssids: Vec<String> = list_wifi_ssids()
        .into_iter()
        .filter(|ssid| subkey_allowed(subkeys, &format!("wifi::{ssid}")))
        .collect();
    if ssids.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutWifiNone));
    }

    let mut exported = 0usize;
    let mut pw_dump = String::new();

    #[cfg(windows)]
    {
        let filter_set: HashSet<String> = ssids.iter().cloned().collect();
        if let Some(native_xmls) = wifi_native::export_profiles_xml(Some(&filter_set)) {
            for (ssid, xml) in native_xmls {
                let fname = format!("Wi-Fi-{}.xml", safe_file_stem(&ssid));
                if atomic_write(&profiles_dir.join(&fname), xml.as_bytes()).is_ok() {
                    exported += 1;
                }
                pw_dump.push_str(&format!("=== {ssid} ===\r\n"));
                match extract_xml_tag(&xml, "keyMaterial") {
                    Some(key) => pw_dump.push_str(&format!("Key Content: {key}\r\n\r\n")),
                    None => pw_dump.push_str("Key Content: <open/enterprise>\r\n\r\n"),
                }
            }
            let _ = atomic_write(&dest.join("AllPasswords.txt"), pw_dump.as_bytes());
            if exported == 0 {
                return ItemOutcome::warn(tr(lang, K::OutWifiExportNone));
            }
            return ItemOutcome::ok(fmt_wifi_exported(lang, exported));
        }
    }

    for ssid in &ssids {
        let name_arg = format!("name={ssid}");
        let folder_arg = format!("folder={}", profiles_dir.to_string_lossy());
        let mut exp_cmd = hidden_cmd("netsh");
        exp_cmd.args([
            "wlan",
            "export",
            "profile",
            &name_arg,
            &folder_arg,
            "key=clear",
        ]);
        if run_cmd_capture_timeout(exp_cmd, Duration::from_secs(15), None)
            .map(|(ok, _, _, _)| ok)
            .unwrap_or(false)
        {
            exported += 1;
        }
        pw_dump.push_str(&format!("=== {ssid} ===\r\n"));
        let mut show_cmd = hidden_cmd("netsh");
        show_cmd.args(["wlan", "show", "profile", &name_arg, "key=clear"]);
        if let Ok((_, _, out, _)) = run_cmd_capture_timeout(show_cmd, Duration::from_secs(15), None)
        {
            pw_dump.push_str(&out);
            pw_dump.push_str("\r\n");
        }
    }
    let _ = atomic_write(&dest.join("AllPasswords.txt"), pw_dump.as_bytes());

    if exported == 0 {
        ItemOutcome::warn(tr(lang, K::OutWifiExportNone))
    } else {
        ItemOutcome::ok(fmt_wifi_exported(lang, exported))
    }
}

pub(super) fn restore_wifi_opts(
    src: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
) -> ItemOutcome {
    let profiles_dir = src.join("profiles");
    let Ok(entries) = fs::read_dir(&profiles_dir) else {
        return ItemOutcome::skipped(tr(lang, K::OutWifiNoXmlInBak));
    };
    let selected_names = entry_name_set(subkeys);
    let excl_rels = exclude_rel_set(subkeys);
    let mut added = 0usize;
    let mut failed = 0usize;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("xml") {
            let fname = entry.file_name().to_string_lossy().to_string();
            if let Some(names) = &selected_names {
                if !names.contains(&fname) {
                    continue;
                }
            }
            if excl_rels.contains(&normalize_rel_key(&fname)) {
                continue;
            }
            #[cfg(windows)]
            let native_ok = read_text_no_bom(&p)
                .ok()
                .is_some_and(|xml| wifi_native::import_profile_xml(&xml).is_ok());
            #[cfg(not(windows))]
            let native_ok = false;

            let ok = if native_ok {
                true
            } else {
                let arg = format!("filename={}", p.to_string_lossy());
                let mut cmd = hidden_cmd("netsh");
                cmd.args(["wlan", "add", "profile", &arg]);
                run_cmd_capture_timeout(cmd, Duration::from_secs(15), None)
                    .map(|(s, _, _, _)| s)
                    .unwrap_or(false)
            };
            if ok {
                added += 1;
            } else {
                failed += 1;
            }
        }
    }
    if added == 0 && failed == 0 {
        ItemOutcome::skipped(tr(lang, K::OutWifiNoXml))
    } else if failed == 0 {
        ItemOutcome::ok(fmt_wifi_imported(lang, added))
    } else {
        ItemOutcome::warn(fmt_wifi_partial(lang, added, failed))
    }
}

pub(super) fn backup_network_ref(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
ipconfig /all > (Join-Path $dest 'IPConfig.txt') 2>$null
if (Get-Command Get-NetAdapter -ErrorAction SilentlyContinue) {{
    Get-NetAdapter | Select-Object Name, InterfaceDescription, Status, MacAddress | Export-Csv (Join-Path $dest 'Adapters.csv') -NoTypeInformation -Encoding UTF8
    Get-DnsClientServerAddress | Export-Csv (Join-Path $dest 'DNS.csv') -NoTypeInformation -Encoding UTF8
}} else {{
    netsh interface ip show config > (Join-Path $dest 'NetshIPConfig.txt') 2>$null
}}
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutNetRefOk)),
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}

pub(super) fn backup_activation(dest: &Path, lang: Lang) -> ItemOutcome {
    let ps = format!(
        r#"
$dest = {dest}
$winOut = Join-Path $dest 'WindowsActivation.txt'
cscript //nologo "$env:SystemRoot\System32\slmgr.vbs" /dli > $winOut 2>$null
cscript //nologo "$env:SystemRoot\System32\slmgr.vbs" /dlv >> $winOut 2>$null
foreach ($op in @(
    'C:\Program Files\Microsoft Office\root\Office16\ospp.vbs',
    'C:\Program Files (x86)\Microsoft Office\root\Office16\ospp.vbs',
    'C:\Program Files\Microsoft Office\Office16\ospp.vbs',
    'C:\Program Files (x86)\Microsoft Office\Office16\ospp.vbs',
    'C:\Program Files\Microsoft Office\Office15\ospp.vbs',
    'C:\Program Files (x86)\Microsoft Office\Office15\ospp.vbs',
    'C:\Program Files\Microsoft Office\Office14\ospp.vbs',
    'C:\Program Files (x86)\Microsoft Office\Office14\ospp.vbs'
)) {{
    if (Test-Path $op) {{
        cscript //nologo $op /dstatus > (Join-Path $dest 'OfficeActivation.txt') 2>$null
        break
    }}
}}
Write-Output "OK"
"#,
        dest = ps_quote(dest)
    );
    match run_ps(&ps) {
        Ok((true, _)) => ItemOutcome::ok(tr(lang, K::OutActivationOk)),
        Ok((false, out)) => ItemOutcome::warn(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}
