# Contributing to Rust Restore

Contributions are welcome via Pull Requests to `main`.

## Development Setup

- **OS**: Windows 10/11 (x64) with Visual Studio Build Tools / Windows SDK
- **Toolchain**: `stable-x86_64-pc-windows-msvc` with `+crt-static` (configured in [`rust-toolchain.toml`](rust-toolchain.toml) and [`.cargo/config.toml`](.cargo/config.toml))

## Required Verification

Run all checks locally before opening a Pull Request:

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.\scripts\build-portable.ps1 -WriteChecksums -VerifyLive -OutputDir .\dist\portable-check
```

## Guidelines

- **Zero external runtime dependencies**: link only standard Windows system DLLs; avoid external runtime DLLs or unpacked assets.
- **Safety & path hygiene**: document every `unsafe` block with `// SAFETY:` (`#![deny(unsafe_op_in_unsafe_fn)]`), check `is_reparse_point` before traversing or copying paths, validate manifest/restore targets via `validate_safe_rel_path` / `validate_custom_restore_path` / `validate_safe_cli_id`, use `SecretString` / `zeroize_bytes` for passphrases, and use `atomic_write`, `ps_quote`, and `hidden_cmd`.
- **Tests & changelog**: add tests for behavior or UI/i18n changes and summarize user-facing updates in [`CHANGELOG.md`](CHANGELOG.md).

## Pull Request Flow

1. Fork [Tiendat99/RustRestore](https://github.com/Tiendat99/RustRestore) and create a branch (`git checkout -b feat/short-name`).
2. Commit tested changes, push to your fork, and open a PR targeting `main`.
