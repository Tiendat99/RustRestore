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
.\scripts\build-portable.ps1 -VerifyLive -OutputDir .\dist\portable-check
```

## Engineering Guidelines

1. **Keep zero external runtime dependencies**: `Rust Restore.exe` must link strictly against standard Windows system DLLs (e.g., `KERNEL32.dll`, `user32.dll`, `gdi32.dll`, `comctl32.dll`, `comdlg32.dll`, `shell32.dll`, `ole32.dll`, `msvcrt.dll`, `ntdll.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `winhttp.dll`, and Windows API sets). Do not introduce C/C++ runtime DLLs (`vcruntime*`, `libgcc*`, `libwinpthread*`) or external assets required at runtime.
2. **Respect modular boundaries**:
   - `src/gui.rs`: Main window state, DPI-aware layout, and message routing only.
   - `src/updater.rs`: Manual GitHub Releases version check, SHA-256 verification, and portable self-update staging.
   - `src/modal.rs`: Reusable modal checklist dialog and shared Win32 control helpers.
   - `src/discovery.rs`: Backup root resolution and bounded snapshot discovery.
   - `src/runner.rs`: Background worker execution and event marshaling.
   - `src/items.rs`: Built-in target definitions, probing, and backup/restore strategies.
   - `src/fs_ops.rs`: Reparse-point-safe filesystem probing and copying.
   - `src/win.rs`: Low-level Win32 dialogs, hidden command invocation, PowerShell runner, and path helpers.
   - `build.rs`: Procedural icon generation, application manifest, `VS_VERSION_INFO`, and COFF `.rsrc` construction.
3. **Filesystem & command safety**:
   - Always check `is_reparse_point` before traversing directories or copying files so junctions and symbolic links never cause infinite loops or cross-volume leaks.
   - Escape any path passed into generated PowerShell scripts using `win::ps_quote`.
   - Use `win::hidden_cmd` for child processes so the GUI never flashes console windows.
4. **Tests**: Add unit tests for new parsing, discovery, remapping, or filesystem behaviors, and update [`CHANGELOG.md`](CHANGELOG.md) when adding user-facing features or fixes.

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
