# Rust Restore

[![GitHub Release](https://img.shields.io/github/v/release/Tiendat99/RustRestore?label=Release&color=2ea44f)](https://github.com/Tiendat99/RustRestore/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tiendat99/RustRestore/total?label=Downloads&color=0078D6)](https://github.com/Tiendat99/RustRestore/releases)
[![CI](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml)
[![Release](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Windows 10/11 x64](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#download-portable-zip)

A fast, standalone, zero-dependency native Windows GUI & CLI tool written in Rust for backing up and restoring `C:` drive user data, developer environments, browser profiles, system configuration, and installed app lists (Winget / Scoop / Chocolatey) across Windows reinstalls.

[Download ZIP](#download-portable-zip) · [Quick Start](#quick-start) · [Key Features](#key-features) · [How to Use](#how-to-use) · [Build from Source](#building-from-source) · [Contributing](#contributing)

---

## Download (Portable ZIP)

> **[Download `RUST-RESTORE-win64-portable.zip` (Latest Release)](https://github.com/Tiendat99/RustRestore/releases/latest/download/RUST-RESTORE-win64-portable.zip)**
>
> • **Release Notes & Older Versions**: [GitHub Releases](https://github.com/Tiendat99/RustRestore/releases)
> • **Verify File Integrity**: [`SHA256SUMS.txt`](https://github.com/Tiendat99/RustRestore/releases/latest/download/SHA256SUMS.txt)

| Item | Details |
| :--- | :--- |
| **Package** | `RUST-RESTORE-win64-portable.zip` |
| **Includes** | `Rust Restore.exe`, `README.txt`, `LICENSE`, `SHA256SUMS.txt` |
| **Requirements** | Windows 10 / 11 (x64) — zero runtime dependencies, no installer |
| **Self-Update** | Click **Check Update** in the toolbar anytime to download & verify new releases (`WinHTTP` + `SHA-256`) |

<img width="1106" height="733" alt="Rust Restore Windows GUI" src="https://github.com/user-attachments/assets/5361b2df-918c-4d59-82b7-5b6d651f2938" />

### Quick Start

1. **Download** [`RUST-RESTORE-win64-portable.zip`](https://github.com/Tiendat99/RustRestore/releases/latest/download/RUST-RESTORE-win64-portable.zip).
2. **Extract** the ZIP anywhere — e.g. a USB drive, secondary partition, or `E:\Backup\Rust Restore\`.
3. **Double-click `Rust Restore.exe`** to launch immediately.

<details>
<summary>Optional: Verify SHA-256 checksum &amp; Windows SmartScreen note</summary>

Verify your downloaded ZIP against [`SHA256SUMS.txt`](https://github.com/Tiendat99/RustRestore/releases/latest/download/SHA256SUMS.txt) in PowerShell:

```powershell
(Get-FileHash .\RUST-RESTORE-win64-portable.zip -Algorithm SHA256).Hash.ToLower()
```

**Windows SmartScreen**: Because this open-source binary is not Authenticode-signed, Windows Defender SmartScreen may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**, verify the SHA-256 hash above, or [build locally from source](#building-from-source).

</details>

---

## Key Features

- **38 Built-in Windows `C:` Targets** across 9 categories:
  - **Apps**: Installed Apps (`InstalledApps.csv`, `InstalledApps.txt`, `WingetApps.json`, `ScoopApps.json`, `ChocoApps.json`, plus Winget/Scoop/Chocolatey sub-item filters) and Microsoft Store / Appx packages (`StoreApps.csv`, reference only).
  - **User Folders**: Desktop, Documents, Downloads, Pictures, Videos, and Music (resolved from Windows User Shell Folders with `%USERPROFILE%` fallback).
  - **Browsers**: Brave, Google Chrome, Microsoft Edge, Coc Coc, Vivaldi (`Bookmarks`, `Bookmarks.bak`, `Preferences`, `Secure Preferences`, `Extensions`, `Local Extension Settings`, `Sync Extension Settings`, `Shortcuts`, `Favicons`, `Web Data` across `Default` and `Profile *`), Opera / Opera GX (`Opera Stable` & `Opera GX Stable`), Firefox, and Zen Browser profiles.
  - **Gaming**: Steam (`config`, `userdata`, `libraryfolders.vdf`, `InstalledSteamGames.txt`) and Game Saves (`Saved Games`, `Documents\My Games`, Black Myth: Wukong).
  - **System**: Environment variables & `PATH` (JSON/TXT export + safe deduplicated User `PATH` merge on restore), `hosts` file, Windows Setup Registry (`HKCU\...\Run`, `HKLM\...\Run`, `Explorer\Advanced`, `Themes\Personalize`, `Control Panel\Desktop`), custom user fonts + `HKCU_Fonts.reg`, custom scheduled task XMLs (reference/manual import), and Drivers/Services/Power Plan/SystemInfo reference.
  - **Network**: WiFi profile XMLs & keys (locale-independent native `wlanapi.dll` `WlanGetProfile` / `WlanSetProfile` with `netsh` `key=clear` / `netsh wlan add profile` fallback) and IP/adapter/DNS reference.
  - **Dev**: `.ssh`, `.gitconfig` / `.gitignore_global`, VS Code & Cursor settings/keybindings/snippets/profiles + extension list & CLI reinstall, `.gemini`, Home Dotfiles (`.claude`, `.claude.json`, `.codex`, `.npmrc`, `.yarnrc.yml`, `.cargo/config.toml`, `.wslconfig`, `.vimrc`), and Windows Terminal / PowerShell (`PS5` & `PS7`) profiles.
  - **AppData**: Windhawk (`%ProgramData%\Windhawk`), UniGetUI, LocalSend, and Windows Sticky Notes.
  - **Licenses**: Windows/Office activation status (`slmgr.vbs` / `ospp.vbs`, reference only).
- **Modern Windows 11 Fluent UI & Ergonomic UX (`src/theme.rs`, `src/ui/controls.rs`, `src/ui/fluent_dlg.rs`)**:
  - Top segmented pill navigation, rounded inputs/comboboxes/progress bar, pill-style toggle switches, clickable Administrator UAC badge (`runas` elevation relaunch), and custom dark/light **Fluent dialogs** (`RustRestoreFluentDlgClass`) replacing legacy Windows popups.
  - Comfort-height 30px tree rows with hover highlights, capsule Category & Status badges, and a collapsible bottom **Activity Log Drawer** (`Ctrl+J`).
- **Quick Filters, Backup Profiles & Smart Selection Persistence (`src/ui/profiles.rs`, `src/i18n/prefs.rs`)**:
  - Instant Search (`Ctrl+F`) with inline clear button, domain **Filter Chips** (`All`, `Found`, `Selected`, `Browsers`, `Dev`, `System`, `Apps & Extra`), **Hide Not Found** toggle, and live selected payload size + destination free space display.
  - 5 built-in **Presets** (*Full Windows Migration*, *Developer Workstation*, *Personal & Browsers*, *Gaming & Media*, *Lightweight System Configs*), custom saved user profiles, `.rrprofile.json` import/export, and full selection/AppData/Custom/subtree persistence in `rust-restore-ui.json`.
  - Multi-level Tree View (`▸` / double-click / `Left` & `Right` keys up to 5 levels), tri-state `[-]` checkboxes, multi-row checklist picker with **Remove**, and smart **Drag & Drop** (drop onto the Backup list to add custom targets, or elsewhere to switch Backup Folder).
- **Interactive AppData Picker**: Scans `%APPDATA%` (`Roaming`) and `%LOCALAPPDATA%` (`Local`), skips Windows system folders, and excludes transient caches (`Cache`, `Code Cache`, `GPUCache`, `Crashpad`, `Service Worker`, etc.).
- **Custom `C:\` Paths Picker**: Add any extra folders or files via native Windows dialogs; paths under `C:\Users\<old_user>\` automatically remap to the current `%USERPROFILE%` when restoring to a new username.
- **Package Manager Bulk Reinstall Picker (Winget / Scoop / Chocolatey)**: Reads `WingetApps.json`, `ScoopApps.json`, and `ChocoApps.json` from a snapshot and lets you selectively reinstall applications with `winget install --id <id> --exact`, `scoop install <id>`, or `choco install <id> -y`.
- **Incremental Sync, Mirror Pruning & AES-256-GCM Snapshot Protection**:
  - Switch between **Timestamped Snapshot** (`Backup_YYYY-MM-DD_HHMMSS`) and **Incremental Sync** (`Backup_Latest`, skipping unchanged files, with optional **Mirror Sync** pruning of deleted files).
  - Optionally compress (`MSZIP`) and password-protect snapshots into authenticated encrypted `snapshot.rrbak` archives (`PBKDF2-HMAC-SHA256` 600,000 iterations + `AES-256-GCM` via Windows CNG), and encrypt, unlock/decrypt, verify, or delete snapshots from the GUI or CLI.
- **Full Command-Line Automation & Scheduled Auto-Backup (`src/cli.rs`, `--auto-backup`)**:
  - Scriptable CLI commands (`--help`, `--version`, `--list-snapshots [--json]`, `--verify`, `--dry-run`, `--backup`, `--restore`, `--auto-backup`) with parent-console attachment and `--password-env` / `--password-stdin` secret handling (blocking plaintext `--password` flags).
  - Register Windows Task Scheduler jobs (`Daily`, `Weekly`, or `At Windows Logon`) with DPAPI-protected optional encryption password, `Keep Last` snapshot retention (`All`, `3`, `5`, `10`), `Run Now`, and `AutoBackup.log`.
- **8 UI Languages & Dark/Light Themes**: Auto-detects Windows UI language or switches live between English, Vietnamese, Simplified Chinese, Japanese, Korean, Spanish, French, and German (saved in `rust-restore-ui.json`), with high-contrast Dark and Light themes.
- **DPAPI Browser Password Notice**: Chromium browsers encrypt `Login Data` using Windows DPAPI tied to the original Windows installation and user SID. `Rust Restore` explicitly surfaces a reminder to export passwords to CSV or enable browser Sync before wiping `C:`.
- **Flexible Nested & Direct Snapshot Discovery**: Automatically detects the backup root next to the executable, in `Backup Data` / `Backups` / `Backup` subfolders, parent directories, or `E:\Backup`, and discovers both direct `Backup_*` folders and nested snapshot trees containing `backup_manifest.json` (with UTF-8 BOM tolerance and newest-first sorting).
- **Manual-Only GitHub Self-Update (`Check Update`)**: Click **Check Update** in the top toolbar to check `Tiendat99/RustRestore` Releases on GitHub via Windows `WinHTTP` (zero background or startup network requests). When a newer version is available and confirmed by the user, `Rust Restore` enforces `WINHTTP_OPTION_REDIRECT_POLICY_NEVER` with pre-redirect and post-redirect URL validation against GitHub release hosts on port `443`, validates the asset filename (`validate_single_segment_name`), downloads the portable package, enforces fail-closed SHA-256 verification against `SHA256SUMS.txt` (both ZIP and extracted EXE) via Windows CNG (`BCrypt`), safely replaces `Rust Restore.exe` in place (writing diagnostics to `%TEMP%\rr_update_*.log`), and restarts automatically.
- **Zero External Runtime Dependencies**: Built purely on the Windows Win32 API (`windows-sys`), Common Controls v6 (`ComCtl32`), Per-Monitor V2 DPI awareness (`SetProcessDpiAwarenessContext`), and `<longPathAware>true</longPathAware>`, with a procedurally rendered multi-resolution icon (`16`, `32`, `48`, `256` px), embedded COFF `.rsrc` manifest, and `VS_VERSION_INFO` metadata—linking only against standard Windows system DLLs.

---

## How to Use

Use the 2-row top header to pick or drag-and-drop the **Backup Folder** (`Browse...` / `Open` / `Recent` MRU menu), check or click your privilege level (**Administrator** or **Standard • Run as Admin**), click **Check Update** to manually check and apply GitHub portable updates, toggle **Theme: Dark / Light**, switch between the 8 supported UI languages, or click **? Help** (`F1`) to view shortcuts. Toggle the bottom Activity Log drawer anytime with **Activity Log** (`Ctrl+J`).

### 1. Backup Tab (`1. Backup (Save from C:)`)

1. Set, browse, or drag-and-drop your destination **Backup Folder** (dropping folders onto the Backup list adds them directly as custom targets).
2. Narrow targets with the live **Search** box (`Ctrl+F`), **Filter Chips** (`All`, `Found`, `Selected`, `Browsers`, `Dev`, `System`, `Apps & Extra`), **Hide Not Found**, or apply a preset/saved profile via **Profiles v** (plus `.rrprofile.json` export/import).
3. Expand individual branches (`▸` / double-click) to check or uncheck specific sub-items (shown via tri-state `[-]` checkboxes), or right-click a row to run **Back Up Only This Item Now...**.
4. Optionally open **+ AppData...** or **+ Custom Paths...** to include additional folders or files, monitor live estimated payload & destination free space in the bottom summary bar, and run **Preview...** (Dry Run) before committing.
5. Click **Start Backup** to create a timestamped `Backup_YYYY-MM-DD_HHMMSS` snapshot (or update `Backup_Latest` in Incremental Sync mode) containing `backup_manifest.json` and `Backup_Summary.txt`.

### 2. Restore Tab (`2. Restore (Apply to C:)`)

1. Select a discovered snapshot from the **Snapshot** dropdown (or click **Refresh** / press `F5`) and inspect its date, host/user, item count, size, and encryption state in the inline info bar (with quick **Open Folder**, **Encrypt / Unlock**, and **Safety Backup** actions).
2. Run **Verify** to validate manifest & encrypted archive integrity, or **Compare...** to diff against another snapshot.
3. Search (`Ctrl+F`) or choose items to restore (**Restorable**, **All**, **None**, **Expand / Collapse All** — including Level-1 target previews on locked snapshots — plus **Reinstall Apps...** with `All` / `Winget` / `Scoop` / `Choco` filters). Encrypted snapshots use selective filtered decryption when restoring a subset of items.
4. Close detected running apps manually or via the optional **Close detected running apps automatically** checkbox in the pre-restore confirmation dialog. Critical overwrites (`hosts`, Env Vars, Registry, `.ssh`, browsers) automatically save pre-restore backups under `%LOCALAPPDATA%\RustRestore\PreRestoreBackup\` (retaining up to 15).
5. Click **Restore Selected** to apply selected files, settings, and selected packages to `C:`.

### 3. Advanced Tab (`3. Advanced (Sync, Security & Auto)`)

1. **Backup Mode & Protection**: Choose Timestamped Snapshot or Incremental Sync (`Backup_Latest`, with optional **Mirror Sync** pruning), enable **Password-protect backups (Compressed & AES-256-GCM)**, or use **Encrypt Selected Snapshot...**, **Unlock / Decrypt Snapshot...**, and **Delete Selected Snapshot...**.
2. **Scheduled Auto-Backup**: Configure Windows Task Scheduler (`Daily`, `Weekly`, or `At Windows Logon`), run time, auto mode, retention (**Keep Last** `All` / `3` / `5` / `10`), and optional DPAPI-protected encryption password; inspect live synced targets or click **Sync from Backup Tab**, then click **Save & Enable**, **Run Now**, or **Disable**.
3. **Package Managers & Logs**: Inspect live availability of `winget`, `scoop`, and `choco`, or open `AutoBackup.log`.

### 4. Command-Line Automation (CLI)

Pass flags on the command line for headless scripting (plaintext `--password` / `-p` flags are intentionally disallowed—use `--password-env <VAR>` or `--password-stdin`):

- **Commands**: `--help` (`-h`), `--version` (`-V`), `--list-snapshots [--root <DIR>] [--json]`, `--verify <DIR>`, `--dry-run`, `--backup`, `--restore <DIR>`, `--auto-backup [--config <PATH>]`.
- **Common Options**: `--root <DIR>`, `--items <id1,id2,...>`, `--all`, `--incremental`, `--full`, `--mirror`, `--appdata`, `--custom <PATH>`, `--keep <N>`, `--old-user <NAME>`, `--json`, `--lang <en|vi|zh|ja|ko|es|fr|de>`, `--password-env <VAR>`, `--password-stdin`.

```powershell
# List discovered snapshots as table or JSON
.\'Rust Restore.exe' --list-snapshots --root E:\Backup --json

# Dry-run preview and encrypted incremental mirror backup (keep last 5 full snapshots)
$env:RR_PW = "YourStrongPassphrase"
.\'Rust Restore.exe' --dry-run --root E:\Backup --incremental --appdata
.\'Rust Restore.exe' --backup --root E:\Backup --items ssh,git,vscode --incremental --mirror --keep 5 --password-env RR_PW

# Verify encrypted archive integrity or restore items (with old-user path remapping)
.\'Rust Restore.exe' --verify E:\Backup\Backup_Latest --password-env RR_PW
.\'Rust Restore.exe' --restore E:\Backup\Backup_Latest --items ssh,git --old-user OldName --password-env RR_PW
```

> **Administrator Privileges Note**: `Rust Restore.exe` runs with `asInvoker` privileges by default. Standard user permissions are sufficient for most user folders, browsers, and dev tools. Right-click `Rust Restore.exe` and choose **Run as administrator** when restoring `C:\Windows\System32\drivers\etc\hosts`, `HKLM` registry entries (`HKLM_Run.reg`), or `%ProgramData%\Windhawk`.

---

## Architecture

```text
rust-restore/
├── build.rs                      # Procedural icon, Win32 Per-Monitor V2 + longPathAware manifest, COFF .rsrc & VS_VERSION_INFO
├── Cargo.toml                    # Crate metadata, windows-sys features, compact release profile
├── rust-toolchain.toml           # Pinned stable-x86_64-pc-windows-gnu toolchain
├── rustfmt.toml                  # Rust 2021 formatting configuration
├── scripts/
│   └── build-portable.ps1        # Local fmt/clippy/test/release build, PE/DLL, CLI smoke & live window/layout verifier
└── src/
    ├── main.rs                   # Entrypoint (#![deny(unsafe_op_in_unsafe_fn)]), safe console attach, CLI/GUI dispatch
    ├── cli.rs                    # Headless CLI parser/runner (--list-snapshots, --verify, --dry-run, --backup, --restore)
    ├── cng.rs                    # Shared CNG AlgGuard, nt_ok, SHA-256, DPAPI, Base64 & SecretString zeroization
    ├── crypto.rs                 # MSZIP compression + PBKDF2 (600k) / AES-256-GCM crypto + selective decrypt
    ├── discovery.rs              # Backup root resolution, bounded snapshot discovery, comparison & retention
    ├── e2e_tests.rs              # End-to-end integration test suite (#[cfg(test)])
    ├── fs_ops.rs                 # Reparse-point-safe probing, full/incremental/mirror copy & long-path helpers
    ├── i18n/                     # 8-language localization (mod.rs, prefs.rs, keys.rs, translations.rs, items.rs, formatters.rs)
    ├── runner.rs                 # Parallel backup/restore/verify/dry-run/crypto background workers & transactions
    ├── schedule.rs               # Windows Task Scheduler automation, DPAPI secrets, retention & AutoBackup.log
    ├── targets/                  # 38 built-in targets & dynamic trees (mod.rs, catalog.rs, tree.rs, browsers.rs, dev.rs, packages.rs, system.rs, common.rs, tests.rs)
    ├── theme.rs                  # Dark/Light Fluent Blue themes, DWM dark/rounded window, capsule pills & toggle switches
    ├── ui/                       # Modular Win32 GUI (mod.rs, controls.rs, fluent_dlg.rs, profiles.rs, state.rs, layout.rs, tree.rs, actions.rs, modal.rs, win32.rs)
    ├── updater.rs                # Manual GitHub Releases self-updater (WinHTTP + fail-closed SHA-256 + swap log)
    └── win.rs                    # Native Win32 token/known-folder/registry/WiFi/process helpers & parser utils
```

## Building from Source

### Prerequisites

- Windows x64 (or cross-compilation environment with `x86_64-pc-windows-gnu` MinGW-w64 toolchain)
- Rust toolchain targeting `x86_64-pc-windows-gnu` (automatically selected by [`rust-toolchain.toml`](rust-toolchain.toml) and [`.cargo/config.toml`](.cargo/config.toml))

### Quality Checks & Build

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The release binary is output to `target\x86_64-pc-windows-gnu\release\rust-restore.exe` (with the procedurally rendered multi-resolution icon, Per-Monitor V2 + long-path manifest, and `VS_VERSION_INFO` metadata compiled directly into its embedded `.rsrc` section by `build.rs`).

### Automated Portable Build & Verification Script

```powershell
# Run checks, build release exe, verify VersionInfo + DLL imports, and stage into ..\Rust Restore
.\scripts\build-portable.ps1

# Also generate SHA256SUMS.txt, run CLI smoke checks, launch the staged executable, verify RustRestoreMainWindow + laid-out controls, and close via WM_CLOSE
.\scripts\build-portable.ps1 -WriteChecksums -VerifyLive

# Fast release staging into a custom directory without re-running fmt/clippy/tests (pass -Offline in air-gapped environments)
.\scripts\build-portable.ps1 -SkipTests -OutputDir .\dist\portable -Offline
```

## Contributing

Contributions are welcome! Anyone can fork this repository, create commits on a feature/fix branch, and open a Pull Request for review before merging into `main`:

1. **Fork** [Tiendat99/RustRestore](https://github.com/Tiendat99/RustRestore/fork) on GitHub.
2. Create a branch, commit your changes, and run the local verification suite (`cargo fmt --check`, `cargo clippy`, `cargo test`).
3. Open a **Pull Request** targeting `main`. CI runs automatically, and `@Tiendat99` reviews every PR before merging.

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full step-by-step Git guide and engineering guidelines, or open a [Bug Report / Feature Request](https://github.com/Tiendat99/RustRestore/issues/new/choose).

## Security & Privacy

See [SECURITY.md](SECURITY.md) for important details regarding Administrator elevation boundaries, Windows DPAPI behavior for Chromium passwords, encrypted `snapshot.rrbak` archives, and WiFi plaintext key exports (`netsh ... key=clear`).

## License

Licensed under the [MIT License](LICENSE). See [`CHANGELOG.md`](CHANGELOG.md) for version history.
