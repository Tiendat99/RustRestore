# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| `3.0.x` | Yes       |
| `2.2.x` | Upgrade to `3.0.x` |
| `< 2.2` | No        |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities, credential leaks, or privilege-escalation bugs.

Instead, report vulnerabilities privately through GitHub's **Security Advisories** (*Security -> Advisories -> Report a vulnerability*) on this repository. Include:

- Affected version and build target (`x86_64-pc-windows-gnu`)
- Windows version and privilege context (Standard user vs. Administrator)
- Clear reproduction steps or proof-of-concept
- Potential impact

## Security Boundaries & Sensitive Data Handling

Understanding how **Rust Restore** interacts with Windows permissions and credentials is critical when creating, storing, and restoring backup snapshots:

### 1. Administrator Elevation Boundaries (`asInvoker`)

- `Rust Restore.exe` embeds `<requestedExecutionLevel level="asInvoker" uiAccess="false"/>` in its Win32 manifest and runs without elevation by default.
- Standard user privileges are used for user profile directories, AppData, browsers, SSH/Git/editor configs, user environment variables, and `HKCU` registry keys.
- Administrator elevation (**Run as administrator**) is only required when restoring privileged system targets:
  - `C:\Windows\System32\drivers\etc\hosts`
  - `HKLM\Software\Microsoft\Windows\CurrentVersion\Run` (`HKLM_Run.reg`)
  - `%ProgramData%\Windhawk`
  - Manual import of exported scheduled task XMLs (`System\ScheduledTasks`)
- **Recommendation**: Run as a standard user whenever elevated targets are not needed, and always inspect `.reg` files, `User_EnvVars.json`, `hosts`, and custom paths inside any untrusted snapshot before applying a restore.

### 2. Chromium Browser Passwords & Windows DPAPI

- Chromium-based browsers (Brave, Google Chrome, Microsoft Edge, Coc Coc) encrypt saved passwords (`Login Data`) using **Windows DPAPI** bound to the original Windows installation and user account keys.
- `Rust Restore` copies profile configuration, bookmarks, preferences, and extension metadata (`Bookmarks`, `Preferences`, `Secure Preferences`, `Extensions`, `Local Extension Settings`, `Sync Extension Settings`, `Shortcuts`, `Favicons`, `Web Data`) and does **not** decrypt or export `Login Data` credentials.
- Raw profile copies will not migrate saved Chromium passwords onto a freshly reinstalled Windows `C:` drive. Export passwords to CSV via the browser or enable encrypted browser Sync prior to wiping `C:`, and delete plaintext CSV exports promptly after re-importing them.

### 3. WiFi Plaintext Password Exports (`wlanapi.dll` / `netsh ... key=clear`)

- When **WiFi Profiles & Passwords** is enabled during backup, `Rust Restore` uses the native locale-independent Windows WLAN API (`wlanapi.dll` `WlanGetProfile` with `WLAN_PROFILE_GET_PLAINTEXT_KEY`)—falling back to `netsh wlan export profile ... key=clear` / `netsh wlan show profile ... key=clear` if needed.
- This writes **unencrypted plaintext WiFi keys** into `Network\WiFi\profiles\*.xml` and `Network\WiFi\AllPasswords.txt`.
- **Caution**: Treat any backup snapshot containing `Network\WiFi` as sensitive secret material. Store snapshots on trusted or AES-256-GCM encrypted storage (e.g., BitLocker or `snapshot.rrbak` encryption), avoid uploading unencrypted snapshots to shared/cloud folders, and uncheck **WiFi Profiles & Passwords** if sharing backup artifacts.

### 4. Encrypted Snapshot Archives (`snapshot.rrbak`), CLI & Auto-Backup Secrets

- **Snapshot Encryption**: Optionally compresses (`MSZIP`) and encrypts snapshot payloads into `snapshot.rrbak` using Windows CNG `PBKDF2-HMAC-SHA256` (`600,000` iterations) and `AES-256-GCM` over 4 MiB authenticated chunks (`src/crypto.rs`). Selective filtered restore (`decrypt_snapshot_archive_filtered`) still authenticates the full GCM stream, and `encrypt_snapshot_dir` refuses to overwrite an already-encrypted snapshot directory.
- **In-Memory Secret Handling**: Passphrases are held in zeroizing buffers (`SecretString` / `zeroize_bytes` in `src/cng.rs`), and modal password inputs wipe edit controls on cancel/close.
- **CLI & Scheduled Auto-Backup**: Plaintext CLI password flags (`--password` / `-p`) are rejected to prevent process-list exposure—use `--password-env <VAR>` or `--password-stdin`. Scheduled auto-backup (`src/schedule.rs`) stores optional encryption passwords protected by per-user Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`), never plaintext JSON.

### 5. Path Safety, Atomic Writes & Pre-Restore Safety Backups

- Backups may contain SSH private keys (`Dev\SSH`), editor/AI tool configurations (`Dev\VSCode`, `Dev\Cursor`, `Dev\Gemini`), and user-selected AppData or Custom Paths.
- **Path Traversal & Reserved Device Guard**: `validate_safe_rel_path` and `validate_manifest_subdir` reject `..` traversal, drive-rooted/UNC paths, trailing dots/spaces, and Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`) across manifest subdirs, AppData `target_name`, and archive extraction.
- **Reparse-Point & Transaction Safety**: `fs_ops` checks `is_reparse_point` (`FILE_ATTRIBUTE_REPARSE_POINT`) to skip junctions/symlinks during probing and copying. JSON configs/manifests use `atomic_write`, incomplete runs carry `.backup_in_progress`, and critical restores (`hosts`, Env Vars, Registry, `.ssh`, browsers) save pre-restore safety backups under `%LOCALAPPDATA%\RustRestore\PreRestoreBackup\` (retaining up to 15).

### 6. Manual GitHub Self-Update (`src/updater.rs`)

- **No Automatic / Background Network Calls**: `Rust Restore` makes zero network requests on launch, on timers, or during backup/restore operations. Update checks occur strictly when the user clicks **Check Update**.
- **Transport, Host & Integrity Verification**: Queries `api.github.com` exclusively over HTTPS (`WinHTTP`), validates both configured and post-redirect (`WINHTTP_OPTION_URL`) URLs against `github.com` / `githubusercontent.com` HTTPS hosts, enforces ZipSlip path validation during extraction, validates the PE executable header, enforces fail-closed SHA-256 checksum verification against `SHA256SUMS.txt` (both the portable `.zip` and extracted `.exe`) via Windows CNG (`BCrypt`), and records any executable replacement error diagnostics to `%TEMP%\rr_update.log`.
