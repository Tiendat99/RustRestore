# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| `2.2.x` | Yes       |
| `2.1.x` | Upgrade to `2.2.x` |
| `< 2.1` | No        |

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

### 3. WiFi Plaintext Password Exports (`netsh ... key=clear`)

- When **WiFi Profiles & Passwords** is enabled during backup, `Rust Restore` invokes:
  - `netsh wlan export profile folder=... key=clear`
  - `netsh wlan show profile name="..." key=clear`
- This writes **unencrypted plaintext WiFi keys** into `Network\WiFi\profiles\*.xml` and `Network\WiFi\AllPasswords.txt`.
- **Caution**: Treat any backup snapshot containing `Network\WiFi` as sensitive secret material. Store snapshots on trusted or encrypted storage (e.g., BitLocker), avoid uploading snapshots to shared/cloud folders unencrypted, and uncheck **WiFi Profiles & Passwords** if sharing backup artifacts.

### 4. Other Sensitive Snapshot Artifacts

- Backups may also contain SSH private keys (`Dev\SSH`), editor/AI tool configurations (`Dev\VSCode`, `Dev\Cursor`, `Dev\Gemini`), and user-selected AppData or Custom Paths.
- To prevent symlink/junction traversal attacks or accidental cross-volume recursion, `fs_ops` checks `is_reparse_point` (`FILE_ATTRIBUTE_REPARSE_POINT`) and skips reparse points during both probing and copying.

### 5. Manual GitHub Self-Update (`src/updater.rs`)

- **No Automatic / Background Network Calls**: `Rust Restore` makes zero network requests on launch, on timers, or during backup/restore operations. Update checks occur strictly when the user clicks **Check Update**.
- **Transport, Host & Integrity Verification**: Queries `api.github.com` exclusively over HTTPS (`WinHTTP`), restricts download asset URLs to `github.com` / `githubusercontent.com` HTTPS hosts, enforces ZipSlip path validation during extraction, validates the PE executable header, and verifies SHA-256 checksums against `SHA256SUMS.txt` using Windows CNG (`BCrypt`) before staging replacement.
