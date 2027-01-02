# Architecture Split & Fuzzing / UI-Isolation Roadmap

> Scope: Concrete engineering plan for `PLAN.md` **P2-4**, **P2-5**, and **P2-7**.
> Baseline: `d336f78` (`39,171` LOC across `src/` — `25,629` in `src/*.rs` + `src/ui/*.rs`, `13,542` in `src/targets/*.rs` + `src/i18n/*.rs`).
> Rule: Pure move PRs only — zero behavior change per split, keep `pub use` re-exports so callers do not churn, and pass `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked` on Windows CI after each step.

---

## 1. Split `src/win.rs` (2,529 lines) → `src/win/`

Keep `src/win/mod.rs` as a thin re-export façade (`pub use path::*; pub use registry::*; ...`) plus shared primitives (`CancelToken` L23, `TempDirGuard` L40, `to_wide`/`from_wide_buf` L649–659, `local_timestamps` L2109).

| Target file | Approx. source lines | Owned items & responsibilities |
| :--- | :--- | :--- |
| `src/win/mod.rs` | L1–48, L649–659, L2109–2157 | Module declarations, `pub use` façade, `CancelToken`, `TempDirGuard`, UTF-16 helpers, `local_timestamps`. |
| `src/win/path.rs` | L49–66, L110–461, L877–922, L1211–1303, L1527–1560, L2023–2108 | `safe_file_stem`, `read_text_no_bom`, `atomic_write`, `unique_temp_path`, OS dir resolvers (`windows_root_dir`, `hosts_*`, `program_files_dirs`, `powershell_exe_path`, `user_profile`, `appdata_*`, `program_data`), `to_long_path`, `is_windows_reserved_name`, `validate_*` (`validate_safe_rel_path`, `validate_manifest_subdir`, `validate_single_segment_name`, `validate_safe_cli_id`, `validate_custom_restore_path`), `known_folder_path`/`shell_folder`, `expand_env_vars`, `disk_free_bytes`, `merge_path_entries`, `remap_user_path`. |
| `src/win/registry.rs` | L923–1210 | `reg_query_string`, `reg_enum_string_values`, `reg_set_hkcu_string`, `broadcast_setting_change`, `register_font_file_live`, `broadcast_font_change`. |
| `src/win/process.rs` | L462–648, L660–876, L1304–1526, L2053–2057 | `decode_console_bytes`, `read_pipe_bounded`, `ChildJobGuard`, `hidden_cmd`, `run_cmd_capture_timeout`, `run_ps_with_timeout`, `ps_quote`, `ComInitGuard`, `browse_folder`, `is_admin`, `for_each_process_entry`, `find_running_processes`, `is_process_running`, `is_process_running_matching`, `terminate_processes`, `open_in_explorer`. |
| `src/win/packages.rs` | L67–109, L1894–2022 | `WingetPackage`, `PackageSource`, `AppPackage`, `has_winget`, `has_scoop`, `has_choco`, `parse_winget_packages`, `parse_scoop_packages`, `parse_choco_packages`. |
| `src/win/wifi.rs` | L1561–1893 | Existing `pub mod wifi_native` (`list_ssids`, `export_profiles_xml`, `import_profile_xml`) re-exported from `src/win/mod.rs` as `pub use wifi::wifi_native;`. |

Move `#[cfg(test)] mod tests` (L2158–2529) into co-located unit tests per submodule (`path`, `packages`, `process`).

---

## 2. Split `src/runner.rs` (3,232 lines) → `src/runner/`

Preserve the **0 `unsafe` / 0 `windows_sys` imports** invariant established in P2-1. `src/runner/mod.rs` re-exports every current `pub` type/const/fn (`WorkerOutcome`, `WorkerEvent`, `BackupOptions`, `RestoreOptions`, `BackupLockGuard`, `BACKUP_LOCK_FILE`, `run_backup_sync`, `spawn_*`, etc.).

| Target file | Approx. source lines | Owned items & responsibilities |
| :--- | :--- | :--- |
| `src/runner/mod.rs` | L1–180, L2201–2321 | `WorkerOutcome`, `WorkerEvent`, `AppDataChoice`, `CustomChoice`, `BackupOptions`, `RestoreOptions`, `BackupSelection`, `LOCAL_APPDATA_SYSTEM_SKIP`, `stats_to_outcome*`, `status_tag`, `collect_backup_selection`, `normalize_backup_target_root`, `collect_restore_entries`, `build_restore_warning*`, `pub use` façade. |
| `src/runner/lock.rs` | L135–137, L180–289 | `BACKUP_LOCK_FILE`, `STALE_LOCK_AGE_SECS`, `BackupLockGuard` (+ stale lock parser/recovery), `InProgressMarker`. |
| `src/runner/preflight.rs` | L133–155, L290–642, L1726–1751 | `required_restore_temp_bytes`, `required_backup_free_bytes`, `scan_appdata_choices*`, `compute_selection_fingerprint`, `check_cancelled`, self-backup containment guards (`normalize_abs_key`, `relative_exclude_key`, `self_exclude_for_source`, `collect_source_folders`, `check_self_backup_guard`, `builtin_subkeys_with_self_excludes`), `running_restore_processes`. |
| `src/runner/backup.rs` | L643–1268 | `run_backup_sync` (core pipeline; later decompose into phase helpers: `plan_phase`, `copy_phase`, `encrypt_phase`, `manifest_phase`). |
| `src/runner/restore.rs` | L1337–1580, L1581–1725 | Restore orchestration extracted from `spawn_restore_worker` and snapshot encrypt/unlock orchestration from `spawn_snapshot_crypto_worker`. |
| `src/runner/verify.rs` | L1841–2200 | `probe_builtin_item`, `estimate_selection_bytes`, `estimate_backup_dry_run`, `verify_snapshot_dir`, `VerifySnapshotRequest`. |
| `src/runner/workers.rs` | L1269–1336, L1752–1840, L2137–2200 | Thin `std::thread::spawn` + `async_channel::Sender<WorkerEvent>` adapters (`spawn_backup_worker`, `spawn_restore_worker`, `spawn_snapshot_crypto_worker`, `spawn_backup_scan_worker`, `spawn_snapshots_worker`, `spawn_appdata_scan_worker`, `spawn_schedule_*_worker`, `spawn_delete_snapshot_worker`, `spawn_tools_status_worker`, `spawn_dry_run_worker`, `spawn_verify_snapshot_worker`). |

Move `#[cfg(test)] mod tests` (L2322–3232) next to `lock.rs`, `preflight.rs`, `verify.rs`, and `mod.rs`.

---

## 3. Split `src/ui/actions.rs` (2,498 lines) & `src/ui/views.rs` (2,236 lines) by Tab

`RustRestoreApp` stays defined in `src/ui/state.rs` (479 lines). Each split file adds `impl RustRestoreApp { ... }` blocks scoped to one tab/domain, keeping `src/ui/mod.rs` (529 lines) as lifecycle wiring and `src/ui/modals.rs` (1,285 lines) as modal renderers.

| Submodule pair | `actions/` handlers (line refs in `actions.rs`) | `views/` renderers (line refs in `views.rs`) |
| :--- | :--- | :--- |
| `common` / `mod` | `begin_worker`, `finish_worker`, `cancel_active_operation`, `push_toast_*`, `prompt_relaunch_admin`, `switch_language`, `toggle_theme`, `toggle_log_drawer`, `copy_log_to_clipboard`, `save_log_to_file`, `handle_worker_event` (L103–187, L263–355, L2243–2498) | `impl Render`, `switch_tab`, `render_title_bar`, `render_header_strip`, `render_table_header`, `render_tree_label_cell`, `render_log_drawer`, `render_footer`, icon/tone/log-color helpers (L41–542, L1251–1276, L1579–1662, L1987–2198) |
| `backup` | `browse_backup_root`, `open_backup_root`, `set_root_path`, `set_backup_filter`, `toggle_hide_missing`, `toggle_or_set_backup_password`, `add_dropped_custom_paths`, `collect_*_subkeys`, `build_backup_selection`, `start_backup`, `run_dry_run_preview`, `open_backup_item_source` (L188–262, L436–483, L542–598, L626–935, L1243–1350) | `render_backup_tab`, `render_backup_row` (L543–924, L1277–1402) |
| `restore` | `verify_selected_snapshot`, `launch_verify_worker`, `compare_snapshots`, `start_restore`, `confirm_and_run_restore`, `spawn_restore_with_options`, `open_restore_item_*`, `edit_restore_custom_target`, `delete_restore_snapshot_entry`, `encrypt_or_unlock_selected_snapshot`, `delete_selected_snapshot` (L936–1242, L1351–1654) | `render_restore_tab`, `render_restore_row` (L925–1250, L1403–1578) |
| `auto_backup` | `refresh_schedule_status`, `refresh_tools_status`, `load_advanced_defaults`, `build_auto_config_from_ui`, `save_and_enable_schedule`, `run_auto_backup_now`, `sync_auto_backup_from_tab`, `disable_schedule`, `open_auto_backup_log` (L396–435, L1655–2119) | `render_auto_tab` (L1663–1986) |
| `updater` | `check_for_updates`, `handle_update_check_result` (L2120–2242) | *(Update banner/actions live in `render_title_bar` / modal callbacks)* |
| `dialogs` | `show_help_about`, `show_cli_tools_dialog`, `open_appdata_picker`, `open_custom_paths_picker`, `open_packages_picker` (L356–395, L484–541, L599–625) | Existing `src/ui/modals.rs` (pair later into `modals/{confirm,password,pickers,viewer}.rs` only if it exceeds ~1,500 lines) |

---

## 4. Prerequisite `src/lib.rs` Extraction & `cargo-fuzz` Targets (P2-5)

Today `src/main.rs` (218 lines) declares all 13 modules privately (`cli`, `cng`, `crypto`, `discovery`, `fs_ops`, `i18n`, `runner`, `schedule`, `targets`, `theme`, `ui`, `updater`, `win`), so external integration tests and `cargo-fuzz` harnesses cannot import them.

1. **Extract `src/lib.rs`**:
   - Move module declarations (and `#![deny(unsafe_op_in_unsafe_fn)]`) from `src/main.rs` into `src/lib.rs` with `pub mod` for fuzzable/testable modules (gate `ui`/`theme` behind `#[cfg(feature = "gui")]` later if desired so headless Linux fuzzing skips `gpui`!).
   - Keep `src/main.rs` as a thin binary entry point: `attach_parent_console_if_needed`, panic hook, single-instance mutex, `cli::*` dispatch, and `ui::run()`.
   - Make `targets::system::parse_netsh_profiles_output` and `targets::system::parse_fonts_reg_entries` `pub` (currently `pub(super)`).
2. **Initial `fuzz/` crate (separate workspace member excluded from release `Cargo.toml`)**:
   - `fuzz_crypto_reader`: feed arbitrary bytes into `crypto::verify_snapshot_archive` / `RRBAK002` & `RRBAK003` header + chunk framing (`build_chunk_aad`, `build_chunk_aad_v3`, `decrypt_chunk`) via a thin `std::io::Cursor<&[u8]>` entry helper.
   - `fuzz_win_path_validators`: fuzz `win::path::{validate_safe_rel_path, validate_manifest_subdir, validate_single_segment_name, validate_safe_cli_id, validate_custom_restore_path, is_windows_reserved_name}` for panics, bypasses (`..`, `:`, ADS, NUL, reserved DOS names).
   - `fuzz_cli_parsers`: fuzz `schedule::parse_scheduled_task_csv`, `targets::system::parse_netsh_profiles_output`, and `targets::system::parse_fonts_reg_entries` on arbitrary UTF-8 / truncated quotes / mixed line endings.
3. **Linux CI note**: Because `cng.rs`/`win.rs` gate Win32 calls with `#[cfg(windows)]`, run nightly `cargo +nightly fuzz run <target> -- -max_total_time=60` on Linux CI only after `src/lib.rs` isolates pure-Rust logic from `windows-sys` and `gpui`.

---

## 5. `gpui-kit` / `gpui 0.3.0` (`gpui-pre`) Pinning & UI-Adapter Isolation (P2-7)

### Current coupling (measured)
- `Cargo.toml:18`: `gpui-kit = { version = "1.0.0", default-features = false, features = ["gpui-pre", "component", "assets", "web-threads"] }`
- Resolved in `Cargo.lock`: `gpui-kit 1.0.0`, `gpui-component 1.0.0`, `gpui-base 1.0.0`, `gpui 0.3.0` (`gpui-pre`).
- Blast radius is already well-contained: **only 8 files** reference `gpui` / `gpui_kit::` (`46` `use gpui` lines):
  - `src/theme.rs`
  - `src/ui/{mod,state,actions,views,modals,tree,profiles}.rs`
- Core engine (`cli`, `cng`, `crypto`, `discovery`, `fs_ops`, `i18n`, `runner`, `schedule`, `targets`, `updater`, `win`) has **zero** `gpui` imports and communicates exclusively via `async_channel::Sender<WorkerEvent>`.

### Pinning & isolation strategy
1. **Exact version pin**: Change `gpui-kit = "=1.0.0"` in `Cargo.toml` when stabilizing `v3.4.0`, and configure `.github/dependabot.yml` to `ignore` minor/major bumps on `gpui*` until explicitly evaluated on a branch. Keep `Cargo.lock` authoritative (`--locked` in CI).
2. **Isolate backend-agnostic state**: Extract pure view-model structs & selection/filter reducers from `src/ui/state.rs` and `src/ui/tree.rs` (`BackupFilter`, row descriptors, tree check/tri-state logic, `AppCommand` intent enum) with zero `gpui::Entity` / `SharedString` / `Hsla` types.
3. **Color & layout boundary**: Keep `Hsla`/`gpui` palette conversions strictly inside `src/theme.rs` (mapping semantic `CellTone` / `UiToken` enums → framework colors).
4. **Upgrade trigger**: Re-evaluate `gpui` stability once `gpui` exits `0.3.0` pre-release or if two consecutive upstream breaks require >1 day of churn. Because all business logic sits behind `WorkerEvent` + pure reducers, migrating to `egui`/`iced`/`slint`/native Win32 affects only `src/ui/` + `src/theme.rs`.

---

## 6. Recommended Execution Order

1. `src/win.rs` split (lowest merge conflict risk, zero UI coupling).
2. `src/runner.rs` split (keeps 0-`unsafe` invariant intact).
3. `src/ui/actions.rs` + `src/ui/views.rs` split by tab (pair with `ui/` reducer extraction for P2-7).
4. `src/lib.rs` extraction + `fuzz/` crate with the 3 initial fuzz targets (P2-5).
5. Pin `gpui-kit = "=1.0.0"` and add Dependabot holdback rule (P2-7).
