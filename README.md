# Rust Restore

[![GitHub Release](https://img.shields.io/github/v/release/Tiendat99/RustRestore?label=Release&color=2ea44f)](https://github.com/Tiendat99/RustRestore/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tiendat99/RustRestore/total?label=Downloads&color=0078D6)](https://github.com/Tiendat99/RustRestore/releases)
[![CI](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml)
[![Release](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Windows 10/11 x64](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#download-portable-zip)

A fast, standalone, zero-dependency native Windows GUI & CLI tool written in Rust for backing up and restoring user data, developer environments, browser profiles, system configuration, and installed app lists (`Winget` / `Scoop` / `Chocolatey`) across Windows reinstalls.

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
| **Self-Update** | Click **Settings ▾ → Check Update** anytime to download & verify new releases (`WinHTTP` + `SHA-256`) |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/backup-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/backup-light.png" />
  <img width="1136" height="748" alt="Rust Restore Windows GUI — Backup Tab" src="docs/screenshots/backup-dark.png" />
</picture>

<details>
<summary>More screenshots (Dark &amp; Light Mode — Backup &amp; Auto-Backup)</summary>

| Dark Mode | Light Mode |
| :---: | :---: |
| ![Backup Tab (Dark Mode)](docs/screenshots/backup-dark.png) | ![Backup Tab (Light Mode)](docs/screenshots/backup-light.png) |
| ![Auto-Backup Tab (Dark Mode)](docs/screenshots/auto-backup-dark.png) | ![Auto-Backup Tab (Light Mode)](docs/screenshots/auto-backup-light.png) |

</details>

### Quick Start

1. **Download** [`RUST-RESTORE-win64-portable.zip`](https://github.com/Tiendat99/RustRestore/releases/latest/download/RUST-RESTORE-win64-portable.zip).
2. **Extract** the ZIP anywhere (e.g. a USB drive or secondary partition).
3. **Double-click `Rust Restore.exe`** to launch immediately.

<details>
<summary>Optional: Verify SHA-256 checksum &amp; Windows SmartScreen note</summary>

Verify your downloaded ZIP against [`SHA256SUMS.txt`](https://github.com/Tiendat99/RustRestore/releases/latest/download/SHA256SUMS.txt) in PowerShell:

```powershell
(Get-FileHash .\RUST-RESTORE-win64-portable.zip -Algorithm SHA256).Hash.ToLower()
```

**Windows SmartScreen**: Because this open-source binary is not Authenticode-signed, Windows Defender SmartScreen may show *"Windows protected your PC"* on first launch. Click **More info → Run anyway**, verify the SHA-256 hash above, or [build locally from source](#building-from-source).

</details>

> **Important Safety Notice**
> - **Separate Backup Drive**: Store backups on a **separate physical drive or partition** from `C:` (avoid unencrypted `OneDrive`/cloud-synced folders, since snapshots may contain SSH private keys and plaintext WiFi credentials).
> - **Browser Passwords & Cookies (DPAPI)**: Chromium saved passwords (`Login Data`) and cookies are encrypted with Windows DPAPI tied to the original Windows installation and are **not** exported. Export passwords via your browser or enable encrypted Sync before reinstalling Windows.
> - **OneDrive Files On-Demand**: Dehydrated (cloud-only) OneDrive placeholders are skipped instead of silently hydrated. Mark folders as *Always keep on this device* and let them finish downloading before backing up.

---

## Key Features

- **38 Built-in Windows Targets** across 9 categories:
  - **Apps**: Installed Apps (`Winget` / `Scoop` / `Chocolatey` — exports `InstalledApps.csv`, `InstalledApps.txt`, `WingetApps.json`, `ScoopApps.json`, and `ChocoApps.json` with per-manager sub-item filters) and Microsoft Store / Appx packages (`StoreApps.csv`, reference only).
  - **User Folders**: Desktop, Documents, Downloads, Pictures, Videos, and Music (resolved from Windows User Shell Folders with `%USERPROFILE%` fallback).
  - **Browsers**: Brave, Google Chrome, Microsoft Edge, Coc Coc, Vivaldi (`Bookmarks`, `Bookmarks.bak`, `Preferences`, `Secure Preferences`, `Extensions`, `Local Extension Settings`, `Sync Extension Settings`, `Shortcuts`, `Favicons`, `Web Data` across `Default` and `Profile *`), Opera / Opera GX (`Opera Stable` & `Opera GX Stable`), Firefox, and Zen Browser profiles.
  - **Gaming**: Steam (`config`, `userdata`, `libraryfolders.vdf`, `InstalledSteamGames.txt`) and Game Saves (`Saved Games`, `Documents\My Games`).
  - **System**: Environment variables & `PATH` (JSON/TXT export + safe deduplicated User `PATH` merge on restore), `hosts` file, Windows Setup Registry (`HKCU\...\Run`, `HKLM\...\Run`, `Explorer\Advanced`, `Themes\Personalize`, `Control Panel\Desktop`), custom user fonts + `HKCU_Fonts.reg`, custom scheduled task XMLs (reference/manual import), and Drivers/Services/Power Plan/SystemInfo reference.
  - **Network**: WiFi profile XMLs & keys (locale-independent native `wlanapi.dll` `WlanGetProfile` / `WlanSetProfile` with `netsh` fallback) and IP/adapter/DNS reference.
  - **Dev**: `.ssh`, `.gitconfig` / `.gitignore_global`, VS Code & Cursor settings/keybindings/snippets/profiles + extension list & CLI reinstall, `.gemini`, Home Dotfiles (`.claude`, `.claude.json`, `.codex`, `.npmrc`, `.yarnrc.yml`, `.cargo/config.toml`, `.wslconfig`, `.vimrc`), and Windows Terminal / PowerShell (`PS5` & `PS7`) profiles.
  - **AppData**: Windhawk (`%ProgramData%\Windhawk`), UniGetUI, LocalSend, and Windows Sticky Notes.
  - **Licenses**: Windows/Office activation status (`slmgr.vbs` / `ospp.vbs`, reference only).
- **GPUI GPU-Accelerated Desktop UI (`src/theme.rs`, `src/ui/`)**:
  - Custom GPUI title bar + single calm header strip (`Backup Folder` with recent folder history, `Browse...`, `Open`, Admin UAC pill, Light/Dark Theme toggle, `?` Help, and unified **Settings ▾** menu for 8 languages, Manual GitHub Updates, and Package Managers Status) paired with an icon-derived accent palette (deep navy-slate Dark mode / cool-slate Light mode with Rust orange, cyan, amber, and mint accents), segmented **Backup · Restore · Auto-Backup** tab bar, and Lucide SVG icons.
  - Virtualized **Backup** and **Restore** tree views (`v_virtual_list`) with tri-state checkboxes, capsule category tags, centered empty state, unified **Auto-Backup** schedule cards, reactive modal dialogs (`Dialog` / `AlertDialog`), toast notifications, and collapsible monospace **Activity Log Drawer** (`Ctrl+J`).
- **Minimalist Layout, Filters, Profiles & Persistence (`src/ui/profiles.rs`, `src/i18n/prefs.rs`)**:
  - Live Search (`Ctrl+F`) with inline clear `×`, **Filter ▾** popup (`All`, `Found`, `Selected`, `Browsers`, `Dev`, `System`, `Apps & Extra` + **Hide Not Found**), **Select ▾** (`Recommended`, `All`, `None`), **Profiles ▾** (5 presets, saved user profiles, `.rrprofile.json` import/export), **+ Add ▾** (AppData & Custom Folders), **Password: Off/Set** toggle pill, and live estimated size + destination free space summary in the footer alongside **Preview...** (Dry Run).
  - Multi-level Tree View (up to 5 levels), tri-state `[-]` checkboxes, and smart **Drag & Drop** (drop files/folders onto the Backup list to add custom targets, or onto the Backup Folder bar to switch root).
- **Package Manager Reinstall Picker (`Winget` / `Scoop` / `Chocolatey`)**:
  - Reads `WingetApps.json`, `ScoopApps.json`, and `ChocoApps.json` from a snapshot with `All` / `Winget` / `Scoop` / `Choco` filters. Scoop restore automatically runs `scoop bucket add <bucket>` for non-`main` buckets; Chocolatey installs require **Administrator** privileges.
- **Incremental Sync, Mirror Pruning & AES-256-GCM Snapshot Protection**:
  - Switch in **Auto-Backup** between Timestamped Snapshots (`Backup_YYYY-MM-DD_HHMMSS`) and Incremental Sync (`Backup_Latest`, skipping unchanged files, with optional Mirror Sync pruning), or toggle optional `MSZIP` + `PBKDF2-HMAC-SHA256` (600,000 iterations) + `AES-256-GCM` encryption (`snapshot.rrbak`).
- **Command-Line Automation & Scheduled Auto-Backup (`src/cli.rs`, `--auto-backup`)**:
  - Scriptable CLI commands (`--help`, `--version`, `--list-snapshots [--json]`, `--verify`, `--dry-run`, `--backup`, `--restore`, `--auto-backup`) with `--password-env` / `--password-stdin` secret handling (blocking plaintext `--password` flags).
  - Register Windows Task Scheduler jobs (`Daily`, `Weekly` with weekday selector, or `At Logon`) with DPAPI-protected optional encryption password, `Keep Last` snapshot retention (`All`, `3`, `5`, `10`), `Run Now`, and `AutoBackup.log`.
- **8 UI Languages & DPAPI Notice**:
  - Auto-detects Windows UI language or switches live between English, Vietnamese, Simplified Chinese, Japanese, Korean, Spanish, French, and German (`rust-restore-ui.json`), and explicitly reminds users about Chromium DPAPI password portability before reinstalling Windows.
- **Zero External Runtime Dependencies**:
  - Built on Rust + GPUI (`Direct3D 11` / `DirectWrite` / `AccessKit` / bundled Lucide SVG icons) targeting `x86_64-pc-windows-msvc` with static C runtime (`+crt-static`), Per-Monitor V2 DPI awareness, and `<longPathAware>true</longPathAware>`, plus embedded procedural multi-res icon, manifest, and `VS_VERSION_INFO` resources—linking strictly standard Windows system DLLs.

---

## How to Use

Use the top bar to pick or drag-and-drop your **Backup Folder** (`Browse...` / `Open` / Recent clock menu), toggle **Light/Dark Theme** or open **Settings ▾** in the title bar for language, Admin elevation, Package Managers Status, and GitHub updates, or click `Info` (`F1`) for shortcuts. Toggle the bottom Activity Log anytime with **Activity Log** (`Ctrl+J`).

### 1. Backup Tab

1. Confirm or browse to your destination **Backup Folder** (dropping files/folders onto the Backup list adds them directly as custom targets).
2. Narrow items with **Search** (`Ctrl+F`), **Filter ▾**, **Select ▾**, or apply a preset/profile via **Profiles ▾**; use **+ Add ▾** to include `%APPDATA%`/`%LOCALAPPDATA%` folders or custom paths.
3. Expand any row (`>` chevron or double-click) to choose specific sub-items, click **Password: Off/Set** if AES-256-GCM encryption is desired, inspect size via **Preview...** (Dry Run) in the footer, and click **Start Backup**.

### 2. Restore Tab

1. Choose a snapshot from the **Snapshot** dropdown (or click **Refresh** / `F5`), and use `...` (**Snapshot Actions**) to **Verify**, **Compare**, **Encrypt / Unlock**, or **Delete**.
2. Filter or bulk-select items via **Search** (`Ctrl+F`) / **Select ▾**, open **Reinstall Apps...** if package lists are present, and click **Restore Selected** (critical overwrites save pre-restore safety backups under `%LOCALAPPDATA%\RustRestore\PreRestoreBackup\`).

### 3. Auto-Backup Tab

Configure Backup Mode (**Incremental Sync**, **Mirror Sync**, optional **AES-256 Encryption** with **Set Password...**), click **Sync from Backup Tab**, then configure Windows Task Scheduler (**Daily**, **Weekly** + weekday, or **At Logon**), time, **Auto Mode**, **Keep Last** (`All` / `3` / `5` / `10`), **Save & Enable**, **Run Now**, **Disable**, or **Open AutoBackup.log**.

### 4. Command-Line Automation (CLI)

Plaintext `--password` / `-p` flags are rejected—always pass `--password-env <VAR>` or `--password-stdin`:

```powershell
# List discovered snapshots as table or JSON
.\'Rust Restore.exe' --list-snapshots --root D:\Backups --json

# Dry-run preview and encrypted incremental mirror backup (keep last 5 full snapshots)
$env:RR_PW = "YourStrongPassphrase"
.\'Rust Restore.exe' --dry-run --root D:\Backups --incremental --appdata
.\'Rust Restore.exe' --backup --root D:\Backups --items ssh,git,vscode --incremental --mirror --keep 5 --password-env RR_PW

# Verify encrypted archive integrity or restore items (with old-user path remapping)
.\'Rust Restore.exe' --verify D:\Backups\Backup_Latest --password-env RR_PW
.\'Rust Restore.exe' --restore D:\Backups\Backup_Latest --items ssh,git --old-user OldName --password-env RR_PW
```

> **Administrator Privileges Note**: `Rust Restore.exe` runs with `asInvoker` privileges by default. Elevate only when restoring `%SystemRoot%\System32\drivers\etc\hosts`, `HKLM` registry entries (`HKLM_Run.reg`), or `%ProgramData%\Windhawk`.

---

## Building from Source

### Prerequisites

- Windows 10/11 (x64) with Visual Studio Build Tools / Windows SDK (`x86_64-pc-windows-msvc`)
- Rust toolchain targeting `x86_64-pc-windows-msvc` with static CRT (`+crt-static`, configured in [`rust-toolchain.toml`](rust-toolchain.toml) and [`.cargo/config.toml`](.cargo/config.toml))

### Quality Checks & Portable Bundle

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.\scripts\build-portable.ps1 -WriteChecksums -VerifyLive -OutputDir .\dist\portable
```

## Security & Distribution Roadmap

- **100% Free Open-Source on GitHub**: Rust Restore stays free, MIT-licensed, and distributed directly via **GitHub Releases** — no paid SaaS, no paid certificates, and no Microsoft/big-tech app stores.
- **Release Trust**: Free offline **Ed25519** signature verification for `SHA256SUMS.txt` / self-updates (plus optional free **SignPath Foundation** OSS signing) is tracked in [`docs/DISTRIBUTION.md`](docs/DISTRIBUTION.md).
- **Optional Community Package Manager**: A draft **Scoop** manifest is staged at [`packaging/scoop/rust-restore.json`](packaging/scoop/rust-restore.json) (git-based, free).
- **Screenshots**: Current screenshots in `docs/screenshots/` reflect the **`v3.3.1`** UI and will be recaptured cleanly on Windows 11 before **`v3.4.0`**.

## Contributing & Security

- Contributions follow [`CONTRIBUTING.md`](CONTRIBUTING.md).
- Security boundaries (DPAPI, WiFi plaintext keys, AES-256-GCM archives, Fail-Closed SHA-256 Updater) are documented in [`SECURITY.md`](SECURITY.md).
- Licensed under the [MIT License](LICENSE). See [`CHANGELOG.md`](CHANGELOG.md) for release notes.
