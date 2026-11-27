# Changelog

All notable changes to **Rust Restore** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
