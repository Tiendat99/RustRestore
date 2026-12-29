use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::cng::{dpapi_unprotect_str, zeroize_string, SecretString};
use crate::discovery::{prune_old_snapshots, resolve_default_backup_root};
use crate::fs_ops::format_bytes;
use crate::i18n::{
    fmt_auto_summary, fmt_err_invalid_hour, fmt_err_invalid_minute, fmt_sched_active,
    fmt_scheduled_task, load_or_detect_lang, tr, Lang, K,
};
use crate::runner::{
    normalize_backup_target_root, run_backup_sync, AppDataChoice, BackupOptions, BackupSelection,
    CustomChoice,
};
use crate::targets::{build_builtin_items, probe_all};
use crate::win::CancelToken;
use crate::win::{
    appdata_local, atomic_write, hidden_cmd, local_timestamps, read_text_no_bom,
    run_cmd_capture_timeout, run_ps_with_timeout,
};

pub const TASK_NAME: &str = "RustRestoreAutoBackup";
pub const CONFIG_FILENAME: &str = "rust-restore-auto.json";
pub const AUTO_LOG_FILENAME: &str = "AutoBackup.log";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScheduleFrequency {
    #[default]
    Daily,
    Weekly,
    OnLogon,
}

impl ScheduleFrequency {
    pub fn label_lang(self, lang: Lang) -> &'static str {
        match self {
            ScheduleFrequency::Daily => tr(lang, K::FreqDaily),
            ScheduleFrequency::Weekly => tr(lang, K::FreqWeekly),
            ScheduleFrequency::OnLogon => tr(lang, K::FreqOnLogon),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedAppData {
    pub scope_roaming: bool,
    pub folder: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AutoBackupConfig {
    pub backup_root: PathBuf,
    #[serde(default = "default_true")]
    pub incremental: bool,
    #[serde(default)]
    pub mirror: bool,
    #[serde(default = "default_keep_last")]
    pub keep_last_n: usize,
    #[serde(default)]
    pub frequency: ScheduleFrequency,
    #[serde(default = "default_weekly_day")]
    pub weekly_day: String,
    #[serde(default = "default_time_hhmm")]
    pub time_hhmm: String,
    #[serde(default)]
    pub builtin_ids: Vec<String>,
    #[serde(default = "default_true")]
    pub fallback_to_recommended_if_empty: bool,
    #[serde(default)]
    pub appdata: Vec<SavedAppData>,
    #[serde(default)]
    pub custom_paths: Vec<PathBuf>,
    #[serde(default)]
    pub builtin_subkeys: HashMap<String, HashSet<String>>,
    #[serde(default)]
    pub appdata_subkeys: HashMap<String, HashSet<String>>,
    #[serde(default)]
    pub custom_subkeys: HashMap<PathBuf, HashSet<String>>,
    #[serde(default)]
    pub encrypt: bool,
    #[serde(default)]
    pub encrypted_password_dpapi: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_keep_last() -> usize {
    5
}

fn default_weekly_day() -> String {
    "SUN".to_string()
}

fn default_time_hhmm() -> String {
    "22:00".to_string()
}

impl Default for AutoBackupConfig {
    fn default() -> Self {
        Self {
            backup_root: resolve_default_backup_root(),
            incremental: true,
            mirror: false,
            keep_last_n: 5,
            frequency: ScheduleFrequency::Daily,
            weekly_day: default_weekly_day(),
            time_hhmm: default_time_hhmm(),
            builtin_ids: Vec::new(),
            fallback_to_recommended_if_empty: true,
            appdata: Vec::new(),
            custom_paths: Vec::new(),
            builtin_subkeys: HashMap::new(),
            appdata_subkeys: HashMap::new(),
            custom_subkeys: HashMap::new(),
            encrypt: false,
            encrypted_password_dpapi: None,
        }
    }
}

#[cfg(test)]
pub fn validate_hhmm(raw: &str) -> Result<String> {
    validate_hhmm_lang(raw, Lang::En)
}

pub fn validate_hhmm_lang(raw: &str, lang: Lang) -> Result<String> {
    let t = raw.trim();
    let Some((h_str, m_str)) = t.split_once(':') else {
        bail!("{}", tr(lang, K::ErrTimeFormat));
    };
    let h: u32 = h_str
        .parse()
        .map_err(|_| anyhow::anyhow!("{}", fmt_err_invalid_hour(lang, t)))?;
    let m: u32 = m_str
        .parse()
        .map_err(|_| anyhow::anyhow!("{}", fmt_err_invalid_minute(lang, t)))?;
    if h > 23 || m > 59 {
        bail!("{}", tr(lang, K::ErrTimeRange));
    }
    Ok(format!("{h:02}:{m:02}"))
}

/// Resolve portable config location next to EXE if writable, else %LOCALAPPDATA%\RustRestore.
pub fn default_config_path() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join(CONFIG_FILENAME);
            if portable.is_file() {
                return portable;
            }
            let probe = dir.join(format!(".rr_write_probe_{}", std::process::id()));
            if OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe)
                .is_ok()
            {
                let _ = fs::remove_file(&probe);
                return portable;
            }
        }
    }
    appdata_local().join("RustRestore").join(CONFIG_FILENAME)
}

pub fn save_auto_config(path: &Path, cfg: &AutoBackupConfig) -> Result<()> {
    let json = serde_json::to_string_pretty(cfg).context("serialize auto-backup config")?;
    atomic_write(path, json.as_bytes()).with_context(|| format!("write {}", path.display()))
}

pub fn load_auto_config(path: &Path) -> Result<AutoBackupConfig> {
    let text = read_text_no_bom(path).with_context(|| format!("read {}", path.display()))?;
    let cfg: AutoBackupConfig = serde_json::from_str(&text).context("parse config JSON")?;
    Ok(cfg)
}

fn validate_task_arg_path(path: &Path, label: &str) -> Result<String> {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("{label} path is empty");
    }
    if trimmed.contains('"') || trimmed.chars().any(|c| c.is_control()) {
        bail!("{label} path contains invalid characters: {trimmed}");
    }
    Ok(trimmed.to_string())
}

/// Returns a warning if the executable appears to run from a volatile folder
/// (`\Downloads\` or `\Temp\`) where moving or cleaning files will silently
/// break a registered Windows Scheduled Task.
pub fn warn_if_volatile_portable_path(exe_path: &Path) -> Option<&'static str> {
    let norm = exe_path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if norm.contains("\\downloads\\") {
        Some("Rust Restore is running from a Downloads folder. Moving or clearing Downloads will break the scheduled task.")
    } else if norm.contains("\\temp\\") {
        Some("Rust Restore is running from a Temp folder. Windows cleanup may delete it and break the scheduled task.")
    } else {
        None
    }
}

/// Registers (or overwrites) the Windows Scheduled Task for unattended backups.
///
/// Note: Windows Task Scheduler stores absolute paths for `exe_path` and
/// `config_path`. If this portable executable is moved or run from a removable
/// drive whose letter changes, re-save the schedule to update the task.
/// Elevated (`/RL HIGHEST`) privileges are applied only when saved as Admin.
pub fn register_scheduled_task_with_day_lang(
    exe_path: &Path,
    config_path: &Path,
    freq: ScheduleFrequency,
    weekly_day: &str,
    time_hhmm: &str,
    lang: Lang,
) -> Result<String> {
    let valid_time = validate_hhmm_lang(time_hhmm, lang)?;
    let exe_arg = validate_task_arg_path(exe_path, "Executable")?;
    let cfg_arg = validate_task_arg_path(config_path, "Config")?;
    if !exe_path.is_file() {
        bail!("Executable path does not exist: {exe_arg}");
    }
    if !config_path.is_file() {
        bail!("Config path does not exist: {cfg_arg}");
    }
    let day_norm = match weekly_day.trim().to_ascii_uppercase().as_str() {
        "MON" | "TUE" | "WED" | "THU" | "FRI" | "SAT" | "SUN" => {
            weekly_day.trim().to_ascii_uppercase()
        }
        _ => "SUN".to_string(),
    };
    let tr_cmd = format!("\"{exe_arg}\" --auto-backup --config \"{cfg_arg}\"");

    let mut args = vec![
        "/Create".to_string(),
        "/F".to_string(),
        "/TN".to_string(),
        TASK_NAME.to_string(),
        "/TR".to_string(),
        tr_cmd,
    ];
    if crate::win::is_admin() {
        args.extend(["/RL".into(), "HIGHEST".into()]);
    }
    match freq {
        ScheduleFrequency::Daily => {
            args.extend([
                "/SC".into(),
                "DAILY".into(),
                "/ST".into(),
                valid_time.clone(),
            ]);
        }
        ScheduleFrequency::Weekly => {
            args.extend([
                "/SC".into(),
                "WEEKLY".into(),
                "/D".into(),
                day_norm,
                "/ST".into(),
                valid_time.clone(),
            ]);
        }
        ScheduleFrequency::OnLogon => {
            args.extend(["/SC".into(), "ONLOGON".into()]);
        }
    }

    let mut cmd = hidden_cmd("schtasks");
    cmd.args(&args);
    let (ok, _, stdout, stderr) = run_cmd_capture_timeout(cmd, Duration::from_secs(15), None)
        .context("Failed to execute schtasks.exe")?;
    if !ok {
        bail!(
            "schtasks /Create failed: {} {}",
            stderr.trim(),
            stdout.trim()
        );
    }

    Ok(match freq {
        ScheduleFrequency::OnLogon => fmt_scheduled_task(lang, freq.label_lang(lang), None),
        _ => fmt_scheduled_task(lang, freq.label_lang(lang), Some(&valid_time)),
    })
}

pub fn unregister_scheduled_task() -> Result<()> {
    let mut query_cmd = hidden_cmd("schtasks");
    query_cmd.args(["/Query", "/TN", TASK_NAME]);
    let (exists, _, _, _) = run_cmd_capture_timeout(query_cmd, Duration::from_secs(10), None)
        .context("Failed to execute schtasks.exe")?;
    if !exists {
        // Locale-independent: task does not exist on any Windows language.
        return Ok(());
    }

    let mut del_cmd = hidden_cmd("schtasks");
    del_cmd.args(["/Delete", "/F", "/TN", TASK_NAME]);
    let (ok, _, stdout, stderr) = run_cmd_capture_timeout(del_cmd, Duration::from_secs(10), None)
        .context("Failed to execute schtasks.exe")?;
    if !ok {
        bail!(
            "schtasks /Delete failed: {} {}",
            stderr.trim(),
            stdout.trim()
        );
    }
    Ok(())
}

pub fn parse_scheduled_task_csv(csv_line: &str) -> Option<(String, String)> {
    // Format from `schtasks /Query /FO CSV /NH`: "Host","TaskName","Next Run Time","Status"
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in csv_line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                fields.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    fields.push(cur.trim().to_string());
    if fields.len() >= 4 {
        Some((fields[3].clone(), fields[2].clone()))
    } else {
        None
    }
}

pub fn query_scheduled_task_status_lang(lang: Lang) -> String {
    let ps = format!(
        r#"
$t = Get-ScheduledTask -TaskName '{TASK_NAME}' -ErrorAction SilentlyContinue
if ($null -eq $t) {{ Write-Output 'NONE'; exit 0 }}
$i = Get-ScheduledTaskInfo -TaskName '{TASK_NAME}' -ErrorAction SilentlyContinue
$next = if ($i -and $i.NextRunTime -and $i.NextRunTime.Year -gt 1970) {{ $i.NextRunTime.ToString('yyyy-MM-dd HH:mm') }} else {{ '' }}
Write-Output ("OK|" + [string]$t.State + "|" + $next)
"#
    );
    if let Ok((true, out)) = run_ps_with_timeout(&ps, Duration::from_secs(8), None) {
        if let Some(line) = out.lines().map(str::trim).find(|l| !l.is_empty()) {
            if line == "NONE" {
                return tr(lang, K::SchedNotConfigured).to_string();
            }
            if let Some(rest) = line.strip_prefix("OK|") {
                let mut parts = rest.splitn(2, '|');
                let raw_state = parts.next().unwrap_or("").trim();
                let raw_next = parts.next().unwrap_or("").trim();
                let state = if raw_state.is_empty() || raw_state.eq_ignore_ascii_case("Ready") {
                    tr(lang, K::Ready)
                } else {
                    raw_state
                };
                let next_run = if raw_next.is_empty() {
                    tr(lang, K::SchedUnknown)
                } else {
                    raw_next
                };
                return fmt_sched_active(lang, state, next_run);
            }
        }
    }

    // Fallback to positional CSV from `schtasks /FO CSV /NH` (column indices independent of OS locale)
    let mut cmd = hidden_cmd("schtasks");
    cmd.args(["/Query", "/TN", TASK_NAME, "/FO", "CSV", "/NH"]);
    let Ok((ok, _, stdout, _)) = run_cmd_capture_timeout(cmd, Duration::from_secs(8), None) else {
        return tr(lang, K::SchedUnavailable).to_string();
    };
    if !ok {
        return tr(lang, K::SchedNotConfigured).to_string();
    }
    if let Some(line) = stdout.lines().find(|l| !l.trim().is_empty()) {
        if let Some((status, next_run)) = parse_scheduled_task_csv(line) {
            let st = if status.is_empty() {
                tr(lang, K::Ready).to_string()
            } else {
                status
            };
            let nr = if next_run.is_empty() {
                tr(lang, K::SchedUnknown).to_string()
            } else {
                next_run
            };
            return fmt_sched_active(lang, &st, &nr);
        }
    }
    tr(lang, K::SchedNotConfigured).to_string()
}

/// Run a headless backup using `cfg` (shared by `--auto-backup` and tests).
#[cfg(test)]
pub fn execute_auto_backup_with_config(cfg: &AutoBackupConfig) -> Result<String> {
    execute_auto_backup_with_config_lang(cfg, Lang::En)
}

fn append_auto_log(root: &Path, header: &str, lines: &[String]) {
    const MAX_LOG_BYTES: u64 = 512 * 1024;
    let log_path = root.join(AUTO_LOG_FILENAME);
    if fs::metadata(&log_path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let old = root.join(format!("{AUTO_LOG_FILENAME}.old"));
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&log_path, &old);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = writeln!(f, "{header}");
        for l in lines {
            let _ = writeln!(f, "  {l}");
        }
    }
}

pub fn execute_auto_backup_with_config_lang(cfg: &AutoBackupConfig, lang: Lang) -> Result<String> {
    execute_auto_backup_with_cancel(cfg, lang, None)
}

pub fn execute_auto_backup_with_cancel(
    cfg: &AutoBackupConfig,
    lang: Lang,
    cancel: Option<CancelToken>,
) -> Result<String> {
    execute_auto_backup_with_callbacks(cfg, lang, cancel, |_, _, _| {}, |_| {})
}

pub fn execute_auto_backup_with_callbacks(
    cfg: &AutoBackupConfig,
    lang: Lang,
    cancel: Option<CancelToken>,
    on_progress: impl FnMut(usize, usize, &str),
    mut on_log: impl FnMut(&str),
) -> Result<String> {
    let root = normalize_backup_target_root(cfg.backup_root.clone());
    fs::create_dir_all(&root).with_context(|| format!("create root {}", root.display()))?;

    let (stamp, created_iso) = local_timestamps();
    let res: Result<String> = (|| {
        let backup_dir = if cfg.incremental {
            root.join("Backup_Latest")
        } else {
            root.join(format!("Backup_{stamp}"))
        };

        let all_items = build_builtin_items();
        let picked_builtin = if cfg.builtin_ids.is_empty() && cfg.fallback_to_recommended_if_empty {
            probe_all(all_items)
                .into_iter()
                .filter(|p| p.suggested_on)
                .map(|p| p.item)
                .collect()
        } else {
            all_items
                .into_iter()
                .filter(|item| cfg.builtin_ids.iter().any(|id| id == &item.id))
                .collect()
        };

        let picked_appdata: Vec<AppDataChoice> = cfg
            .appdata
            .iter()
            .map(|a| AppDataChoice {
                scope_roaming: a.scope_roaming,
                folder: a.folder.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            })
            .collect();

        let picked_custom: Vec<CustomChoice> = cfg
            .custom_paths
            .iter()
            .map(|p| CustomChoice {
                path: p.clone(),
                badge: String::new(),
                checked: true,
                bytes: 0,
            })
            .collect();

        let secret_pw: Option<SecretString> = if cfg.encrypt {
            let blob = cfg
                .encrypted_password_dpapi
                .as_deref()
                .filter(|s| !s.is_empty())
                .context("Encrypted auto-backup enabled, but no DPAPI password is saved")?;
            Some(
                dpapi_unprotect_str(blob)
                    .context("Failed to unprotect scheduled backup password")?,
            )
        } else {
            None
        };

        let mut opts = BackupOptions {
            incremental: cfg.incremental,
            mirror: cfg.incremental && cfg.mirror,
            password: secret_pw.as_ref().map(|s| s.as_str().to_string()),
            builtin_subkeys: cfg.builtin_subkeys.clone(),
            appdata_subkeys: cfg.appdata_subkeys.clone(),
            custom_subkeys: cfg.custom_subkeys.clone(),
            lang,
            cancel,
            allow_downgrade_encrypted: false,
        };

        let selection = BackupSelection {
            builtin: picked_builtin,
            appdata: picked_appdata,
            custom: picked_custom,
        };

        let mut logs = Vec::new();
        let run_res = run_backup_sync(
            &backup_dir,
            &created_iso,
            selection,
            &opts,
            on_progress,
            |line| {
                on_log(line);
                logs.push(line.to_string());
            },
        );
        if let Some(ref mut pw) = opts.password {
            zeroize_string(pw);
        }
        let (_summary, sz) = match run_res {
            Ok(v) => v,
            Err(e) => {
                append_auto_log(&root, &format!("[ERR] {created_iso}: {e:#}"), &logs);
                return Err(e);
            }
        };

        let had_item_err = logs.iter().any(|l| l.starts_with("[ERR]"));
        let had_backed_up_item = logs.iter().any(|l| l.starts_with("[OK]"));
        let pruned =
            if !cfg.incremental && cfg.keep_last_n > 0 && !had_item_err && had_backed_up_item {
                prune_old_snapshots(&root, cfg.keep_last_n).len()
            } else {
                0
            };

        let mode_lbl = if cfg.incremental {
            tr(lang, K::SummaryModeInc)
        } else {
            tr(lang, K::SummaryModeSnap)
        };
        let summary = fmt_auto_summary(
            lang,
            &created_iso,
            mode_lbl,
            &backup_dir.display().to_string(),
            &format_bytes(sz),
            pruned,
        );
        append_auto_log(&root, &summary, &logs);
        Ok(summary)
    })();

    if let Err(ref e) = res {
        append_auto_log(&root, &format!("[ERR] {created_iso}: {e:#}"), &[]);
    }
    res
}

pub fn run_headless_auto_backup(config_path: Option<&Path>) -> Result<String> {
    let cfg = match config_path {
        Some(explicit) => load_auto_config(explicit)
            .with_context(|| format!("Auto-backup config not found: {}", explicit.display()))?,
        None => {
            let def = default_config_path();
            if def.is_file() {
                load_auto_config(&def)?
            } else {
                AutoBackupConfig::default()
            }
        }
    };
    let lang = load_or_detect_lang();
    execute_auto_backup_with_config_lang(&cfg, lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_hhmm_accepts_valid_and_rejects_invalid() {
        assert_eq!(validate_hhmm("9:5").unwrap(), "09:05");
        assert_eq!(validate_hhmm("22:30").unwrap(), "22:30");
        assert_eq!(validate_hhmm("00:00").unwrap(), "00:00");
        assert_eq!(validate_hhmm("23:59").unwrap(), "23:59");
        assert!(validate_hhmm("24:00").is_err());
        assert!(validate_hhmm("12:60").is_err());
        assert!(validate_hhmm("2200").is_err());
    }

    #[test]
    fn config_round_trip_and_headless_incremental_auto_backup_work() {
        let base = std::env::temp_dir().join(format!("rr_sched_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("custom_src");
        let root = base.join("backups");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("notes.txt"), b"important").unwrap();

        let cfg = AutoBackupConfig {
            backup_root: root.clone(),
            incremental: true,
            keep_last_n: 3,
            frequency: ScheduleFrequency::Weekly,
            time_hhmm: "21:15".into(),
            builtin_ids: Vec::new(),
            fallback_to_recommended_if_empty: false,
            appdata: Vec::new(),
            custom_paths: vec![src.clone()],
            ..Default::default()
        };
        let cfg_path = base.join("auto.json");
        save_auto_config(&cfg_path, &cfg).unwrap();
        let loaded = load_auto_config(&cfg_path).unwrap();
        assert_eq!(loaded.frequency, ScheduleFrequency::Weekly);
        assert_eq!(loaded.time_hhmm, "21:15");
        assert!(loaded.incremental);
        assert!(!loaded.fallback_to_recommended_if_empty);

        let summary = execute_auto_backup_with_config(&loaded).unwrap();
        assert!(summary.contains("Incremental"));
        assert!(root
            .join("Backup_Latest")
            .join("backup_manifest.json")
            .is_file());
        assert!(root.join("Backup_Latest").join("Custom").exists());
        assert!(!root.join("Backup_Latest").join("Apps").exists());
        assert!(root.join(AUTO_LOG_FILENAME).is_file());

        // Also test DPAPI-protected encrypted scheduled backup
        let enc_root = base.join("enc_backups");
        let dpapi_blob = crate::cng::dpapi_protect_str("AutoSecret!99").unwrap();
        let enc_cfg = AutoBackupConfig {
            backup_root: enc_root.clone(),
            incremental: false,
            keep_last_n: 2,
            frequency: ScheduleFrequency::Daily,
            time_hhmm: "23:00".into(),
            builtin_ids: Vec::new(),
            fallback_to_recommended_if_empty: false,
            appdata: Vec::new(),
            custom_paths: vec![src.clone()],
            encrypt: true,
            encrypted_password_dpapi: Some(dpapi_blob),
            ..Default::default()
        };
        execute_auto_backup_with_config(&enc_cfg).unwrap();
        let snaps = crate::discovery::discover_snapshots(&enc_root);
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].encrypted);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_scheduled_task_csv_handles_quoted_fields() {
        let line = r#""MYPC","\RustRestoreAutoBackup","2026-12-03 22:00:00","Ready""#;
        let (st, next) = parse_scheduled_task_csv(line).unwrap();
        assert_eq!(st, "Ready");
        assert_eq!(next, "2026-12-03 22:00:00");
        assert!(parse_scheduled_task_csv("invalid").is_none());
    }

    #[test]
    fn explicit_missing_config_fails_and_retention_prunes_full_auto_backups() {
        let base = std::env::temp_dir().join(format!("rr_sched_prn_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        assert!(run_headless_auto_backup(Some(&base.join("missing.json"))).is_err());

        let src = base.join("src");
        let root = base.join("bk");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("x.txt"), b"v1").unwrap();
        fs::create_dir_all(root.join("Backup_2025-01-01_000001")).unwrap();
        save_manifest_stub(&root.join("Backup_2025-01-01_000001"));
        fs::create_dir_all(root.join("Backup_2025-01-02_000001")).unwrap();
        save_manifest_stub(&root.join("Backup_2025-01-02_000001"));

        let cfg = AutoBackupConfig {
            backup_root: root.clone(),
            incremental: false,
            keep_last_n: 1,
            fallback_to_recommended_if_empty: false,
            custom_paths: vec![src],
            ..Default::default()
        };
        execute_auto_backup_with_config(&cfg).unwrap();
        let snaps = crate::discovery::discover_snapshots(&root);
        assert_eq!(snaps.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    fn save_manifest_stub(dir: &Path) {
        let m = crate::targets::Manifest {
            created_at: "2025-01-01T00:00:01".into(),
            ..Default::default()
        };
        let _ = crate::discovery::save_manifest(dir, &m);
    }

    #[test]
    fn validate_hhmm_lang_rejects_bad_inputs_in_all_languages() {
        for lang in Lang::ALL {
            for bad in ["", "24:00", "23:60", "-1:00", "ab:cd"] {
                assert!(validate_hhmm_lang(bad, lang).is_err());
            }
            assert_eq!(validate_hhmm_lang("08:05", lang).unwrap(), "08:05");
        }
    }

    #[test]
    fn warn_if_volatile_portable_path_detects_downloads_and_temp() {
        assert!(warn_if_volatile_portable_path(Path::new(
            r"C:\Users\dev\Downloads\RustRestore.exe"
        ))
        .is_some());
        assert!(warn_if_volatile_portable_path(Path::new(
            r"C:\Users\dev\AppData\Local\Temp\rr.exe"
        ))
        .is_some());
        assert!(warn_if_volatile_portable_path(Path::new("/home/dev/downloads/rr")).is_some());
        assert!(warn_if_volatile_portable_path(Path::new(r"D:\Tools\RustRestore.exe")).is_none());
        assert!(
            warn_if_volatile_portable_path(Path::new(r"D:\Downloads_Archive\RustRestore.exe"))
                .is_none()
        );
    }

    #[test]
    fn validate_task_arg_path_rejects_quotes_control_and_empty() {
        assert!(validate_task_arg_path(Path::new(""), "Executable").is_err());
        assert!(validate_task_arg_path(Path::new("   "), "Config").is_err());
        assert!(validate_task_arg_path(Path::new(r#"C:\bad"path\rr.exe"#), "Executable").is_err());
        assert!(validate_task_arg_path(Path::new("C:\\bad\npath\\rr.exe"), "Config").is_err());
        assert_eq!(
            validate_task_arg_path(Path::new(r"D:\Tools\Rust Restore.exe"), "Executable").unwrap(),
            r"D:\Tools\Rust Restore.exe"
        );
    }
}
