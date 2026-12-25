# Changelog

All notable changes to **Rust Restore** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [3.3.3] - 2026-12-25

### Fixed
- **Auto-Backup Log Path (`src/ui/actions.rs`)**: Resolved `open_auto_backup_log` against `<backup_root>\AutoBackup.log` (from saved `AutoBackupConfig` or current UI root, with legacy `%LOCALAPPDATA%\RustRestore\AutoBackup.log` fallback) to match where `schedule.rs` actually writes logs.
- **Typed Worker Outcomes (`src/runner.rs`, `src/ui/actions.rs`)**: Added `WorkerOutcome` (`Success`, `Warning`, `Error`, `Cancelled`) to `WorkerEvent::Finished`, replacing fragile English substring checks (`"err:"` / `"failed"`) so localized errors, cancellations, and unlock failures display accurate status tones and progress.
- **Encrypted Snapshot Protection (`src/runner.rs`, `src/ui/actions.rs`)**: Prevented silent downgrade/deletion of an encrypted `Backup_Latest` (`snapshot.rrbak`) during plaintext incremental/auto-backup runs unless explicitly confirmed in the GUI (`allow_downgrade_encrypted`), and surfaced DPAPI protection failures instead of silently disabling schedule encryption.
- **Safe Snapshot Unlock Staging (`src/runner.rs`)**: Staged snapshot decryption into `.unlock_staging` before promoting files into `snapshot_dir` and deleting `snapshot.rrbak`, keeping snapshots intact on error or cancel, and emitted `WorkerOutcome::Cancelled` properly.
- **Non-Blocking UI & Worker Consistency (`src/runner.rs`, `src/schedule.rs`, `src/ui/actions.rs`, `src/fs_ops.rs`)**:
  - Moved `schtasks /Create`, `schtasks /Delete`, and snapshot folder deletion onto background workers.
  - Unified encrypted restore `%TEMP%` free-space checks (`required_restore_temp_bytes`) between UI and worker and respected explicit user override (`allow_low_temp_space`).
  - Forwarded live progress and log lines during **Run Now** auto-backup (`execute_auto_backup_with_callbacks`).
  - Stopped cancelled first-time AppData scans from overwriting `backup.appdata` with partial results, synced `adv.incremental`/`adv.mirror` in `load_advanced_defaults`, aligned Dry Run exclusions for Custom paths and CodeEditor items, and guarded auto-backup retention pruning when no item succeeded.
  - Used exact modified-timestamp matching on NTFS/ReFS volumes in `is_file_unchanged` (keeping 2s tolerance on FAT/exFAT) so same-second, same-size edits are not skipped during incremental backup.
- **Minor Hygiene (`src/targets/common.rs`, `src/win.rs`)**: Zero-padded pre-restore slot sequence numbers (`{seq:04}`) for deterministic ordering and corrected `terminate_processes` doc comment.

## [3.3.2] - 2026-12-21

### Changed
- **Icon-Derived Accent Theme (`src/theme.rs`, `src/ui/views.rs`)**: Replaced the neutral black-and-white default GPUI palette with dedicated Dark and Light palettes derived from the procedural app icon (`build.rs`):
  - **Dark Mode**: Deep navy-slate surfaces (`#0E1422` background, `#151E32` cards/headers, `#23304A` borders) paired with Rust orange primary (`#FA751F` with `#0E1422` ink, 6.68:1 contrast), drive-tray cyan (`#29B4E8`), mint-emerald status (`#34D399`), and amber-gold warning (`#FBBF24`).
  - **Light Mode**: Clean cool-slate surfaces (`#FFFFFF` / `#F1F5F9` / `#DDE4EE`) paired with WCAG AA burnt Rust orange (`#C44F09`, 4.70:1), cyan (`#097BA8`, 4.76:1), emerald (`#0C8059`, 4.94:1), and amber (`#9F6704`).
  - **UI Accent Polish**: Added `category_icon_color` tinting for root-level rows (`Browsers`/`Network` cyan, `Dev`/`System` Rust orange, `Packages`/`AppData`/`Custom` amber, `Gaming` mint), active-tab icon accents on the segmented `TabBar` (`Backup` orange, `Restore` amber, `Auto-Backup` cyan), a `2px` cyan left accent bar on selected Backup/Restore rows, and cyan `Clock` icon pairing on the Auto-Backup schedule card.
- **Documentation & Screenshots (`README.md`, `docs/screenshots/`)**: Replaced the external README preview image with repository-hosted Light/Dark screenshots (`backup-dark.png`, `backup-light.png`, `auto-backup-dark.png`, `auto-backup-light.png`) using a theme-aware `<picture>` hero and gallery table.

## [3.3.1] - 2026-12-15

### Fixed
- **Unified Brand Icon (`build.rs`, `src/ui/mod.rs`, `src/ui/state.rs`, `src/ui/views.rs`)**: Exported `app_brand_icon.png` directly from `render_icon_rgba` in `build.rs` and rendered it in the GPUI custom TitleBar (`gpui::img`) so the in-app header badge matches the Windows `.exe` icon cleanly.
- **Backup & Restore Selection Semantics (`src/ui/state.rs`, `src/ui/tree.rs`, `src/ui/profiles.rs`, `src/ui/views.rs`)**: Replaced integer selection modes with explicit `BackupSelectMode` (`Recommended`, `All`, `None`) and `RestoreSelectMode` (`Restorable`, `All`, `None`), fixed `apply_backup_scan_ready` and `apply_preset` so `not found` targets stay unchecked by default, synced AppData/Custom subtrees on bulk select, and displayed active checkmarks (`✓`) in the `Select ▾` dropdown menus.
- **TabBar Alignment, Interactions & Labels (`src/ui/views.rs`, `src/i18n/translations.rs`)**: Compacted the segmented `Backup | Restore | Auto-Backup` `TabBar` to `.small()` height with centered icon+label contents, aligned `Password` pill prompt status (`PwStatPrompt`), enabled double-click row expand/collapse with focus restoration for keyboard shortcuts, standardized dropdown/log chevrons (`▾`/`▴`), and removed legacy `&&` escapes from `BtnSaveEnable` (`Save & Enable`).

## [3.3.0] - 2026-12-15

### Changed
- **GPUI GPU-Accelerated Desktop Rewrite (`src/ui/`, `src/theme.rs`, `Cargo.toml`)**: Rewrote the entire desktop GUI from raw Win32/GDI into GPUI (`gpui-kit` + `gpui-component` + bundled Lucide SVG icons) over Direct3D 11 & DirectWrite with virtualized Backup/Restore trees (`v_virtual_list`), segmented `Backup · Restore · Auto-Backup` tabs with icons and labels, reactive `Dialog`/`AlertDialog` modals, toast notifications, `async-channel` worker streaming, Light/Dark theme switching, and `x86_64-pc-windows-msvc` + `+crt-static` linking solely standard Windows system DLLs.
- **UI Ergonomics & Keyboard Shortcuts (`src/ui/views.rs`, `src/ui/modals.rs`, `src/ui/mod.rs`)**: Consolidated the custom `TitleBar` + calm **Backup Folder** strip (with recent folder menu, `Browse...`, `Open`, drag-and-drop), streamlined Backup/Restore toolbars (`Filter ▾`, `Select ▾`, `Profiles ▾`, `+ Add ▾`, `Password: Off/Set`, `Search`, `Snapshot ▾` actions, `Reinstall Apps...`), refined capsule category tags, Auto-Backup schedule cards with `Switch` toggles, collapsible Activity Log drawer (`Ctrl+J` toggle, `Ctrl+L` clear, `Ctrl+F` search, `Ctrl+1/2/3` tabs, `F5` refresh, `F1` help, `Esc` cancel/close), and embedded `RT_MANIFEST` (`Common-Controls v6`, `PerMonitorV2`, `<longPathAware>true</longPathAware>`, `asInvoker`) alongside icon & version resources in `build.rs`.
- **CI, Verification & Docs (`.github/workflows/`, `scripts/build-portable.ps1`, `README.md`, `CONTRIBUTING.md`, `SECURITY.md`)**: Aligned GitHub Actions CI/Release and `scripts/build-portable.ps1` (`Test-LiveWindow` checking GPUI class `Zed::Window`, bounds, and clean `WM_CLOSE` exit) with `stable-x86_64-pc-windows-msvc` and removed legacy Win32 UI modules (`controls.rs`, `fluent_dlg.rs`, `layout.rs`, `modal.rs`, `win32.rs`).

## [3.2.0] - 2026-12-14

### Changed
- **Minimalist Fluent UI Redesign (`src/ui/`)**: Consolidated the header into a single calm bar (`Backup Folder` + inline history chevron `▾`, `Browse...`, `Open`, Admin UAC badge, `?` Help, and unified `Settings ▾` menu with 8 languages, Dark/Light theme toggle, Manual GitHub Updates, Package Managers Status, and utility folders), streamlined the Backup tab to one toolbar (`Search` with inline clear `×`, `Filter ▾`, `Profiles ▾`, `+ Add Target`, `...`) plus bottom `Mode` / `Password` option pills, simplified the Restore tab to one snapshot header + search/select row + centered empty state + dynamic `Reinstall Apps...` pill, and unified Tab 3 (`Auto-Backup`) into one centered schedule card with Weekly weekday selector (`combo_adv_day`).
- **Localization & Generic Paths (`src/i18n/`, `src/targets/`, `src/discovery.rs`, `src/win.rs`)**: Removed hardcoded drive letters (`C:`, `E:\Backup`), game-specific personal save paths, and legacy copy across all 8 UI languages, `build.rs`, `scripts/build-portable.ps1`, and repository docs; localized snapshot comparison reports (`compare_snapshots_report`) and encrypted manifest previews (`probe_encrypted_manifest_preview_lang`); fixed singular/plural count grammar in badges and summaries.
- **Repository Hygiene**: Removed unnecessary `.github` community templates and `CODEOWNERS`, trimmed `CONTRIBUTING.md`, and eliminated duplicate Win32 helpers (`DoubleBufferDC`, `run_modal_message_loop`, `run_file_dialog`, `hosts_dir_path`) and dead code across `crypto.rs`, `updater.rs`, `schedule.rs`, `theme.rs`, and `build.rs`.

### Fixed
- **Safety, Concurrency & Cancellable Workers (`src/ui/actions.rs`, `src/ui/mod.rs`, `src/ui/modal.rs`, `src/ui/profiles.rs`, `src/runner.rs`, `src/updater.rs`)**: Eliminated re-entrant `&mut AppState` aliasing across nested Win32 modal/menu/file-dialog loops and `drain_worker_events`, wired `CancelToken` through AppData scan, Snapshot Encrypt/Unlock, GitHub update check, and Auto-Backup Run Now workers, fixed 3-state checkbox `Checked -> Partial` (`2 -> 3`) uncheck bugs on click and `Space`, added `120ms` search debouncing + `WM_DESTROY` timer cleanup + `!VK_MENU` `AltGr` shortcut guard, and fixed DPAPI schedule encryption status persistence plus modal DPI relayout and focus preservation.

## [3.1.1] - 2026-12-07

### Fixed
- **Blank / Black Main Window on Startup (`src/ui/win32.rs`, `src/ui/layout.rs`)**: Grouped `DeferLayout` (`BeginDeferWindowPos` / `DeferWindowPos` / `EndDeferWindowPos`) moves by `GetParent(hwnd)` and added an automatic `MoveWindow` fallback on batch failure. Previously, mixing child handles from four different parent HWNDs (`main`, `page_bk`, `page_rs`, `page_adv`) in one `HDWP` caused `EndDeferWindowPos` to fail silently and discard all 93 control moves, leaving controls at `(0, 0, 10x10)` / `(0, 0, 100x100)`.

### Added
- **Layout & Live GUI Verification (`src/ui/mod.rs`, `scripts/build-portable.ps1`)**: Added Win32 regression test `ui::tests::defer_layout_repositions_controls_across_multiple_parents` (expanding the automated suite to 161 tests) and updated `Test-LiveWindow` in `scripts/build-portable.ps1` to verify `SysTabControl32` and `SysListView32` receive laid-out dimensions at runtime.

## [3.1.0] - 2026-12-07

### Added
- **Fluent UI Redesign & Theme Engine (`src/theme.rs`, `src/ui/controls.rs`, `src/ui/fluent_dlg.rs`)**: Windows 11 Slate/Zinc dark & light palettes with Fluent Blue accents, double-buffered Top Segmented Pill tab bar, custom-drawn rounded inputs/comboboxes/progress bars/toggles, 32-bit DIB checkboxes (`CreateDIBSection`), atomic `BeginDeferWindowPos` layout, clickable UAC Admin elevation badge, collapsible Activity Log drawer (`Ctrl+J`), and native Fluent modal dialogs (`RustRestoreFluentDlgClass`) replacing OS `MessageBoxW`.
- **High-Comfort Tree Grid & Ergonomic Workflows**: 30px comfort rows with hover highlighting and capsule Category/Status pills, quick **Filter Chips** + **Hide Not Found** toggle, live estimated backup size + destination free space summary, multi-select modal checklist with **Remove** and live selection summary, and smart **Drag & Drop** (drop onto Backup list to add custom targets).
- **Backup Profiles, Persistence & 6 New Targets (`src/ui/profiles.rs`, `src/targets/catalog.rs`)**: 5 built-in presets, saved user profiles, `.rrprofile.json` import/export, `UiPrefs` v2 selection/AppData/custom/exclusion persistence, and 6 new targets (`videos`, `music`, `opera`, `vivaldi`, `zen`, `dotfiles` — 38 built-in targets total, localized across all 8 languages).
- **Restore & Advanced Power Tools**: Snapshot metadata info strip with inline **Open Folder**, **Encrypt/Unlock**, and **Safety Backup** actions, pre-restore running process warning with optional auto-close (`terminate_processes`), **Browse...** folder button when editing custom target paths, Package Reinstall Picker source filter chips (`All` / `Winget` / `Scoop` / `Choco`) + local install detection, encrypted Level-1 manifest tree preview, and **Sync from Backup Tab** live summary in Advanced tab.

### Security
- **Updater Hardening (`src/updater.rs`)**: Validated release `asset.name` via `validate_single_segment_name` before staging, disabled WinHTTP auto-redirects (`WINHTTP_OPTION_REDIRECT_POLICY_NEVER`) with fail-closed `is_allowed_github_url` verification on redirect `Location` headers, restricted allowed hosts to GitHub release endpoints on port `443`, verified PE headers without buffering full binaries into RAM (`checked_add(4)`), switched update helper invocation to explicit `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` with `-LiteralPath` and unique `%TEMP%\rr_update_*.log` files, and enforced `create_new` directory writability probes.
- **Command & Restore Path Validation (`src/win.rs`, `src/targets/`, `src/discovery.rs`)**: Added `validate_safe_cli_id` before `cmd /c` execution for VS Code/Cursor extensions and Scoop/Chocolatey package installs, and `validate_custom_restore_path` to reject UNC/device paths, relative traversal, drive roots, Windows reserved device names, and `%SystemRoot%` / `\Windows` targets on `CustomPath` restore or manifest target edits.
- **Secret Zeroization (`src/schedule.rs`, `src/crypto.rs`, `src/ui/actions.rs`)**: Zeroized cloned scheduled-backup passphrases and temporary compression/decryption buffers on error paths, and ensured `UpdateReadyToRestart` calls `persist_ui_prefs()` and `wipe_secrets()` before closing.

### Fixed
- **Incremental Encrypted Backup & Manifest Atomicity (`src/runner.rs`)**: Disabled the fingerprint skip fast-path when built-in items are selected or directory probes truncate, deferred writing `backup_manifest.json` until encryption succeeds, and staged `snapshot.rrbak.prev` with rollback protection when promoting updated encrypted incremental archives.
- **CLI Temp Directory Collision & Leak (`src/cli.rs`, `src/runner.rs`)**: Switched decryption staging directories to `unique_temp_path` (`pid` + nanoseconds + atomic counter) and armed cleanup guards before decryption, resolving parallel test flakiness and leaks on failed decryptions (expanded automated suite to 160 tests).
- **Mirror Pruning, Long Paths & Schedule Encryption (`src/fs_ops.rs`, `src/win.rs`, `src/ui/actions.rs`)**: Disabled per-directory mirror pruning when source enumeration/stat fails, applied `to_long_path` (normalizing `/` to `\`) in `probe_dir_inner`, `dir_size`, `dir_size_and_count`, and mirror pruning, prompted for an encryption password when saving/running an encrypted schedule without an active password, and fixed 32-bit chunk bounds in `src/crypto.rs`.
- **Win32 Resource & Build Script Hygiene (`src/win.rs`, `src/theme.rs`, `src/ui/win32.rs`, `scripts/build-portable.ps1`)**: Added RAII `ComInitGuard` (`CoUninitialize`) and `WlanLib` `FreeLibrary` guards, guarded `reg_enum_string_values` against `ERROR_MORE_DATA` loops, freed `GlobalAlloc` handles on clipboard errors, removed dead checkbox brush allocations, and selected the newest built executable by timestamp in `build-portable.ps1`.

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
