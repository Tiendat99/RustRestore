# Distribution, Code Signing & Release Checklist

This guide tracks the remaining trust and distribution steps for shipping **Rust Restore** (`v3.4.0+`) without SmartScreen warnings, weak update verification, manual ZIP-only installs, or outdated README screenshots.

---

## 1. Windows Authenticode Code Signing

Eliminates the Windows Defender SmartScreen *"Windows protected your PC"* warning and builds trust with antivirus/EDR engines.

### Option A — SignPath Foundation (Recommended for OSS, Free)

1. Confirm eligibility requirements (public MIT repository, active releases, reproducible/CI-built artifacts from GitHub Actions).
2. Apply at [SignPath Foundation](https://signpath.org/apply) with:
   - Repository: `https://github.com/Tiendat99/RustRestore`
   - Build workflow: `.github/workflows/release.yml`
   - Artifact: `Rust Restore.exe`
3. Add GitHub Actions secrets (`SIGNPATH_API_TOKEN`, organization/project/policy slugs) and update `.github/workflows/release.yml` to submit the built binary to SignPath **before** zipping `RUST-RESTORE-win64-portable.zip` and generating `SHA256SUMS.txt`.
4. Note the SignPath Foundation attribution requirement in `README.md` once approved.

### Option B — Azure Trusted Signing (Paid, Low Cost)

1. Create an Azure Trusted Signing account and complete identity validation.
2. Create a Public Trust certificate profile.
3. Authenticate GitHub Actions via OIDC (federated credentials — no long-lived client secrets) using `azure/trusted-signing-action`.
4. Sign `Rust Restore.exe` with `SHA256` digest and RFC 3161 timestamp (`http://timestamp.acs.microsoft.com`) **before** creating the ZIP and `SHA256SUMS.txt`.
5. Verify on Windows:
   ```powershell
   Get-AuthenticodeSignature '.\dist\portable\Rust Restore.exe' | Format-List Status, SignerCertificate, TimeStamperCertificate
   ```

---

## 2. Ed25519 Release Signing (Self-Updater Supply-Chain Hardening)

Currently `SHA256SUMS.txt` is downloaded from the same GitHub Release as the `.zip`. If a release token or account is compromised, both files could be replaced together.

1. Generate an offline Ed25519 keypair (keep the private key **outside** the repository, stored in an encrypted backup / HSM / password manager).
2. Store the private signing key in a protected GitHub Environment secret (e.g. `RELEASE_ED25519_PRIVATE_KEY`) requiring manual approval for `release` deployments.
3. In `.github/workflows/release.yml`, sign `SHA256SUMS.txt` and upload `SHA256SUMS.txt.sig` alongside the release assets.
4. Pin the corresponding Ed25519 public key in `src/updater.rs` and verify `SHA256SUMS.txt.sig` **fail-closed** before extracting or launching any update.
5. Document key rotation steps in `SECURITY.md` before pinning the first production key.
6. Test the negative case: tamper with both `RUST-RESTORE-win64-portable.zip` and `SHA256SUMS.txt` and confirm the updater refuses to proceed.

---

## 3. Package Manager Distribution (`Winget`, `Scoop`, `Chocolatey`)

Draft manifest templates live in `packaging/`. Replace every `<SHA256_OF_ZIP>` placeholder with the **real** lowercase/uppercase SHA-256 hash of `RUST-RESTORE-win64-portable.zip` from the published GitHub Release before submitting.

### A. Winget (`microsoft/winget-pkgs`)

Draft templates:
- `packaging/winget/Tiendat99.RustRestore.yaml`
- `packaging/winget/Tiendat99.RustRestore.installer.yaml`
- `packaging/winget/Tiendat99.RustRestore.locale.en-US.yaml`

Checklist:
1. Wait until the target release tag (e.g. `v3.4.0`) is published and compute the ZIP hash:
   ```powershell
   (Get-FileHash .\RUST-RESTORE-win64-portable.zip -Algorithm SHA256).Hash
   ```
2. Update `PackageVersion`, `InstallerUrl`, `InstallerSha256` (uppercase hex), `ReleaseDate`, and `ReleaseNotesUrl` across all 3 files.
3. Validate locally on Windows:
   ```powershell
   winget validate --manifest .\packaging\winget
   winget install --manifest .\packaging\winget --disable-interactivity
   ```
4. Submit a PR to `microsoft/winget-pkgs` placing the files under `manifests/t/Tiendat99/RustRestore/<version>/` (or automate subsequent updates with `wingetcreate update` / `vedantmgoyal9/winget-releaser`).

### B. Scoop (`extras` or custom bucket)

Draft template: `packaging/scoop/rust-restore.json`

Checklist:
1. Compute the lowercase SHA-256 hash of `RUST-RESTORE-win64-portable.zip` and replace `<SHA256_OF_ZIP>`.
2. Validate the JSON schema and test locally:
   ```powershell
   scoop install .\packaging\scoop\rust-restore.json
   rust-restore --version
   ```
3. Either publish a dedicated bucket (`Tiendat99/scoop-bucket`) immediately with zero wait time, or submit a PR to `ScoopInstaller/Extras` once the repository meets Extras' popularity/notability requirements (typically stars + active releases + signed/trusted binary).

### C. Chocolatey

1. Install the Chocolatey CLI (`choco`) on Windows.
2. Scaffold a package (`choco new rust-restore`) using the portable ZIP URL, SHA-256 checksum, MIT license, and `tools/chocolateyinstall.ps1` (`Install-ChocolateyZipPackage`).
3. Verify locally (`choco pack`, `choco install rust-restore --source . -y`, test `rust-restore --version`, `choco uninstall rust-restore -y`).
4. Note: Chocolatey installs require an elevated (Administrator) shell.
5. Push to the Chocolatey Community Repository (`choco push`) with your API key and pass automated package validation/moderation.

---

## 4. Re-Capturing Clean `v3.4+` Screenshots

Before tagging `v3.4.0`, recapture all 4 images in `docs/screenshots/` on a clean Windows 11 machine/VM:

- `docs/screenshots/backup-dark.png`
- `docs/screenshots/backup-light.png`
- `docs/screenshots/auto-backup-dark.png`
- `docs/screenshots/auto-backup-light.png`

Pre-capture hygiene checklist:
- [ ] Window title bar shows the **matching release version** (e.g. `v3.4.0`, not `v3.3.1`).
- [ ] Backup folder path uses a **clean, non-PII, non-cloud secondary drive** (e.g. `D:\RustRestore Backups` — never `C:\Users\<real-name>\OneDrive - ...`).
- [ ] No leftover tool/editor UI artifacts or crop junk (such as `"Exploring 48s >"` at the bottom edge of `auto-backup-dark.png`).
- [ ] Both **Dark** and **Light** themes match the exact same window dimensions and clean sample target state.
- [ ] Installed Apps target reflects `Winget / Scoop / Chocolatey` wording and Auto-Backup shows consistent Incremental Sync controls.
- [ ] Confirm PNGs are cleanly cropped and reasonably compressed before committing.
