## Summary

Describe the changes made in this pull request and why they are needed.

## Related Issue

Closes #

## Type of Change

- [ ] Bug fix (non-breaking change addressing an issue)
- [ ] New feature (e.g., new built-in target, restore option, UI enhancement)
- [ ] Refactor / build / CI / documentation improvement

## Verification Checklist

- [ ] `cargo fmt --check` passes cleanly
- [ ] `cargo clippy --locked --all-targets -- -D warnings` passes with zero warnings
- [ ] `cargo test --locked` passes all unit tests
- [ ] `.\scripts\build-portable.ps1 -WriteChecksums -VerifyLive -OutputDir .\dist\portable-pr` succeeds (PE DLL imports are Windows system DLLs only, `VersionInfo` is valid, CLI smoke checks pass, `RustRestoreMainWindow` opens and closes cleanly on `WM_CLOSE`)
- [ ] Filesystem operations skip reparse points/symlinks (`is_reparse_point`) and PowerShell arguments use `ps_quote`
- [ ] `CHANGELOG.md` and `README.md` / `SECURITY.md` updated if user-facing behavior or privileges changed
