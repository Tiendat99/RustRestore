# Rust Restore

[![GitHub Release](https://img.shields.io/github/v/release/Tiendat99/RustRestore?label=Release&color=2ea44f)](https://github.com/Tiendat99/RustRestore/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tiendat99/RustRestore/total?label=Downloads&color=0078D6)](https://github.com/Tiendat99/RustRestore/releases)
[![CI](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/ci.yml)
[![Release](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml/badge.svg)](https://github.com/Tiendat99/RustRestore/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Windows 10/11 x64](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#download-portable-zip)

A fast, standalone, zero-dependency native Windows GUI tool written in Rust for backing up and restoring `C:` drive user data, developer environments, browser profiles, system configuration, and Winget app lists across Windows reinstalls.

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

- **32 Built-in Windows `C:` Targets** across 9 categories:
  - **Apps**: Installed Apps (`InstalledApps.csv`, `InstalledApps.txt`, `WingetApps.json`, plus Winget/Scoop/Chocolatey sub-item filters) and Microsoft Store / Appx packages (`StoreApps.csv`, reference only).
  - **User Folders**: Desktop, Documents, Downloads, and Pictures (resolved from Windows User Shell Folders with `%USERPROFILE%` fallback).
  - **Browsers**: Brave, Google Chrome, Microsoft Edge, Coc Coc (`Bookmarks`, `Bookmarks.bak`, `Preferences`, `Secure Preferences`, `Extensions`, `Local Extension Settings`, `Sync Extension Settings`, `Shortcuts`, `Favicons`, `Web Data` across `Default` and `Profile *`), and Firefox profiles.
  - **Gaming**: Steam (`config`, `userdata`, `libraryfolders.vdf`, `InstalledSteamGames.txt`) and Game Saves (`Saved Games`, `Documents\My Games`, Black Myth: Wukong).
  - **System**: Environment variables & `PATH` (JSON/TXT export + safe deduplicated User `PATH` merge on restore), `hosts` file, Windows Setup Registry (`HKCU\...\Run`, `HKLM\...\Run`, `Explorer\Advanced`, `Themes\Personalize`, `Control Panel\Desktop`), custom user fonts + `HKCU_Fonts.reg`, custom scheduled task XMLs (reference/manual import), and Drivers/Services/Power Plan/SystemInfo reference.
  - **Network**: WiFi profile XMLs & keys (`netsh wlan export profile ... key=clear` / `netsh wlan add profile` on restore) and IP/adapter/DNS reference.
  - **Dev**: `.ssh`, `.gitconfig` / `.gitignore_global`, VS Code & Cursor settings/keybindings/snippets/profiles + extension list & CLI reinstall, `.gemini`, and Windows Terminal / PowerShell (`PS5` & `PS7`) profiles.
  - **AppData**: Windhawk (`%ProgramData%\Windhawk`), UniGetUI, LocalSend, and Windows Sticky Notes.
  - **Licenses**: Windows/Office activation status (`slmgr.vbs` / `ospp.vbs`, reference only).
- **Multi-Level Tree View & Expand / Collapse All**:
  - Click **Expand / Collapse All** on either the Backup or Restore tab to expand or collapse all expandable items in the list at once.
  - Click `▸` / double-click any row (or use `Left` / `Right` arrow keys) to drill down up to 5 tree levels (`MAX_SUBTREE_DEPTH`) with smart homogeneous folder/file-type stopping, and right-click any row for quick single-item backup/restore, folder navigation, custom path editing, or snapshot entry deletion.
- **Interactive AppData Picker**: Scans `%APPDATA%` (`Roaming`) and `%LOCALAPPDATA%` (`Local`), skips Windows system folders, and excludes transient caches (`Cache`, `Code Cache`, `GPUCache`, `Crashpad`, `Service Worker`, etc.).
- **Custom `C:\` Paths Picker**: Add any extra folders or files via native Windows dialogs; paths under `C:\Users\<old_user>\` automatically remap to the current `%USERPROFILE%` when restoring to a new username.
- **Winget Bulk Reinstall Picker**: Reads `WingetApps.json` from a snapshot and lets you selectively reinstall applications with `winget install --id <id> --exact`.
- **Incremental Sync & AES-256-GCM Snapshot Protection**:
  - Switch between **Timestamped Snapshot** (`Backup_YYYY-MM-DD_HHMMSS`) and **Incremental Sync** (`Backup_Latest`, skipping unchanged files).
  - Optionally compress (`MSZIP`) and password-protect snapshots into authenticated encrypted `snapshot.rrbak` archives (`PBKDF2-HMAC-SHA256` + `AES-256-GCM` via Windows CNG), and encrypt, unlock/decrypt, or delete existing snapshots from the **Advanced** tab.
- **Scheduled Auto-Backup (`--auto-backup`)**: Register a Windows Task Scheduler job (`Daily`, `Weekly`, or `At Windows Logon`) with `Keep Last` snapshot retention pruning (`All`, `3`, `5`, `10`), `Run Now`, and `AutoBackup.log`.
- **8 UI Languages & Dark/Light Themes**: Auto-detects Windows UI language or switches live between English, Vietnamese, Simplified Chinese, Japanese, Korean, Spanish, French, and German (saved in `rust-restore-ui.json`), with high-contrast Dark and Light themes.
- **DPAPI Browser Password Notice**: Chromium browsers encrypt `Login Data` using Windows DPAPI tied to the original Windows installation and user SID. `Rust Restore` explicitly surfaces a reminder to export passwords to CSV or enable browser Sync before wiping `C:`.
- **Flexible Nested & Direct Snapshot Discovery**: Automatically detects the backup root next to the executable, in `Backup Data` / `Backups` / `Backup` subfolders, parent directories, or `E:\Backup`, and discovers both direct `Backup_*` folders and nested snapshot trees containing `backup_manifest.json` (with UTF-8 BOM tolerance and newest-first sorting).
- **Manual-Only GitHub Self-Update (`Check Update`)**: Click **Check Update** in the top toolbar to check `Tiendat99/RustRestore` Releases on GitHub via Windows `WinHTTP` (zero background or startup network requests). When a newer version is available and confirmed by the user, `Rust Restore` downloads the portable package, verifies its SHA-256 hash via Windows CNG (`BCrypt`) against `SHA256SUMS.txt`, safely updates `Rust Restore.exe` in place, and restarts automatically.
- **Zero External Runtime Dependencies**: Built purely on the Windows Win32 API (`windows-sys`), Common Controls v6 (`ComCtl32`), and Per-Monitor V2 DPI awareness (`SetProcessDpiAwarenessContext`), with a procedurally rendered multi-resolution icon (`16`, `32`, `48`, `256` px), embedded COFF `.rsrc` manifest, and `VS_VERSION_INFO` metadata—linking only against standard Windows system DLLs.

---

## How to Use

Use the top toolbar to choose the **Backup Folder** (`Browse...` / `Open`), check your current privilege level (`Administrator` or `Standard`), click **Check Update** to manually check and apply GitHub portable updates, toggle **Theme: Dark / Light**, or switch between the 8 supported UI languages.

### 1. Backup Tab (`1. Backup (Save from C:)`)

1. Set or browse to your destination **Backup Folder**.
2. Review the live-probed targets on `C:` (or use **Recommended**, **All**, **None**, **Rescan C:**, and **Expand / Collapse All**).
3. Expand individual branches (`▸` / double-click) to check or uncheck specific sub-items, or right-click a row to run **Back Up Only This Item Now...**.
4. Optionally open **Pick AppData Folders...** or **Custom Paths...** to include additional folders or files.
5. Click **Start Backup** to create a timestamped `Backup_YYYY-MM-DD_HHMMSS` snapshot (or update `Backup_Latest` in Incremental Sync mode) containing `backup_manifest.json` and `Backup_Summary.txt`.

### 2. Restore Tab (`2. Restore (Apply to C:)`)

1. Select a discovered snapshot from the **Snapshot** dropdown (or click **Refresh**). Encrypted snapshots prompt for their password when unlocked or restored.
2. Choose items to restore (**Restorable**, **All**, **None**, **Expand / Collapse All**) and optionally pick apps via **Pick Winget Apps...**.
3. Right-click any item for per-item actions (**Restore Only This Item Now...**, **Edit Custom Restore Path...**, **Delete Item from Snapshot...**, **Open Backup Subfolder**, **Open Target Location on C:**).
4. Close running browsers (`brave.exe`, `chrome.exe`, `msedge.exe`, `browser.exe`, `firefox.exe`) or `steam.exe` before restoring their data.
5. Click **Restore Selected** to apply selected files, settings, and Winget packages to `C:`.

### 3. Advanced Tab (`3. Advanced (Sync, Security & Auto)`)

1. **Backup Mode & Protection**: Choose Timestamped Snapshot or Incremental Sync (`Backup_Latest`), enable **Password-protect backups (Compressed & AES-256-GCM)**, or use **Encrypt Selected Snapshot...**, **Unlock / Decrypt Snapshot...**, and **Delete Selected Snapshot...**.
2. **Scheduled Auto-Backup**: Configure Windows Task Scheduler (`Daily`, `Weekly`, or `At Windows Logon`), run time, auto mode, and retention (**Keep Last** `All` / `3` / `5` / `10`), then click **Save & Enable**, **Run Now**, or **Disable**.
3. **Package Managers & Logs**: Inspect live availability of `winget`, `scoop`, and `choco`, or open `AutoBackup.log`.

> **Administrator Privileges Note**: `Rust Restore.exe` runs with `asInvoker` privileges by default. Standard user permissions are sufficient for most user folders, browsers, and dev tools. Right-click `Rust Restore.exe` and choose **Run as administrator** when restoring `C:\Windows\System32\drivers\etc\hosts`, `HKLM` registry entries (`HKLM_Run.reg`), or `%ProgramData%\Windhawk`.

---

## Architecture

```text
rust-restore/
├── build.rs                      # Procedural RGBA/PNG icon, Win32 manifest, COFF .rsrc & VS_VERSION_INFO
├── Cargo.toml                    # Crate metadata, windows-sys features, compact release profile
├── rust-toolchain.toml           # Pinned stable-x86_64-pc-windows-gnu toolchain
├── rustfmt.toml                  # Rust 2021 formatting configuration
├── scripts/
│   └── build-portable.ps1        # Local fmt/clippy/test/release build, PE/DLL & live window verifier
└── src/
    ├── main.rs                   # Windows GUI entry point, --auto-backup CLI & startup dialog
    ├── gui.rs                    # Main window (RustRestoreMainWindow), 3-tab UI, DPI layout & routing
    ├── i18n.rs                   # 8-language localization, Windows locale detection & rust-restore-ui.json
    ├── theme.rs                  # Dark/Light Win32 themes, DWM dark titlebar & custom-drawn controls
    ├── crypto.rs                 # MSZIP compression + PBKDF2-HMAC-SHA256 / AES-256-GCM snapshot crypto
    ├── schedule.rs               # Windows Task Scheduler automation, retention & AutoBackup.log
    ├── updater.rs                # Manual GitHub Releases self-updater (WinHTTP + SHA-256 + swap)
    ├── discovery.rs              # Backup root resolution, nested/direct snapshot discovery & editing
    ├── modal.rs                  # Reusable Win32 checklist modal & password/text prompt dialogs
    ├── runner.rs                 # Background backup/restore/crypto worker threads & event dispatch
    ├── items.rs                  # 32 built-in target specs, probing, multi-level trees & strategies
    ├── fs_ops.rs                 # Reparse-point-safe probing, full/delta copy & homogeneity trace
    └── win.rs                    # Win32 dialogs, UTF-16 helpers, hidden PowerShell & Winget parser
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

The release binary is output to `target\x86_64-pc-windows-gnu\release\rust-restore.exe` and the generated multi-resolution icon is written to `assets\app.ico`.

### Automated Portable Build & Verification Script

```powershell
# Run checks, build release exe, verify VersionInfo + DLL imports, and stage into ..\Rust Restore
.\scripts\build-portable.ps1

# Also generate SHA256SUMS.txt, launch the staged executable, verify RustRestoreMainWindow, and close via WM_CLOSE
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
