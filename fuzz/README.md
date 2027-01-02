# Fuzz Harnesses (`PLAN.md` P2-5)

Standalone `cargo-fuzz` package intentionally kept outside the root release workspace so
`Cargo.toml`, `Cargo.lock`, and strict `cargo-deny` audits stay untouched.

## Targets

- `fuzz_crypto_reader`: feeds arbitrary bytes into `rust_restore::crypto::verify_snapshot_archive`
  (`RRBAK002` / `RRBAK003` header, chunk framing, authentication tags, trailing-byte rejection).
- `fuzz_win_path_validators`: exercises `validate_safe_rel_path`, `validate_manifest_subdir`,
  `validate_single_segment_name`, `validate_safe_cli_id`, `validate_custom_restore_path`, and
  `is_windows_reserved_name`.
- `fuzz_cli_parsers`: exercises `targets::system::parse_fonts_reg_entries`,
  `targets::system::parse_netsh_profiles_output`, and `schedule::parse_scheduled_task_csv`.

## Running (Windows nightly MSVC with LLVM fuzzing toolchain)

```powershell
cargo +nightly fuzz run fuzz_win_path_validators -- -max_total_time=60
cargo +nightly fuzz run fuzz_cli_parsers -- -max_total_time=60
cargo +nightly fuzz run fuzz_crypto_reader -- -max_total_time=60
```

> Note: `rust-restore` links Windows CNG and GPUI; headless Linux fuzzing requires splitting
> pure-Rust parser modules behind a `gui` / `win-cng` Cargo feature flag (`v4.x`).
