# Changelog

All notable changes to **Rust Restore** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.0.0] - 2026-12-03

### Added
- **Full Command-Line Interface (`src/cli.rs`)**: Added parent-console attachment (while preserving redirected pipes) and commands `--help` (`-h`), `--version` (`-V`), `--list-snapshots [--root] [--json]`, `--verify <DIR>`, `--dry-run`, `--backup`, `--restore <DIR>`, and `--auto-backup [--config <PATH>]`, enforcing `--password-env` / `--password-stdin` (blocking plaintext `--password` / `-p` flags).
- **Power UX/UI Features (`src/ui/`)**: 2-row header with **Recent** MRU history & Drag-and-Drop (`WM_DROPFILES`), live Search/Filter (`Ctrl+F`) across Backup/Restore/Modals, resizable modals, tri-state `[-]` checkboxes with direct AppData & Custom subkey filtering (up to 5 subtree levels), **Preview...** (Dry Run) size preview, **Verify** snapshot integrity checks, **Compare...** snapshot diffs, **Mirror sync** pruning in `Backup_Latest`, `Consolas` activity log with **Copy Log** / **Clear** (`Ctrl+L`) / **Save Log...** toolbar, **? Help** (`F1`) shortcuts viewer, keyboard shortcuts (`Ctrl+F`, `F5`, `Ctrl+1/2/3`, `Ctrl+L`, `F1`, `Esc`), password Show/Hide + strength indicator + `Enter` submit (`DM_GETDEFID`), and persisted window/filter/sync `UiPrefs`.
- **Multi-Package-Manager Backup & Reinstall (`src/targets/packages.rs`)**: Extended app backup and the Restore tab **Reinstall Apps...** picker to export and selectively reinstall **Winget** (`WingetApps.json`), **Scoop** (`ScoopApps.json`), and **Chocolatey** (`ChocoApps.json`) packages.
- **Reliability & Security Hardening**: Native Win32 privilege (`OpenProcessToken`), known-folder (`SHGetKnownFolderPath`), registry (`RegGetValueW`), and process snapshot (`CreateToolhelp32Snapshot`) APIs; locale-independent dynamic `wlanapi.dll` WiFi export/import and CSV `schtasks` parsing; `PBKDF2-HMAC-SHA256` increased to `600,000` iterations; `SecretString` memory zeroization; DPAPI-protected auto-backup passwords; selective filtered decryption (`decrypt_snapshot_archive_filtered`) preserving full AES-256-GCM authentication; atomic JSON writes; `.backup_in_progress` transaction markers; Manifest schema v2 (`total_bytes`, `file_count`, `fingerprint`); `<longPathAware>true</longPathAware>` + `\\?\` long-path helpers; Pre-Restore Safety Backups under `%LOCALAPPDATA%\RustRestore\PreRestoreBackup\` (retaining up to 15); and `CancelToken` cancellation across backup/decrypt/verify/update workers.
- **Modular Architecture & Expanded Tests**: Split large modules into `src/cng.rs`, `src/cli.rs`, `src/i18n/`, `src/targets/`, and `src/ui/`, enabled `#![deny(unsafe_op_in_unsafe_fn)]` with `// SAFETY:` invariants, and expanded the suite to 154 unit, edge-case, CLI, Win32 GDI handle smoke (`GR_GDIOBJECTS`), and end-to-end integration tests.

### Changed
- **Non-Blocking Startup & Workers**: Moved target probing (`std::thread::scope`), snapshot discovery (using O(1) Manifest v2 stats), AppData scanning, package-manager detection, and scheduled-task queries onto background workers so the GUI opens immediately.
- **Crypto & Dialog Performance**: Reused Windows Compression `COMPRESSOR_HANDLE` (`ResetCompressor`) / `DECOMPRESSOR_HANDLE` (`ResetDecompressor`) handles across 4 MiB chunks and upgraded folder selection to modern `IFileOpenDialog` (`FOS_PICKFOLDERS`) with `SHBrowseForFolderW` fallback.
- **Fail-Closed GitHub Self-Updater (`src/updater.rs`)**: Enforced post-redirect `WINHTTP_OPTION_URL` validation against `github.com` / `githubusercontent.com`, mandatory `SHA256SUMS.txt` verification for both downloaded `.zip` and extracted `.exe`, and failure diagnostics in `%TEMP%\rr_update.log`.

### Fixed
- Fixed `create_pre_restore_dir_in` timestamp formatting (`YYYY-MM-DD_HHMMSS` instead of colon-containing ISO timestamps that failed directory creation on Windows).
- Fixed `run_headless_auto_backup` so an explicit `--config <path>` fails cleanly if missing instead of falling back to a default full backup.
- Fixed high-DPI `WM_GETMINMAXINFO` overflow using `MonitorFromWindow` work-area clamping plus `WM_DPICHANGED` handling, and eliminated silent `>80` directory truncation via `exclude::` subtree filtering.
- Fixed the `builtin_ids` empty-list fallback trap in `AutoBackupConfig` (`fallback_to_recommended_if_empty`), multi-profile Chromium detection when `Default` is absent, and in-app `HelpAboutBody` shortcut text (`Ctrl+L` / `Esc`).

## [2.2.0] - 2026-11-27

### Added
- **Manual GitHub Self-Update (`src/updater.rs`)**: Added a **Check Update** button to the top toolbar (localized across all 8 UI languages) that checks `Tiendat99/RustRestore` Releases on GitHub only when clicked manually—never in the background or at startup.
- **SHA-256 & Safe Portable Replacement**: Verifies downloaded `.zip` / `.exe` assets against `SHA256SUMS.txt` using Windows CNG (`BCrypt`) and validates the PE header and ZipSlip paths before staging an automatic executable swap and restart (with rollback protection if copying fails).

### Changed
- `build.rs` now reads `CARGO_PKG_VERSION` dynamically from `Cargo.toml` for `VS_VERSION_INFO` and the embedded Win32 application manifest.
- `Cargo.toml` now declares `repository` and `homepage` pointing to `https://github.com/Tiendat99/RustRestore`.

### Fixed
- Fixed `.github/workflows/release.yml` portable verification list (removed obsolete `RUST RESTORE.ico` check and included `RUST-RESTORE-win64-portable.zip` hash in the published `SHA256SUMS.txt`).

## [2.1.0] - 2026-11-26

### Added
- Embedded Windows `RT_VERSION` (`VS_VERSION_INFO`) binary resource in `build.rs` with `FileVersion` / `ProductVersion` `2.1.0.0`, `ProductName` (`Rust Restore`), `FileDescription`, and MIT copyright metadata.
- Automated portable build and verification script (`scripts/build-portable.ps1`) supporting `-SkipTests`, `-OutputDir`, `-VerifyLive`, `-WriteChecksums`, and `-Offline` (`RustRestoreMainWindow`, `VersionInfo`, PE DLL import checks, and clean `WM_CLOSE` shutdown).
- GitHub Actions CI (`ci.yml`) and tag-triggered Release (`release.yml`) workflows targeting `x86_64-pc-windows-gnu`.
- Repository documentation and community health files (`README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `LICENSE`, `rustfmt.toml`, `.gitignore`, issue templates, and PR template).

### Changed
- Modularized the Win32 GUI codebase into focused single-responsibility modules:
  - `src/discovery.rs`: Default backup root resolution and bounded nested/direct snapshot discovery.
  - `src/modal.rs`: Reusable modal checklist dialog (`show_checklist_dialog`) and shared Win32 control helpers.
  - `src/runner.rs`: Background backup/restore worker threads and UI event dispatch.
  - `src/gui.rs`: Focused on main window state, Per-Monitor V2 DPI layout, and message routing.
- Optimized `[profile.release]` in `Cargo.toml` (`opt-level = "z"`, `lto = true`, `strip = true`, `codegen-units = 1`, `panic = "abort"`) and added crate metadata (`license`, `readme`, `keywords`, `categories`).

### Fixed
- Resolved all Clippy warnings across `build.rs`, `src/gui.rs`, and `src/win.rs` so `cargo clippy --all-targets -- -D warnings` passes cleanly.

## [2.0.0]

### Added
- Native Rust + Win32 GUI (`RustRestoreMainWindow`) using Common Controls v6, Per-Monitor V2 DPI awareness, and a procedurally rendered multi-resolution icon (`16`, `32`, `48`, `256` px) embedded via COFF `.rsrc`.
- **Backup Tab (`C: -> Backup Folder`)** with live target probing across 32 built-in Windows `C:` targets (Installed Apps + Winget export, Store apps, User Shell Folders, Brave/Chrome/Edge/Coc Coc/Firefox, Steam & game saves, Env Vars + `PATH`, `hosts`, Setup Registry, User Fonts, Scheduled Tasks XML, System Reference, WiFi profiles/keys, Network Reference, `.ssh`, `.gitconfig`, VS Code, Cursor, `.gemini`, Windows Terminal & PowerShell, Windhawk, UniGetUI, LocalSend, Sticky Notes, and Activation status).
- **Interactive AppData (`Roaming` / `Local`) and Custom `C:\` Paths pickers** with automatic cache folder exclusion and reparse-point safety (`FILE_ATTRIBUTE_REPARSE_POINT`).
- **Restore Tab (`Backup Folder -> C:`)** with `backup_manifest.json` snapshot discovery, automatic `C:\Users\<old_user>` path remapping, non-duplicate User `PATH` merging, running-process conflict detection, and selective **Winget Apps** reinstall picker.
- Explicit Chromium DPAPI password reminder in UI logs and portable `README.txt`.
