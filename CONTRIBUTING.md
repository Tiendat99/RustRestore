# Contributing to Rust Restore

Thank you for your interest in contributing to **Rust Restore**!

## Development Environment

- **OS**: Windows 10/11 (x64)
- **Toolchain**: Rust `stable-x86_64-pc-windows-gnu` (configured in [`rust-toolchain.toml`](rust-toolchain.toml) and [`.cargo/config.toml`](.cargo/config.toml))

Verify your toolchain with:

```powershell
rustup show
cargo --version
```

## Coding Standards & Required Checks

Before opening a pull request, ensure all checks pass locally:

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.\scripts\build-portable.ps1 -WriteChecksums -VerifyLive -OutputDir .\dist\portable-check
```

## Engineering Guidelines

1. **Keep zero external runtime dependencies**: `Rust Restore.exe` must link strictly against standard Windows system DLLs (`KERNEL32.dll`, `user32.dll`, `gdi32.dll`, `advapi32.dll`, `comctl32.dll`, `comdlg32.dll`, `shell32.dll`, `ole32.dll`, `dwmapi.dll`, `crypt32.dll`, `cabinet.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `winhttp.dll`, `msvcrt.dll`, `ntdll.dll`, and Windows API sets). Do not introduce C/C++ runtime DLLs (`vcruntime*`, `libgcc*`, `libwinpthread*`) or external assets required at runtime.
2. **Respect modular boundaries**:
   - `src/main.rs`: Crate entrypoint (`#![deny(unsafe_op_in_unsafe_fn)]`), safe parent-console attach, and CLI/GUI dispatch.
   - `src/cli.rs`: Headless CLI parsing and execution (`--list-snapshots`, `--verify`, `--dry-run`, `--backup`, `--restore`, `--auto-backup`).
   - `src/ui/`: Main window state, Fluent controls/dialogs, backup profiles, DPI-aware layout, tree rendering, actions, and Win32 helpers (`mod.rs`, `controls.rs`, `fluent_dlg.rs`, `profiles.rs`, `state.rs`, `layout.rs`, `tree.rs`, `actions.rs`, `modal.rs`, `win32.rs`).
   - `src/theme.rs` & `src/i18n/`: Dark/Light palettes, owner-draw helpers, and 8-language localization (`mod.rs`, `prefs.rs`, `keys.rs`, `translations.rs`, `items.rs`, `formatters.rs`).
   - `src/updater.rs`: Manual GitHub Releases version check, fail-closed SHA-256 verification, pre/post-redirect host & port check, and portable self-update staging.
   - `src/discovery.rs`: Backup root resolution, bounded snapshot discovery, comparison, and retention pruning.
   - `src/runner.rs` & `src/schedule.rs`: Background parallel workers, cancellation, transactional backup/restore, and Windows Task Scheduler automation.
   - `src/targets/`: 38 built-in target definitions, probing, dynamic trees, and backup/restore strategies (`mod.rs`, `catalog.rs`, `tree.rs`, `browsers.rs`, `dev.rs`, `packages.rs`, `system.rs`, `common.rs`, `tests.rs`).
   - `src/cng.rs` & `src/crypto.rs`: Windows CNG/DPAPI/SHA-256/`SecretString` zeroization and `MSZIP` + `PBKDF2` (600k) / `AES-256-GCM` archive crypto.
   - `src/fs_ops.rs` & `src/win.rs`: Reparse-point-safe filesystem operations, long-path (`\\?\`) helpers, Win32 APIs (`OpenProcessToken`, `SHGetKnownFolderPath`, `RegGetValueW`, `CreateToolhelp32Snapshot`, dynamic `wlanapi.dll`), `atomic_write`, `ps_quote`, and `hidden_cmd`.
   - `build.rs`: Procedural icon generation, `PerMonitorV2` + `longPathAware` application manifest, `VS_VERSION_INFO`, and COFF `.rsrc` construction.
3. **Safety, security & command hygiene**:
   - Annotate every `unsafe` block with a `// SAFETY:` comment explaining the invariant (`#![deny(unsafe_op_in_unsafe_fn)]` is enforced crate-wide).
   - Always check `is_reparse_point` before traversing directories or copying files, and validate relative/custom paths (`validate_safe_rel_path`, `validate_manifest_subdir`, `validate_custom_restore_path`) and CLI package/extension IDs (`validate_safe_cli_id`) against traversal, injection, and Windows reserved names.
   - Use `SecretString` / `zeroize_bytes` for passphrases, `win::atomic_write` for manifests/configs, `win::ps_quote` for PowerShell arguments, and `win::hidden_cmd` for child processes so the GUI never flashes console windows.
4. **Tests**: Add unit/integration tests (see `src/e2e_tests.rs` and module `tests` submodules) for new parsing, discovery, crypto, UI/i18n parity, or filesystem behaviors, and update [`CHANGELOG.md`](CHANGELOG.md) when adding user-facing features or fixes.

## Pull Request Process

All changes to `main` are reviewed by the maintainer (`@Tiendat99`) via Pull Requests. Anyone can fork the repository, commit changes on a branch, and submit a PR for review:

1. **Fork the repository** on GitHub (`https://github.com/Tiendat99/RustRestore`).
2. **Clone your fork** and track upstream `main`:

   ```powershell
   git clone https://github.com/<your-username>/RustRestore.git
   cd RustRestore
   git remote add upstream https://github.com/Tiendat99/RustRestore.git
   ```

3. **Create a focused feature or bugfix branch** (never commit directly to `main`):

   ```powershell
   git checkout -b feat/short-description
   ```

4. **Make your edits, verify locally, and commit**:

   ```powershell
   cargo fmt --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo test --locked
   git add -A
   git commit -m "feat: clear summary of your change"
   ```

5. **Push to your fork and open a Pull Request** targeting `Tiendat99/RustRestore:main`:

   ```powershell
   git push -u origin feat/short-description
   ```

6. Fill out [`.github/pull_request_template.md`](.github/pull_request_template.md). Automated CI checks must pass, and `@Tiendat99` (via [`.github/CODEOWNERS`](.github/CODEOWNERS)) will review and approve before merging into `main`.
