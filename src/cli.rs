//! Command-line automation mode for Rust Restore.
//!
//! Empty CLI arguments return `Ok(None)` so `main` launches the Win32 GUI.
//! When CLI arguments are supplied, plaintext password flags (`--password` / `-p`)
//! are rejected so secrets are never exposed on process command lines; callers must
//! supply `--password-env <VAR>` or `--password-stdin`.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::cng::zeroize_string;
use crate::crypto::{decrypt_snapshot_archive_filtered, ENCRYPTED_ARCHIVE_FILE};
use crate::discovery::{
    clean_root_input, discover_snapshots, prune_old_snapshots, resolve_default_backup_root,
    SnapshotInfo,
};
use crate::fs_ops::format_bytes;
use crate::i18n::{tr, Lang, K};
use crate::runner::{
    estimate_backup_dry_run, normalize_backup_target_root, run_backup_sync, scan_appdata_choices,
    status_tag, verify_snapshot_dir, BackupOptions, BackupSelection, CustomChoice,
};
use crate::targets::{
    build_builtin_items, execute_dynamic_restore_with_ctx, execute_restore_with_ctx, BackupItem,
    EntryKind, ManifestEntry, OutcomeStatus,
};
use crate::updater::CURRENT_VERSION;
use crate::win::{
    local_timestamps, parse_choco_packages, parse_scoop_packages, parse_winget_packages,
    unique_temp_path, validate_manifest_subdir, TempDirGuard,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordSource {
    None,
    Env(String),
    Stdin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliBackupArgs {
    pub root: Option<PathBuf>,
    pub items: Option<Vec<String>>,
    pub all_items: bool,
    pub incremental: bool,
    pub mirror: bool,
    pub include_appdata: bool,
    pub custom_paths: Vec<PathBuf>,
    pub password: PasswordSource,
    pub keep_last_n: usize,
    pub lang: Lang,
}

impl Default for CliBackupArgs {
    fn default() -> Self {
        Self {
            root: None,
            items: None,
            all_items: false,
            incremental: false,
            mirror: false,
            include_appdata: false,
            custom_paths: Vec::new(),
            password: PasswordSource::None,
            keep_last_n: 0,
            lang: Lang::En,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliDryRunArgs {
    pub root: Option<PathBuf>,
    pub items: Option<Vec<String>>,
    pub all_items: bool,
    pub incremental: bool,
    pub mirror: bool,
    pub include_appdata: bool,
    pub custom_paths: Vec<PathBuf>,
    pub lang: Lang,
}

impl Default for CliDryRunArgs {
    fn default() -> Self {
        Self {
            root: None,
            items: None,
            all_items: false,
            incremental: false,
            mirror: false,
            include_appdata: false,
            custom_paths: Vec::new(),
            lang: Lang::En,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRestoreArgs {
    pub snapshot_dir: PathBuf,
    pub items: Option<Vec<String>>,
    pub all_restorable: bool,
    pub password: PasswordSource,
    pub old_username: Option<String>,
    pub lang: Lang,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    Version,
    AutoBackup {
        config_path: Option<PathBuf>,
    },
    ListSnapshots {
        root: Option<PathBuf>,
        json: bool,
    },
    Verify {
        snapshot_dir: PathBuf,
        password: PasswordSource,
        lang: Lang,
    },
    DryRun(CliDryRunArgs),
    Backup(CliBackupArgs),
    Restore(CliRestoreArgs),
}

#[derive(Serialize)]
struct SnapshotJsonDto<'a> {
    name: &'a str,
    path: String,
    created_at: &'a str,
    username: &'a str,
    hostname: &'a str,
    encrypted: bool,
    incomplete: bool,
    items: usize,
    size_bytes: u64,
    size_human: String,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum PrimaryMode {
    Help,
    Version,
    AutoBackup,
    ListSnapshots,
    Verify,
    DryRun,
    Backup,
    Restore,
}

pub fn print_usage() -> String {
    format!(
        "Rust Restore {CURRENT_VERSION} - Portable Windows Backup & Restore

USAGE:
  RustRestore.exe                                  Launch interactive GUI
  RustRestore.exe --help | -h                      Show this help
  RustRestore.exe --version | -V                   Print version
  RustRestore.exe --list-snapshots [OPTIONS]       List discovered snapshots
  RustRestore.exe --verify <DIR> [OPTIONS]         Verify snapshot integrity
  RustRestore.exe --dry-run [OPTIONS]              Preview backup targets & sizes
  RustRestore.exe --backup [OPTIONS]               Run backup from CLI
  RustRestore.exe --restore <DIR> [OPTIONS]        Restore from snapshot directory
  RustRestore.exe --auto-backup [--config <PATH>]  Run scheduled auto-backup config

COMMON OPTIONS:
  --root <DIR>              Backup root folder (defaults to auto-detected backup root)
  --items <id1,id2,...>     Comma-separated built-in item IDs (repeatable)
  --all                     Include all built-in items (backup) or all restorable (restore)
  --incremental             Use incremental sync in Backup_Latest
  --full                    Use timestamped Backup_YYYY-MM-DD_HHMMSS folder (default)
  --mirror                  Prune deleted files/entries in Backup_Latest (--incremental)
  --appdata                 Include auto-detected AppData\\Roaming & Local folders
  --custom <PATH>           Include a custom file or folder (repeatable)
  --keep <N>                Prune timestamped snapshots keeping last N (0 = keep all)
  --old-user <NAME>         Source username override for CustomPath profile remap
  --json                    Output machine-readable JSON (--list-snapshots)
  --lang <CODE>             Language: en, vi, zh, ja, ko, es, fr, de
  --password-env <VAR>      Read encryption/decryption password from env var VAR
  --password-stdin          Read encryption/decryption password from first line of stdin

SECURITY NOTE:
  Plaintext password CLI flags (--password / -p) are intentionally disallowed so secrets
  do not leak in OS process listings. Always use --password-env or --password-stdin.
"
    )
}

fn next_flag_value_allow_empty<'a>(
    args: &'a [String],
    i: &mut usize,
    flag: &str,
) -> Result<&'a str> {
    let val = args
        .get(*i + 1)
        .map(String::as_str)
        .with_context(|| format!("Missing value for {flag}"))?;
    reject_if_plaintext_pw(val)?;
    if val.starts_with("--") {
        bail!("Missing value for {flag} (unexpected flag '{val}')");
    }
    *i += 2;
    Ok(val)
}

fn next_flag_value<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str> {
    let val = next_flag_value_allow_empty(args, i, flag)?;
    if val.is_empty() {
        bail!("Missing value for {flag}");
    }
    Ok(val)
}

fn push_csv_items(dst: &mut Option<Vec<String>>, raw: &str) {
    let list = dst.get_or_insert_with(Vec::new);
    for part in raw.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() {
            list.push(trimmed.to_string());
        }
    }
}

fn set_password_source(slot: &mut PasswordSource, next: PasswordSource) -> Result<()> {
    if *slot != PasswordSource::None {
        bail!("Conflicting password flags: specify only one of --password-env or --password-stdin");
    }
    *slot = next;
    Ok(())
}

fn parse_lang_code(raw: &str) -> Result<Lang> {
    Lang::from_code(raw).with_context(|| {
        format!(
            "Unsupported language code '{raw}'; expected one of: en, vi, zh, ja, ko, es, fr, de"
        )
    })
}

fn reject_if_plaintext_pw(flag: &str) -> Result<()> {
    if flag == "--password" || flag == "-p" || flag.starts_with("--password=") {
        bail!(
            "Passing passwords via --password is disallowed for process-list security; \
             use --password-env <VAR> or --password-stdin instead."
        );
    }
    Ok(())
}

fn detect_primary_mode(args: &[String]) -> Result<Option<PrimaryMode>> {
    let mut found: Option<PrimaryMode> = None;
    let mut set_mode = |m: PrimaryMode, name: &str| -> Result<()> {
        if let Some(prev) = found {
            if prev != m {
                bail!("Conflicting command flags (including {name})");
            }
        }
        found = Some(m);
        Ok(())
    };

    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        reject_if_plaintext_pw(a)?;
        match a {
            "-h" | "--help" | "help" => set_mode(PrimaryMode::Help, a)?,
            "-V" | "--version" | "version" => set_mode(PrimaryMode::Version, a)?,
            "--auto-backup" => set_mode(PrimaryMode::AutoBackup, a)?,
            "--list-snapshots" => set_mode(PrimaryMode::ListSnapshots, a)?,
            "--verify" => {
                set_mode(PrimaryMode::Verify, a)?;
                i += 1;
            }
            "--dry-run" => set_mode(PrimaryMode::DryRun, a)?,
            "--backup" => set_mode(PrimaryMode::Backup, a)?,
            "--restore" => {
                set_mode(PrimaryMode::Restore, a)?;
                i += 1;
            }
            "--config" | "--root" | "--items" | "--custom" | "--keep" | "--old-user" | "--lang"
            | "--password-env" => {
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(found)
}

/// Parse command-line arguments into a structured `CliCommand`.
///
/// Returns `Ok(None)` when `args` is empty (interactive GUI mode).
pub fn parse_cli_args(args: &[String]) -> Result<Option<CliCommand>> {
    if args.is_empty() {
        return Ok(None);
    }

    let Some(mode) = detect_primary_mode(args)? else {
        bail!(
            "No command specified (unexpected arguments: '{}')",
            args.join(" ")
        );
    };

    match mode {
        PrimaryMode::Help => Ok(Some(CliCommand::Help)),
        PrimaryMode::Version => Ok(Some(CliCommand::Version)),
        PrimaryMode::AutoBackup => parse_auto_backup(args).map(Some),
        PrimaryMode::ListSnapshots => parse_list_snapshots(args).map(Some),
        PrimaryMode::Verify => parse_verify(args).map(Some),
        PrimaryMode::DryRun => parse_dry_run(args).map(Some),
        PrimaryMode::Backup => parse_backup(args).map(Some),
        PrimaryMode::Restore => parse_restore(args).map(Some),
    }
}

fn parse_auto_backup(args: &[String]) -> Result<CliCommand> {
    let mut config_path: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--auto-backup" => i += 1,
            "--config" => {
                let v = next_flag_value(args, &mut i, "--config")?;
                config_path = Some(PathBuf::from(v));
            }
            other => bail!("Unknown flag '{other}' for --auto-backup"),
        }
    }
    Ok(CliCommand::AutoBackup { config_path })
}

fn parse_list_snapshots(args: &[String]) -> Result<CliCommand> {
    let mut root: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--list-snapshots" => i += 1,
            "--json" => {
                json = true;
                i += 1;
            }
            "--root" => {
                let v = next_flag_value(args, &mut i, "--root")?;
                root = Some(clean_root_input(v));
            }
            other => bail!("Unknown flag '{other}' for --list-snapshots"),
        }
    }
    Ok(CliCommand::ListSnapshots { root, json })
}

fn parse_verify(args: &[String]) -> Result<CliCommand> {
    let mut snapshot_dir: Option<PathBuf> = None;
    let mut password = PasswordSource::None;
    let mut lang = Lang::En;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--verify" => {
                let v = next_flag_value(args, &mut i, "--verify")?;
                snapshot_dir = Some(clean_root_input(v));
            }
            "--password-env" => {
                let v = next_flag_value(args, &mut i, "--password-env")?;
                set_password_source(&mut password, PasswordSource::Env(v.to_string()))?;
            }
            "--password-stdin" => {
                set_password_source(&mut password, PasswordSource::Stdin)?;
                i += 1;
            }
            "--lang" => {
                let v = next_flag_value(args, &mut i, "--lang")?;
                lang = parse_lang_code(v)?;
            }
            other => bail!("Unknown flag '{other}' for --verify"),
        }
    }
    let snapshot_dir = snapshot_dir.context("--verify requires a snapshot directory")?;
    Ok(CliCommand::Verify {
        snapshot_dir,
        password,
        lang,
    })
}

fn parse_dry_run(args: &[String]) -> Result<CliCommand> {
    let mut out = CliDryRunArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--dry-run" => i += 1,
            "--root" => {
                out.root = Some(clean_root_input(next_flag_value(args, &mut i, "--root")?));
            }
            "--items" => {
                push_csv_items(
                    &mut out.items,
                    next_flag_value_allow_empty(args, &mut i, "--items")?,
                );
            }
            "--all" => {
                out.all_items = true;
                i += 1;
            }
            "--incremental" => {
                out.incremental = true;
                i += 1;
            }
            "--full" => {
                out.incremental = false;
                i += 1;
            }
            "--mirror" => {
                out.mirror = true;
                i += 1;
            }
            "--appdata" => {
                out.include_appdata = true;
                i += 1;
            }
            "--custom" => {
                let v = next_flag_value(args, &mut i, "--custom")?;
                out.custom_paths.push(PathBuf::from(v));
            }
            "--lang" => {
                out.lang = parse_lang_code(next_flag_value(args, &mut i, "--lang")?)?;
            }
            other => bail!("Unknown flag '{other}' for --dry-run"),
        }
    }
    Ok(CliCommand::DryRun(out))
}

fn parse_backup(args: &[String]) -> Result<CliCommand> {
    let mut out = CliBackupArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--backup" => i += 1,
            "--root" => {
                out.root = Some(clean_root_input(next_flag_value(args, &mut i, "--root")?));
            }
            "--items" => {
                push_csv_items(
                    &mut out.items,
                    next_flag_value_allow_empty(args, &mut i, "--items")?,
                );
            }
            "--all" => {
                out.all_items = true;
                i += 1;
            }
            "--incremental" => {
                out.incremental = true;
                i += 1;
            }
            "--full" => {
                out.incremental = false;
                i += 1;
            }
            "--mirror" => {
                out.mirror = true;
                i += 1;
            }
            "--appdata" => {
                out.include_appdata = true;
                i += 1;
            }
            "--custom" => {
                let v = next_flag_value(args, &mut i, "--custom")?;
                out.custom_paths.push(PathBuf::from(v));
            }
            "--keep" => {
                let v = next_flag_value(args, &mut i, "--keep")?;
                out.keep_last_n = v
                    .parse::<usize>()
                    .with_context(|| format!("Invalid --keep integer '{v}'"))?;
            }
            "--password-env" => {
                let v = next_flag_value(args, &mut i, "--password-env")?;
                set_password_source(&mut out.password, PasswordSource::Env(v.to_string()))?;
            }
            "--password-stdin" => {
                set_password_source(&mut out.password, PasswordSource::Stdin)?;
                i += 1;
            }
            "--lang" => {
                out.lang = parse_lang_code(next_flag_value(args, &mut i, "--lang")?)?;
            }
            other => bail!("Unknown flag '{other}' for --backup"),
        }
    }
    Ok(CliCommand::Backup(out))
}

fn parse_restore(args: &[String]) -> Result<CliCommand> {
    let mut snapshot_dir: Option<PathBuf> = None;
    let mut items: Option<Vec<String>> = None;
    let mut all_restorable = false;
    let mut password = PasswordSource::None;
    let mut old_username: Option<String> = None;
    let mut lang = Lang::En;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--restore" => {
                let v = next_flag_value(args, &mut i, "--restore")?;
                snapshot_dir = Some(clean_root_input(v));
            }
            "--items" => {
                push_csv_items(&mut items, next_flag_value(args, &mut i, "--items")?);
            }
            "--all" => {
                all_restorable = true;
                i += 1;
            }
            "--password-env" => {
                let v = next_flag_value(args, &mut i, "--password-env")?;
                set_password_source(&mut password, PasswordSource::Env(v.to_string()))?;
            }
            "--password-stdin" => {
                set_password_source(&mut password, PasswordSource::Stdin)?;
                i += 1;
            }
            "--old-user" => {
                let v = next_flag_value(args, &mut i, "--old-user")?;
                old_username = Some(v.to_string());
            }
            "--lang" => {
                lang = parse_lang_code(next_flag_value(args, &mut i, "--lang")?)?;
            }
            other => bail!("Unknown flag '{other}' for --restore"),
        }
    }
    let snapshot_dir = snapshot_dir.context("--restore requires a snapshot directory")?;
    if !all_restorable && items.as_ref().is_none_or(Vec::is_empty) {
        bail!("Specify --all or --items <id1,id2,...> for --restore");
    }
    Ok(CliCommand::Restore(CliRestoreArgs {
        snapshot_dir,
        items,
        all_restorable,
        password,
        old_username,
        lang,
    }))
}

pub fn resolve_password(source: &PasswordSource) -> Result<Option<String>> {
    let stdin = io::stdin();
    let mut locked = stdin.lock();
    resolve_password_with(source, &mut locked, |k| env::var(k))
}

fn resolve_password_with<R: BufRead, F: Fn(&str) -> std::result::Result<String, env::VarError>>(
    source: &PasswordSource,
    stdin_reader: &mut R,
    env_lookup: F,
) -> Result<Option<String>> {
    match source {
        PasswordSource::None => Ok(None),
        PasswordSource::Env(var) => {
            let mut val = env_lookup(var).with_context(|| {
                format!("Environment variable '{var}' is not set or invalid UTF-8")
            })?;
            if val.is_empty() {
                zeroize_string(&mut val);
                bail!("Environment variable '{var}' is empty");
            }
            Ok(Some(val))
        }
        PasswordSource::Stdin => {
            let mut line = String::new();
            stdin_reader
                .read_line(&mut line)
                .context("Failed to read password from stdin")?;
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
            zeroize_string(&mut line);
            if trimmed.is_empty() {
                bail!("Password read from stdin was empty");
            }
            Ok(Some(trimmed))
        }
    }
}

/// Resolve selected built-in items by ID (or defaults / all), deduplicating while preserving catalog order.
pub fn select_builtin_items(ids: Option<&[String]>, all_items: bool) -> Result<Vec<BackupItem>> {
    let all = build_builtin_items();
    if all_items {
        return Ok(all);
    }
    let Some(req_ids) = ids else {
        return Ok(all.into_iter().filter(|it| it.default_on).collect());
    };

    let mut wanted = HashSet::new();
    for raw in req_ids {
        let low = raw.trim().to_ascii_lowercase();
        let matched = all.iter().find(|it| it.id.eq_ignore_ascii_case(&low));
        let Some(item) = matched else {
            let valid: Vec<&str> = all.iter().map(|b| b.id.as_str()).collect();
            bail!("Unknown item ID '{raw}'. Valid IDs: {}", valid.join(", "));
        };
        wanted.insert(item.id.clone());
    }
    Ok(all
        .into_iter()
        .filter(|it| wanted.contains(&it.id))
        .collect())
}

pub fn format_snapshots_table(snaps: &[SnapshotInfo]) -> String {
    if snaps.is_empty() {
        return "No snapshots found.".to_string();
    }
    let mut lines = Vec::with_capacity(snaps.len() + 2);
    lines.push(format!(
        "{:<24} {:<19} {:<10} {:>6} {:>12}  {}",
        "Snapshot", "Created", "State", "Items", "Size", "Path"
    ));
    lines.push("-".repeat(92));
    for s in snaps {
        let state = match (s.encrypted, s.incomplete) {
            (_, true) => "INCOMPLETE",
            (true, false) => "ENCRYPTED",
            (false, false) => "PLAIN",
        };
        let created: String = s.manifest.created_at.chars().take(19).collect();
        lines.push(format!(
            "{:<24} {:<19} {:<10} {:>6} {:>12}  {}",
            s.display_name,
            created,
            state,
            s.manifest.items.len(),
            format_bytes(s.size_bytes),
            s.snapshot_dir.display()
        ));
    }
    lines.join("\n")
}

pub fn format_snapshots_json(snaps: &[SnapshotInfo]) -> Result<String> {
    let dtos: Vec<SnapshotJsonDto<'_>> = snaps
        .iter()
        .map(|s| SnapshotJsonDto {
            name: &s.display_name,
            path: s.snapshot_dir.display().to_string(),
            created_at: &s.manifest.created_at,
            username: &s.manifest.username,
            hostname: &s.manifest.hostname,
            encrypted: s.encrypted,
            incomplete: s.incomplete,
            items: s.manifest.items.len(),
            size_bytes: s.size_bytes,
            size_human: format_bytes(s.size_bytes),
        })
        .collect();
    serde_json::to_string_pretty(&dtos).context("Failed to serialize snapshot list to JSON")
}

fn load_single_snapshot(dir: &Path) -> Result<SnapshotInfo> {
    let snaps = discover_snapshots(dir);
    if snaps.is_empty() {
        bail!(
            "No valid snapshot manifest (backup_manifest.json) found in {}",
            dir.display()
        );
    }
    if snaps.len() > 1 {
        bail!(
            "Multiple snapshots found in {}; pass the exact snapshot subfolder path",
            dir.display()
        );
    }
    snaps.into_iter().next().context("missing snapshot")
}

#[allow(clippy::too_many_arguments)]
fn build_cli_selection(
    items: Option<&[String]>,
    all_items: bool,
    include_appdata: bool,
    custom_paths: &[PathBuf],
    allow_explicit_empty_builtin: bool,
) -> Result<BackupSelection> {
    let builtin = match items {
        Some(list) if list.is_empty() && allow_explicit_empty_builtin => Vec::new(),
        _ => select_builtin_items(items, all_items)?,
    };
    let appdata = if include_appdata {
        let mut scanned = scan_appdata_choices();
        for a in &mut scanned {
            a.checked = true;
        }
        scanned
    } else {
        Vec::new()
    };
    let mut custom = Vec::with_capacity(custom_paths.len());
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for p in custom_paths {
        let abs = if p.is_absolute() {
            p.clone()
        } else {
            cwd.join(p)
        };
        if !abs.exists() {
            bail!("Custom path does not exist: {}", abs.display());
        }
        custom.push(CustomChoice {
            path: abs,
            badge: String::new(),
            checked: true,
            bytes: 0,
        });
    }
    let selection = BackupSelection {
        builtin,
        appdata,
        custom,
    };
    if selection.total() == 0 {
        bail!("No backup targets selected");
    }
    Ok(selection)
}

fn run_dry_run_cli(args: CliDryRunArgs) -> Result<String> {
    let root_raw = args.root.unwrap_or_else(resolve_default_backup_root);
    let root = normalize_backup_target_root(root_raw);
    let (stamp, _) = local_timestamps();
    let dest_dir = if args.incremental {
        root.join("Backup_Latest")
    } else {
        root.join(format!("Backup_{stamp}"))
    };
    let allow_empty_builtin = args.include_appdata || !args.custom_paths.is_empty();
    let selection = build_cli_selection(
        args.items.as_deref(),
        args.all_items,
        args.include_appdata,
        &args.custom_paths,
        allow_empty_builtin,
    )?;
    let mode_desc = if args.incremental {
        tr(args.lang, K::ModeIncremental)
    } else {
        tr(args.lang, K::ModeTimestamped)
    };
    let opts = BackupOptions {
        incremental: args.incremental,
        mirror: args.incremental && args.mirror,
        lang: args.lang,
        ..Default::default()
    };
    estimate_backup_dry_run(&dest_dir, mode_desc, &selection, &opts)
}

fn run_backup_cli(args: CliBackupArgs) -> Result<String> {
    let root_raw = args.root.unwrap_or_else(resolve_default_backup_root);
    let root = normalize_backup_target_root(root_raw);
    fs::create_dir_all(&root).with_context(|| format!("create root {}", root.display()))?;

    let (stamp, created_iso) = local_timestamps();
    let backup_dir = if args.incremental {
        root.join("Backup_Latest")
    } else {
        root.join(format!("Backup_{stamp}"))
    };
    let allow_empty_builtin = args.include_appdata || !args.custom_paths.is_empty();
    let selection = build_cli_selection(
        args.items.as_deref(),
        args.all_items,
        args.include_appdata,
        &args.custom_paths,
        allow_empty_builtin,
    )?;
    let password = resolve_password(&args.password)?;
    let mut opts = BackupOptions {
        incremental: args.incremental,
        mirror: args.incremental && args.mirror,
        password,
        lang: args.lang,
        ..Default::default()
    };

    let mut logs = Vec::new();
    let res = run_backup_sync(
        &backup_dir,
        &created_iso,
        selection,
        &opts,
        |_, _, _| {},
        |line| logs.push(line.to_string()),
    );
    if let Some(ref mut pw) = opts.password {
        zeroize_string(pw);
    }
    let (msg, _sz) = res?;
    let had_err = logs.iter().any(|l| l.starts_with("[ERR]"));

    let pruned = if !args.incremental && args.keep_last_n > 0 && !had_err {
        prune_old_snapshots(&root, args.keep_last_n)
    } else {
        Vec::new()
    };
    if !pruned.is_empty() {
        logs.push(format!(
            "Pruned {} old timestamped snapshot(s).",
            pruned.len()
        ));
    }
    if had_err {
        bail!(
            "Backup finished with item error(s):\n{}\n\n{msg}",
            logs.join("\n")
        );
    }
    if logs.is_empty() {
        Ok(msg)
    } else {
        Ok(format!("{}\n\n{msg}", logs.join("\n")))
    }
}

fn run_restore_cli(args: CliRestoreArgs) -> Result<String> {
    let snap = load_single_snapshot(&args.snapshot_dir)?;
    let entries: Vec<ManifestEntry> = if args.all_restorable {
        snap.manifest
            .items
            .iter()
            .filter(|e| e.restorable)
            .cloned()
            .collect()
    } else {
        let wanted: HashSet<String> = args
            .items
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let matched: Vec<ManifestEntry> = snap
            .manifest
            .items
            .iter()
            .filter(|e| wanted.contains(&e.id.to_ascii_lowercase()))
            .cloned()
            .collect();
        for w in &wanted {
            if !matched.iter().any(|e| e.id.eq_ignore_ascii_case(w)) {
                bail!(
                    "Snapshot '{}' does not contain item ID '{w}'",
                    snap.display_name
                );
            }
        }
        matched
    };

    if entries.is_empty() {
        bail!("No matching items selected for restore");
    }

    let _temp_guard: Option<TempDirGuard>;
    let rrbak_path = snap.snapshot_dir.join(ENCRYPTED_ARCHIVE_FILE);
    let source_root = if snap.encrypted || rrbak_path.is_file() {
        let mut pw = resolve_password(&args.password)?
            .context("Snapshot is encrypted; provide --password-env <VAR> or --password-stdin")?;
        let selected_subdirs: Vec<String> = entries
            .iter()
            .filter_map(|e| validate_manifest_subdir(&e.subdir).ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let temp_dir = unique_temp_path("rust_restore_cli_dec");
        let _temp_guard_inner = TempDirGuard(temp_dir.clone());
        let dec_res = decrypt_snapshot_archive_filtered(
            &rrbak_path,
            &temp_dir,
            &pw,
            Some(&selected_subdirs),
            None,
            |_, _| {},
        );
        zeroize_string(&mut pw);
        let _stats = dec_res?;
        _temp_guard = Some(_temp_guard_inner);
        temp_dir
    } else {
        _temp_guard = None;
        snap.snapshot_dir.clone()
    };

    let old_user = args
        .old_username
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(snap.manifest.username.as_str())
        .to_string();
    let effective_old_user = if old_user.is_empty() {
        env::var("USERNAME").unwrap_or_default()
    } else {
        old_user
    };

    let builtins = build_builtin_items();
    let mut selected_packages = snap.all_packages();
    if selected_packages.is_empty() && source_root != snap.snapshot_dir {
        let apps_dir = source_root.join("Apps");
        for w in parse_winget_packages(&apps_dir.join("WingetApps.json")) {
            selected_packages.push(crate::win::AppPackage {
                source: crate::win::PackageSource::Winget,
                id: w.id,
                version: w.version,
                extra: None,
            });
        }
        selected_packages.extend(parse_scoop_packages(&apps_dir.join("ScoopApps.json")));
        selected_packages.extend(parse_choco_packages(&apps_dir.join("ChocoApps.json")));
    }
    let default_pkg_keys: HashSet<String> = selected_packages
        .iter()
        .filter(|p| {
            p.source != crate::win::PackageSource::Winget
                || (!p.id.starts_with("Microsoft.VCRedist")
                    && !p.id.starts_with("Microsoft.EdgeWebView2"))
        })
        .map(|p| p.key())
        .collect();
    selected_packages.retain(|p| default_pkg_keys.contains(&p.key()));
    let mut lines = Vec::new();
    let mut err_count = 0usize;
    let empty_subkeys: HashMap<String, HashSet<String>> = HashMap::new();

    for entry in &entries {
        let safe_subdir = validate_manifest_subdir(&entry.subdir)?;
        let src = source_root.join(&safe_subdir);
        let mut log_fn = |msg: &str| lines.push(msg.to_string());
        let outcome = match entry.kind {
            EntryKind::BuiltIn => {
                if let Some(def) = builtins.iter().find(|b| b.id == entry.id) {
                    execute_restore_with_ctx(
                        def,
                        &src,
                        &selected_packages,
                        empty_subkeys.get(&entry.id),
                        args.lang,
                        None,
                        &mut log_fn,
                    )
                } else {
                    crate::targets::ItemOutcome::err(tr(args.lang, K::OutUnexpectedBuiltin))
                }
            }
            EntryKind::AppDataRoaming | EntryKind::AppDataLocal | EntryKind::CustomPath => {
                execute_dynamic_restore_with_ctx(
                    entry,
                    &src,
                    &effective_old_user,
                    None,
                    args.lang,
                    None,
                )
            }
        };
        if matches!(outcome.status, OutcomeStatus::Error) {
            err_count += 1;
        }
        lines.push(format!(
            "[{}] {}: {}",
            status_tag(&outcome.status),
            entry.display,
            outcome.message
        ));
    }

    if err_count > 0 {
        bail!(
            "{} item(s) failed during restore:\n{}",
            err_count,
            lines.join("\n")
        );
    }
    Ok(format!(
        "Restore finished ({} item(s)):\n{}",
        entries.len(),
        lines.join("\n")
    ))
}

pub fn run_cli(cmd: CliCommand) -> Result<String> {
    match cmd {
        CliCommand::Help => Ok(print_usage()),
        CliCommand::Version => Ok(format!("Rust Restore {CURRENT_VERSION}")),
        CliCommand::AutoBackup { config_path } => {
            crate::schedule::run_headless_auto_backup(config_path.as_deref())
        }
        CliCommand::ListSnapshots { root, json } => {
            let raw = root.unwrap_or_else(resolve_default_backup_root);
            let normalized = normalize_backup_target_root(raw);
            let snaps = discover_snapshots(&normalized);
            if json {
                format_snapshots_json(&snaps)
            } else {
                Ok(format_snapshots_table(&snaps))
            }
        }
        CliCommand::Verify {
            snapshot_dir,
            password,
            lang,
        } => {
            let snap = load_single_snapshot(&snapshot_dir)?;
            let mut pw = if snap.encrypted {
                Some(resolve_password(&password)?.context(
                    "Snapshot is encrypted; provide --password-env <VAR> or --password-stdin",
                )?)
            } else {
                None
            };
            let res = verify_snapshot_dir(
                &snap.snapshot_dir,
                &snap.display_name,
                pw.as_deref(),
                snap.encrypted,
                lang,
                None,
                |_, _| {},
            );
            if let Some(ref mut s) = pw {
                zeroize_string(s);
            }
            res
        }
        CliCommand::DryRun(args) => run_dry_run_cli(args),
        CliCommand::Backup(args) => run_backup_cli(args),
        CliCommand::Restore(args) => run_restore_cli(args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::Manifest;
    use std::io::Cursor;

    fn sv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn make_temp_dir(tag: &str) -> PathBuf {
        let dir = unique_temp_path(&format!("rr_cli_test_{tag}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn parse_empty_returns_none_for_gui_mode() {
        assert_eq!(parse_cli_args(&[]).unwrap(), None);
    }

    #[test]
    fn parse_help_and_version_aliases() {
        for flag in ["-h", "--help", "help"] {
            assert_eq!(
                parse_cli_args(&sv(&[flag])).unwrap(),
                Some(CliCommand::Help)
            );
        }
        for flag in ["-V", "--version", "version"] {
            assert_eq!(
                parse_cli_args(&sv(&[flag])).unwrap(),
                Some(CliCommand::Version)
            );
        }
    }

    #[test]
    fn parse_auto_backup_and_config() {
        assert_eq!(
            parse_cli_args(&sv(&["--auto-backup", "--config", r"C:\tmp\cfg.json"])).unwrap(),
            Some(CliCommand::AutoBackup {
                config_path: Some(PathBuf::from(r"C:\tmp\cfg.json"))
            })
        );
    }

    #[test]
    fn parse_rejects_plaintext_password_flags() {
        assert!(parse_cli_args(&sv(&["--backup", "--password", "secret"])).is_err());
        assert!(parse_cli_args(&sv(&["--verify", "C:\\snap", "-p", "secret"])).is_err());
        assert!(parse_cli_args(&sv(&["--backup", "--password=secret"])).is_err());
    }

    #[test]
    fn parse_rejects_conflicting_password_sources_and_commands() {
        assert!(parse_cli_args(&sv(&[
            "--verify",
            "C:\\snap",
            "--password-env",
            "RR_PW",
            "--password-stdin"
        ]))
        .is_err());
        assert!(parse_cli_args(&sv(&["--backup", "--restore", "C:\\snap", "--all"])).is_err());
        assert!(parse_cli_args(&sv(&["--restore", "C:\\snap"])).is_err());
        assert!(parse_cli_args(&sv(&["--backup", "--keep", "not_a_number"])).is_err());
        assert!(parse_cli_args(&sv(&["--backup", "--lang", "xx"])).is_err());
    }

    #[test]
    fn parse_list_snapshots_and_verify() {
        assert_eq!(
            parse_cli_args(&sv(&[
                "--list-snapshots",
                "--root",
                r"D:\Backups",
                "--json"
            ]))
            .unwrap(),
            Some(CliCommand::ListSnapshots {
                root: Some(PathBuf::from(r"D:\Backups")),
                json: true
            })
        );
        assert_eq!(
            parse_cli_args(&sv(&[
                "--verify",
                r"D:\Backups\Snap1",
                "--password-env",
                "MY_PW",
                "--lang",
                "vi"
            ]))
            .unwrap(),
            Some(CliCommand::Verify {
                snapshot_dir: PathBuf::from(r"D:\Backups\Snap1"),
                password: PasswordSource::Env("MY_PW".to_string()),
                lang: Lang::Vi,
            })
        );
    }

    #[test]
    fn parse_backup_and_dry_run_flags() {
        let cmd = parse_cli_args(&sv(&[
            "--backup",
            "--root",
            r"D:\Backups",
            "--items",
            "ssh,git",
            "--incremental",
            "--mirror",
            "--appdata",
            "--custom",
            r"C:\Notes",
            "--keep",
            "5",
            "--password-stdin",
            "--lang",
            "ja",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            cmd,
            CliCommand::Backup(CliBackupArgs {
                root: Some(PathBuf::from(r"D:\Backups")),
                items: Some(sv(&["ssh", "git"])),
                all_items: false,
                incremental: true,
                mirror: true,
                include_appdata: true,
                custom_paths: vec![PathBuf::from(r"C:\Notes")],
                password: PasswordSource::Stdin,
                keep_last_n: 5,
                lang: Lang::Ja,
            })
        );

        let dry = parse_cli_args(&sv(&[
            "--dry-run",
            "--all",
            "--incremental",
            "--lang",
            "de",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            dry,
            CliCommand::DryRun(CliDryRunArgs {
                all_items: true,
                incremental: true,
                lang: Lang::De,
                ..Default::default()
            })
        );
    }

    #[test]
    fn parse_restore_flags() {
        let cmd = parse_cli_args(&sv(&[
            "--restore",
            r"D:\Backups\Backup_1",
            "--items",
            "env_vars,ssh",
            "--old-user",
            "Alice",
            "--password-env",
            "RESTORE_PW",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            cmd,
            CliCommand::Restore(CliRestoreArgs {
                snapshot_dir: PathBuf::from(r"D:\Backups\Backup_1"),
                items: Some(sv(&["env_vars", "ssh"])),
                all_restorable: false,
                password: PasswordSource::Env("RESTORE_PW".to_string()),
                old_username: Some("Alice".to_string()),
                lang: Lang::En,
            })
        );
    }

    #[test]
    fn resolve_password_with_env_and_stdin() {
        let mut empty = Cursor::new(b"" as &[u8]);
        assert_eq!(
            resolve_password_with(&PasswordSource::None, &mut empty, |_| Err(
                env::VarError::NotPresent
            ))
            .unwrap(),
            None
        );

        let pw_env = resolve_password_with(
            &PasswordSource::Env("PW_VAR".to_string()),
            &mut empty,
            |k| {
                if k == "PW_VAR" {
                    Ok("CorrectHorse99!".to_string())
                } else {
                    Err(env::VarError::NotPresent)
                }
            },
        )
        .unwrap();
        assert_eq!(pw_env.as_deref(), Some("CorrectHorse99!"));

        assert!(resolve_password_with(
            &PasswordSource::Env("EMPTY".to_string()),
            &mut empty,
            |_| Ok(String::new())
        )
        .is_err());

        let mut reader = Cursor::new(b"LineSecret!42\r\nsecond_line\n" as &[u8]);
        let pw_stdin = resolve_password_with(&PasswordSource::Stdin, &mut reader, |_| {
            Err(env::VarError::NotPresent)
        })
        .unwrap();
        assert_eq!(pw_stdin.as_deref(), Some("LineSecret!42"));

        let mut blank_reader = Cursor::new(b"\r\n" as &[u8]);
        assert!(
            resolve_password_with(&PasswordSource::Stdin, &mut blank_reader, |_| Err(
                env::VarError::NotPresent
            ))
            .is_err()
        );
    }

    #[test]
    fn select_builtin_items_handles_defaults_all_ids_and_unknowns() {
        let defaults = select_builtin_items(None, false).unwrap();
        assert!(defaults.iter().all(|i| i.default_on));
        let all = select_builtin_items(None, true).unwrap();
        assert_eq!(all.len(), build_builtin_items().len());
        let picked = select_builtin_items(Some(&sv(&["SSH", "git", "ssh"])), false).unwrap();
        assert_eq!(picked.len(), 2);
        assert!(select_builtin_items(Some(&sv(&["does_not_exist"])), false).is_err());
    }

    #[test]
    fn format_snapshots_table_and_json_work() {
        assert_eq!(format_snapshots_table(&[]), "No snapshots found.");
        let m = Manifest {
            created_at: "2026-12-03T08:00:00Z".to_string(),
            username: "Alice".to_string(),
            hostname: "WORKSTATION".to_string(),
            ..Default::default()
        };
        let snap = SnapshotInfo {
            snapshot_dir: PathBuf::from(r"D:\Backups\Backup_1"),
            display_name: "Backup_1".to_string(),
            manifest: m,
            size_bytes: 2048,
            encrypted: true,
            incomplete: false,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };
        let table = format_snapshots_table(std::slice::from_ref(&snap));
        assert!(
            table.contains("Backup_1") && table.contains("ENCRYPTED") && table.contains("2 KB")
        );
        let json = format_snapshots_json(std::slice::from_ref(&snap)).unwrap();
        assert!(json.contains("\"name\": \"Backup_1\"") && json.contains("\"encrypted\": true"));
    }

    #[test]
    fn run_cli_version_help_and_dry_run_work() {
        let ver = run_cli(CliCommand::Version).unwrap();
        assert!(ver.contains(CURRENT_VERSION));
        let help = run_cli(CliCommand::Help).unwrap();
        assert!(help.contains("--list-snapshots") && help.contains("--password-env"));

        let tmp = make_temp_dir("dryrun");
        let src_dir = tmp.join("source");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("note.txt"), b"hello cli").unwrap();
        let root_dir = tmp.join("backups");

        let report = run_cli(CliCommand::DryRun(CliDryRunArgs {
            root: Some(root_dir.clone()),
            items: Some(Vec::new()),
            custom_paths: vec![src_dir],
            incremental: true,
            ..Default::default()
        }))
        .unwrap();
        assert!(report.contains("1"));
        assert!(!root_dir.exists(), "Dry run must not create root folder");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn run_cli_backup_list_and_verify_round_trip() {
        let tmp = make_temp_dir("roundtrip");
        let src_dir = tmp.join("docs");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("alpha.txt"), b"alpha payload").unwrap();
        let root_dir = tmp.join("backups");

        let out = run_cli(CliCommand::Backup(CliBackupArgs {
            root: Some(root_dir.clone()),
            items: Some(Vec::new()),
            custom_paths: vec![src_dir],
            incremental: true,
            ..Default::default()
        }))
        .unwrap();
        assert!(!out.is_empty());

        let json_list = run_cli(CliCommand::ListSnapshots {
            root: Some(root_dir.clone()),
            json: true,
        })
        .unwrap();
        assert!(json_list.contains("Backup_Latest"));

        let verify_out = run_cli(CliCommand::Verify {
            snapshot_dir: root_dir.join("Backup_Latest"),
            password: PasswordSource::None,
            lang: Lang::En,
        })
        .unwrap();
        assert!(verify_out.contains("Backup_Latest"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_rejects_missing_values_and_unknown_flags() {
        for bad in [
            sv(&["--list-snapshots", "--root"]),
            sv(&["--verify"]),
            sv(&["--verify", "C:\\snap", "--bogus"]),
            sv(&["--dry-run", "--custom"]),
            sv(&["--backup", "--keep"]),
            sv(&["--backup", "--lang"]),
            sv(&["--backup", "--wat"]),
            sv(&["--restore", "C:\\snap", "--all", "--badflag"]),
            sv(&["--auto-backup", "--config"]),
            sv(&["--auto-backup", "--wat"]),
            sv(&["unexpected_positional"]),
        ] {
            assert!(
                parse_cli_args(&bad).is_err(),
                "expected parse error for {:?}",
                bad
            );
        }
    }

    #[test]
    fn format_snapshots_table_shows_incomplete_state() {
        let m = Manifest {
            created_at: "2026-12-03T09:10:11Z".to_string(),
            username: "Bob".to_string(),
            hostname: "PC".to_string(),
            ..Default::default()
        };
        let snap = SnapshotInfo {
            snapshot_dir: PathBuf::from(r"D:\Backups\Backup_Part"),
            display_name: "Backup_Part".to_string(),
            manifest: m,
            size_bytes: 512,
            encrypted: false,
            incomplete: true,
            winget_packages: Vec::new(),
            scoop_packages: Vec::new(),
            choco_packages: Vec::new(),
        };
        let out = format_snapshots_table(std::slice::from_ref(&snap));
        assert!(out.contains("Backup_Part") && out.contains("INCOMPLETE"));
    }

    #[test]
    fn run_cli_list_snapshots_empty_and_table_mode() {
        let tmp = make_temp_dir("list_empty");
        let empty = run_cli(CliCommand::ListSnapshots {
            root: Some(tmp.clone()),
            json: false,
        })
        .unwrap();
        assert_eq!(empty, "No snapshots found.");

        let empty_json = run_cli(CliCommand::ListSnapshots {
            root: Some(tmp.clone()),
            json: true,
        })
        .unwrap();
        assert_eq!(empty_json, "[]");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn run_cli_encrypted_backup_verify_and_restore_custom_round_trip() {
        let tmp = make_temp_dir("enc_rt");
        let src_dir = tmp.join("secret_notes");
        fs::create_dir_all(&src_dir).unwrap();
        let src_file = src_dir.join("plan.txt");
        fs::write(&src_file, b"top-secret cli restore bytes").unwrap();
        let root_dir = tmp.join("vault");

        let env_key = "RR_CLI_TEST_PW_ENCRYPT_RT";
        env::set_var(env_key, "VaultPass#2026");

        let bk_out = run_cli(CliCommand::Backup(CliBackupArgs {
            root: Some(root_dir.clone()),
            items: Some(Vec::new()),
            custom_paths: vec![src_dir.clone()],
            incremental: true,
            password: PasswordSource::Env(env_key.to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert!(!bk_out.is_empty());

        let snap_dir = root_dir.join("Backup_Latest");
        assert!(
            run_cli(CliCommand::Verify {
                snapshot_dir: snap_dir.clone(),
                password: PasswordSource::None,
                lang: Lang::En,
            })
            .is_err(),
            "encrypted snapshot verify without password must fail"
        );

        let ver_ok = run_cli(CliCommand::Verify {
            snapshot_dir: snap_dir.clone(),
            password: PasswordSource::Env(env_key.to_string()),
            lang: Lang::En,
        })
        .unwrap();
        assert!(ver_ok.contains("Backup_Latest"));

        fs::remove_dir_all(&src_dir).unwrap();
        assert!(!src_file.exists());

        let rs_out = run_cli(CliCommand::Restore(CliRestoreArgs {
            snapshot_dir: snap_dir,
            items: None,
            all_restorable: true,
            password: PasswordSource::Env(env_key.to_string()),
            old_username: None,
            lang: Lang::En,
        }))
        .unwrap();
        assert!(rs_out.contains("Restore finished"));
        assert_eq!(
            fs::read(&src_file).unwrap(),
            b"top-secret cli restore bytes"
        );

        env::remove_var(env_key);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn run_cli_restore_and_verify_reject_missing_or_unknown() {
        let tmp = make_temp_dir("missing_errs");
        assert!(run_cli(CliCommand::Verify {
            snapshot_dir: tmp.join("nonexistent"),
            password: PasswordSource::None,
            lang: Lang::En,
        })
        .is_err());

        assert!(run_cli(CliCommand::AutoBackup {
            config_path: Some(tmp.join("missing_auto.json")),
        })
        .is_err());

        let src_dir = tmp.join("docs");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("f.txt"), b"x").unwrap();
        let root_dir = tmp.join("bk");
        run_cli(CliCommand::Backup(CliBackupArgs {
            root: Some(root_dir.clone()),
            items: Some(Vec::new()),
            custom_paths: vec![src_dir],
            incremental: true,
            ..Default::default()
        }))
        .unwrap();

        assert!(run_cli(CliCommand::Restore(CliRestoreArgs {
            snapshot_dir: root_dir.join("Backup_Latest"),
            items: Some(sv(&["nonexistent_item_id"])),
            all_restorable: false,
            password: PasswordSource::None,
            old_username: None,
            lang: Lang::En,
        }))
        .is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
