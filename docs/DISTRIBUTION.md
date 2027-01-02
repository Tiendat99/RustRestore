# Distribution, Free Signing & Release Checklist (GitHub-Only)

**Rust Restore** is **100% free, MIT-licensed, open-source software distributed directly via GitHub Releases** — no paid SaaS, no paid code-signing certificates, and no Microsoft/big-tech app stores.

---

## 1. Primary Distribution: GitHub Releases (Portable ZIP)

Every tagged release (`v*`) built by `.github/workflows/release.yml` publishes:
- `RUST-RESTORE-win64-portable.zip` (`Rust Restore.exe`, `README.txt`, `LICENSE`, `SHA256SUMS.txt`)
- `SHA256SUMS.txt` (SHA-256 hashes for both the extracted `.exe` and the `.zip`)

Optional free, git-based distribution:
- **Scoop (custom GitHub bucket or community bucket)**: Draft template at `packaging/scoop/rust-restore.json`. Replace `<SHA256_OF_ZIP>` with the real lowercase SHA-256 hash of `RUST-RESTORE-win64-portable.zip`, verify locally with `scoop install .\packaging\scoop\rust-restore.json`, and publish to your own `Tiendat99/scoop-bucket` repo.

---

## 2. Free Ed25519 Release Signing (Self-Updater Supply-Chain Hardening)

Currently `SHA256SUMS.txt` is fetched from the same GitHub Release as the `.zip`. If a release token or account is compromised, both files could be replaced together.

1. Generate an offline Ed25519 keypair (keep the private key **outside** the repository, stored securely in an encrypted backup / password manager).
2. Store the private signing key in a protected GitHub Environment secret (e.g. `RELEASE_ED25519_PRIVATE_KEY`) requiring manual approval for `release` deployments.
3. In `.github/workflows/release.yml`, sign `SHA256SUMS.txt` and upload `SHA256SUMS.txt.sig` alongside the release assets.
4. Pin the corresponding Ed25519 public key in `src/updater.rs` and verify `SHA256SUMS.txt.sig` **fail-closed** before extracting or launching any update.
5. Document key rotation steps in `SECURITY.md` before pinning the first production key.
6. Test the negative case: tamper with both `RUST-RESTORE-win64-portable.zip` and `SHA256SUMS.txt` and confirm the updater refuses to proceed.

---

## 3. Optional Free OSS Authenticode Signing (SignPath Foundation)

If you later want to remove the Windows SmartScreen *"Windows protected your PC"* prompt **at zero cost** without buying a commercial certificate:

1. Apply at [SignPath Foundation](https://signpath.org/apply) (free for public MIT OSS projects built reproducibly from GitHub Actions).
2. Configure `.github/workflows/release.yml` to submit `Rust Restore.exe` before zipping `RUST-RESTORE-win64-portable.zip` and computing `SHA256SUMS.txt`.
3. Add SignPath attribution to `README.md` once approved.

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
- [ ] Installed Apps target reflects `Winget / Scoop / Choco` wording, Chromium/Gecko rows show real counts/sizes, `Preview...` sits in the Backup toolbar, and Auto-Backup shows consistent Incremental Sync controls.
- [ ] Confirm PNGs are cleanly cropped and reasonably compressed before committing.
