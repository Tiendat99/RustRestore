use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use crate::i18n::{
    fmt_apps_exported, fmt_apps_partial_export, fmt_apps_reg_count, fmt_pkg_failed,
    fmt_pkg_install_log, fmt_pkg_installed, fmt_store_exported, tr, Lang, K,
};
use crate::win::{
    atomic_write, has_choco, has_scoop, has_winget, hidden_cmd, parse_winget_packages, ps_quote,
    run_cmd_capture_timeout, run_ps_with_timeout, validate_safe_cli_id, AppPackage, CancelToken,
    PackageSource,
};

use super::tree::subkey_allowed;
use super::ItemOutcome;

pub(super) fn backup_apps_list_opts(
    dest: &Path,
    subkeys: Option<&HashSet<String>>,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let mut notes = Vec::new();
    let mut reg_err: Option<String> = None;

    if subkey_allowed(subkeys, "apps::reg") {
        let ps = format!(
            r#"
$paths = @(
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$apps = Get-ItemProperty $paths -ErrorAction SilentlyContinue |
    Where-Object {{ $_.DisplayName }} |
    Select-Object DisplayName, DisplayVersion, Publisher, InstallDate, InstallLocation |
    Sort-Object DisplayName -Unique
$dest = {dest}
$apps | Export-Csv (Join-Path $dest 'InstalledApps.csv') -NoTypeInformation -Encoding UTF8
$apps | Format-Table -AutoSize | Out-String -Width 240 | Out-File (Join-Path $dest 'InstalledApps.txt') -Encoding UTF8
Write-Output ("APPS=" + $apps.Count)
"#,
            dest = ps_quote(dest)
        );

        match run_ps_with_timeout(&ps, Duration::from_secs(45), cancel) {
            Ok((true, out)) => {
                let count_str = out
                    .lines()
                    .find(|l| l.starts_with("APPS="))
                    .and_then(|l| l.strip_prefix("APPS="))
                    .unwrap_or("?");
                notes.push(fmt_apps_reg_count(lang, count_str));
            }
            Ok((false, out)) => reg_err = Some(out),
            Err(e) => reg_err = Some(e.to_string()),
        }
    }

    if subkey_allowed(subkeys, "apps::winget") && has_winget() {
        let wj = dest.join("WingetApps.json");
        let mut cmd = hidden_cmd("winget");
        cmd.args([
            "export",
            "-o",
            &wj.to_string_lossy(),
            "--accept-source-agreements",
        ]);
        if let Ok((ok, _, _, _)) = run_cmd_capture_timeout(cmd, Duration::from_secs(90), cancel) {
            if wj.exists() {
                let count = parse_winget_packages(&wj).len();
                let suffix = if ok { "" } else { tr(lang, K::SuffixPartial) };
                notes.push(format!("{count} winget{suffix}"));
            }
        }
    }

    if subkey_allowed(subkeys, "apps::scoop") && has_scoop() {
        let sj = dest.join("ScoopApps.json");
        let mut cmd = hidden_cmd("cmd");
        cmd.args(["/c", "scoop", "export"]);
        if let Ok((true, _, stdout, _)) =
            run_cmd_capture_timeout(cmd, Duration::from_secs(45), cancel)
        {
            if !stdout.is_empty() {
                let _ = atomic_write(&sj, stdout.as_bytes());
                let count = crate::win::parse_scoop_packages(&sj).len();
                notes.push(format!("{count} scoop"));
            }
        }
    }

    if subkey_allowed(subkeys, "apps::choco") && has_choco() {
        let cj = dest.join("ChocoApps.json");
        let mut ver_cmd = hidden_cmd("cmd");
        ver_cmd.args(["/c", "choco", "--version"]);
        let is_v1 = run_cmd_capture_timeout(ver_cmd, Duration::from_secs(10), cancel)
            .ok()
            .and_then(|(_, _, out, _)| {
                out.trim()
                    .split('.')
                    .next()
                    .and_then(|m| m.parse::<u32>().ok())
            })
            .is_some_and(|major| major < 2);
        let mut cmd = hidden_cmd("cmd");
        if is_v1 {
            cmd.args(["/c", "choco", "list", "--local-only", "--limit-output"]);
        } else {
            cmd.args(["/c", "choco", "list", "--limit-output"]);
        }
        if let Ok((true, _, text, _)) =
            run_cmd_capture_timeout(cmd, Duration::from_secs(45), cancel)
        {
            let pkgs: Vec<crate::win::WingetPackage> = text
                .lines()
                .filter_map(|line| {
                    let (id, ver) = line.trim().split_once('|')?;
                    if id.is_empty() || id.eq_ignore_ascii_case("chocolatey") {
                        return None;
                    }
                    Some(crate::win::WingetPackage {
                        id: id.trim().to_string(),
                        version: Some(ver.trim().to_string()),
                    })
                })
                .collect();
            if let Ok(json) = serde_json::to_string_pretty(&pkgs) {
                let _ = atomic_write(&cj, json.as_bytes());
                notes.push(format!("{} choco", pkgs.len()));
            }
        }
    }

    if let Some(err) = reg_err {
        ItemOutcome::warn(fmt_apps_partial_export(lang, &notes.join(", "), &err))
    } else if notes.is_empty() {
        ItemOutcome::skipped(tr(lang, K::OutAppsNoTargets))
    } else {
        ItemOutcome::ok(fmt_apps_exported(lang, &notes.join(", ")))
    }
}

pub(super) fn is_winget_already_present(code: Option<i32>, stdout: &str, stderr: &str) -> bool {
    const WINGET_NO_APPLICABLE_UPDATE: i32 = -1978335189; // 0x8A15002B
    if code == Some(WINGET_NO_APPLICABLE_UPDATE) {
        return true;
    }
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    combined.contains("already installed") || combined.contains("no available upgrade")
}

fn first_error_snippet(stdout: &str, stderr: &str) -> String {
    let raw = if !stderr.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    let line = raw
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() > 80 {
        let short: String = line.chars().take(77).collect();
        format!("{short}...")
    } else {
        line.to_string()
    }
}

pub(super) fn restore_packages(
    selected: &[AppPackage],
    lang: Lang,
    cancel: Option<&CancelToken>,
    log: &mut dyn FnMut(&str),
) -> ItemOutcome {
    if selected.is_empty() {
        return ItemOutcome::skipped(tr(lang, K::OutNoPkgsSelected));
    }

    let need_winget = selected.iter().any(|p| p.source == PackageSource::Winget);
    let need_scoop = selected.iter().any(|p| p.source == PackageSource::Scoop);
    let need_choco = selected
        .iter()
        .any(|p| p.source == PackageSource::Chocolatey);

    let wg_ok = !need_winget || has_winget();
    let sc_ok = !need_scoop || has_scoop();
    let ch_ok = !need_choco || has_choco();

    let mut installed = 0usize;
    let mut failed: Vec<String> = Vec::new();
    for (idx, pkg) in selected.iter().enumerate() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return ItemOutcome::warn(tr(lang, K::TitleCancelled));
        }
        log(&fmt_pkg_install_log(
            lang,
            idx + 1,
            selected.len(),
            pkg.source.label(),
            &pkg.id,
        ));

        let (ok, err_detail) = match pkg.source {
            PackageSource::Winget => {
                if !wg_ok {
                    (false, "winget missing".into())
                } else if let Err(e) = validate_safe_cli_id(&pkg.id) {
                    (false, e.to_string())
                } else {
                    let mut cmd = hidden_cmd("winget");
                    cmd.args([
                        "install",
                        "--id",
                        &pkg.id,
                        "--exact",
                        "--disable-interactivity",
                        "--accept-package-agreements",
                        "--accept-source-agreements",
                    ]);
                    match run_cmd_capture_timeout(cmd, Duration::from_secs(300), cancel) {
                        Ok((true, _, _, _)) => (true, String::new()),
                        Ok((false, code, out, err))
                            if is_winget_already_present(code, &out, &err) =>
                        {
                            (true, String::new())
                        }
                        Ok((false, _, out, err)) => (false, first_error_snippet(&out, &err)),
                        Err(e) => (false, e.to_string()),
                    }
                }
            }
            PackageSource::Scoop => {
                if !sc_ok {
                    (false, "scoop missing".into())
                } else if let Err(e) = validate_safe_cli_id(&pkg.id) {
                    (false, e.to_string())
                } else {
                    let mut cmd = hidden_cmd("cmd");
                    cmd.args(["/c", "scoop", "install", &pkg.id]);
                    match run_cmd_capture_timeout(cmd, Duration::from_secs(300), cancel) {
                        Ok((true, _, _, _)) => (true, String::new()),
                        Ok((false, _, out, err)) => (false, first_error_snippet(&out, &err)),
                        Err(e) => (false, e.to_string()),
                    }
                }
            }
            PackageSource::Chocolatey => {
                if !ch_ok {
                    (false, "choco missing".into())
                } else if let Err(e) = validate_safe_cli_id(&pkg.id) {
                    (false, e.to_string())
                } else {
                    let mut cmd = hidden_cmd("cmd");
                    cmd.args(["/c", "choco", "install", &pkg.id, "-y"]);
                    match run_cmd_capture_timeout(cmd, Duration::from_secs(300), cancel) {
                        Ok((true, _, _, _)) => (true, String::new()),
                        Ok((false, _, out, err)) => (false, first_error_snippet(&out, &err)),
                        Err(e) => (false, e.to_string()),
                    }
                }
            }
        };

        if ok {
            installed += 1;
        } else {
            if !err_detail.is_empty() {
                log(&format!("  [WARN] {}: {err_detail}", pkg.display_label()));
            }
            failed.push(pkg.display_label());
        }
    }

    if failed.is_empty() {
        ItemOutcome::ok(fmt_pkg_installed(lang, installed))
    } else {
        ItemOutcome::warn(fmt_pkg_failed(
            lang,
            installed,
            selected.len(),
            &failed.join(", "),
        ))
    }
}

pub(super) fn backup_store_apps(
    dest: &Path,
    lang: Lang,
    cancel: Option<&CancelToken>,
) -> ItemOutcome {
    let ps = format!(
        r#"
if (-not (Get-Command Get-AppxPackage -ErrorAction SilentlyContinue)) {{
    Write-Output 'UNSUPPORTED'
    exit 0
}}
$apps = Get-AppxPackage | Select-Object Name, PackageFullName, Version | Sort-Object Name
$apps | Export-Csv (Join-Path {dest} 'StoreApps.csv') -NoTypeInformation -Encoding UTF8
Write-Output ("COUNT=" + $apps.Count)
"#,
        dest = ps_quote(dest)
    );
    match run_ps_with_timeout(&ps, Duration::from_secs(45), cancel) {
        Ok((true, out)) => {
            if out.lines().any(|l| l.trim() == "UNSUPPORTED") {
                return ItemOutcome::skipped(tr(lang, K::OutStoreUnsupported));
            }
            let count = out
                .lines()
                .find(|l| l.starts_with("COUNT="))
                .and_then(|l| l.strip_prefix("COUNT="))
                .unwrap_or("?");
            ItemOutcome::ok(fmt_store_exported(lang, count))
        }
        Ok((false, out)) => ItemOutcome::err(out),
        Err(e) => ItemOutcome::err(e.to_string()),
    }
}
