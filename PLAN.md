# PLAN.md — Đánh giá & Phẫu thuật toàn diện RustRestore (Business & Tech)

> **Phạm vi audit**: Repo `Tiendat99/RustRestore` · Phiên bản `v3.3.3` · Commit `86bc7c045691e73a383ec5c4bbbbfdefa2746de7` · Ngày audit: `2026-12-28`  
> **Quy mô thực tế**: `37,945` dòng code/config (trong đó `i18n/` chiếm `~8,021` dòng, `ui/` chiếm `~8,799` dòng) · `790` packages trong `Cargo.lock` · `159` hàm `#[test]` · `38` built-in targets · `9` tags release (`v2.2.0` → `v3.3.3` trong **28 ngày**, repo tạo `2026-11-27`).  
> **Traction GitHub thực tế (live)**: **`0` stars · `0` forks · `0` watchers · `0` issues · `0` PRs · `fundingLinks: []` · `1` contributor duy nhất (`Tiendat99` / `Tien Dat`, `13` commits)** · Tổng lượt tải `.zip` toàn bộ 9 releases: **`45` downloads** (`v2.2.0`: 15, `v3.0.0`: 5, `v3.1.0`: 2, `v3.1.1`: 4, `v3.2.0`: 2, `v3.3.0`: 2, `v3.3.1`: 3, `v3.3.2`: 8, `v3.3.3`: 4).  
> **Tông giọng**: **Cực kỳ gắt, không vuốt ve, không "LGTM" xã giao.** Mục tiêu là cứu app khỏi bẫy "project cá nhân bóng bẩy nhưng không ai dám dùng thật / không thể scale".

---

## 1. Bảng điểm Tổng hợp (Thang 10)

### Tổng điểm: **5.1 / 10 — "Demo đẹp, engineering có tâm, nhưng CHƯA an toàn để giao dữ liệu sống còn & CHƯA có lý do thắng thị trường"**

| Nhóm | Tiêu chí | Điểm | Verdict ngắn |
| :--- | :--- | :---: | :--- |
| **BUSINESS** | Problem-Solution Fit | **6.5** | Đau có thật (cài lại Win / đổi máy), nhưng chỉ giải quyết nửa vời (thiếu password/cookies/cloud/wizard). |
| **BUSINESS** | Differentiation & Moat | **3.0** | Kẹt ở vùng xám giữa OneDrive/Windows Backup và Restic/Kopia/Chezmoi. Không có moat. |
| **BUSINESS** | Distribution & Trust | **2.5** | **Chết lâm sàng**: không Authenticode signing (dính SmartScreen), không có `winget`/`scoop`/`choco` manifest, updater trông như malware dropper. |
| **BUSINESS** | Onboarding & Core UX | **5.5** | UI GPUI đẹp nhưng mắc lỗi tư duy sản phẩm: default root nguy hiểm, Auto-Backup tự mâu thuẫn, thiếu Migration Wizard. |
| **BUSINESS** | Monetization & Sustainability | **2.0** | MIT 100% free, zero business model, solo-dev burnout risk cực cao (từ `v2.1.0` đến `v3.3.3` chỉ 30 ngày, rewrite cả GUI). |
| **BUSINESS** | Scope Discipline & Branding | **4.0** | Nhồi 8 ngôn ngữ sớm khi chưa có PMF; README lộ screenshot cũ `v3.3.1`, dính đường dẫn `OneDrive - NLU - ST` và rác crop UI. |
| **TECH** | Correctness & Data Integrity | **4.0** | **Có P0 phá dữ liệu / đĩa**: recursive self-backup, nuốt OneDrive placeholder, không có lockfile, không VSS. |
| **TECH** | Security & Cryptography | **5.0** | Guard path/CLI tốt, **nhưng** tự chế binary crypto container, header không bind AAD, updater thiếu chữ ký bất đối xứng, vẫn chạy PowerShell Bypass. |
| **TECH** | Architecture & Code Health | **4.5** | 13 file > 1,280 dòng (god files), dead Win32 leftovers sau khi rewrite GPUI, duplicate structs, hardcoded English lẫn trong i18n. |
| **TECH** | Dependencies & Supply Chain | **3.5** | Nghịch lý: tự viết tay `base64`/`url`/`semver`/`zip`/crypto nhưng kéo `790` crates chỉ để chạy `gpui 0.3.0` (`gpui-pre`). |
| **TECH** | Performance & Scalability | **4.5** | Encrypted "incremental" thực chất decrypt + re-encrypt toàn bộ archive; startup gọi `probe_path` trên UI thread; spam `powershell.exe`. |
| **TECH** | Windows Platform Mastery | **6.0** | Làm tốt DPAPI/CNG/WLAN native/long path/manifest, nhưng mù OneDrive reparse tags, mù VSS, mù Same-Drive check, `browser.exe` quá thô. |
| **TECH** | Testing, CI/CD & Security Ops | **5.5** | Có 159 tests + Windows CI (`fmt`, `clippy -D warnings`, `test`, smoke). Thiếu `cargo-audit`/`cargo-deny`, Dependabot, fuzzing, coverage. |
| **TECH** | Observability & Supportability | **4.0** | Không có `panic_hook`, không crash report, silent failures trong `packages.rs` và `apply_update.ps1`, updater tự xóa log. |

- **Trung bình Business**: **3.9 / 10**
- **Trung bình Tech**: **4.6 / 10** *(đã cộng điểm công bằng cho các phần hardening thực tế ở `v3.0–v3.3.3`)*
- **Rủi ro lớn nhất hiện tại**: Người dùng mới tải về bấm mặc định **Start Backup** có thể bị **tự backup đệ quy thư mục `Documents` vào chính nó**, hoặc lưu bản backup chứa WiFi plaintext/SSH keys thẳng lên **ổ `C:` / OneDrive**.

---

## 2. Những điểm LÀM TỐT (Ghi nhận công bằng trước khi mổ xẻ)

Không công kích mù quáng — repo này rõ ràng có một engineer nghiêm túc đứng sau:
1. **Static CRT + Zero runtime DLL phụ thuộc** (`.cargo/config.toml`, `scripts/build-portable.ps1`): file portable chạy độc lập trên Windows 10/11, không bắt cài VC++ Redistributable hay .NET.
2. **Kỷ luật `unsafe` trên mức trung bình**: `#![deny(unsafe_op_in_unsafe_fn)]` ở `src/main.rs:2`, có hầu hết `// SAFETY:` comments, RAII guards cho `BCRYPT_ALG_HANDLE`/`BCRYPT_KEY_HANDLE`/`COMPRESSOR_HANDLE`/`LocalFree`/`WinHttpHandle`.
3. **Path safety & CLI secret hygiene tốt**: `validate_safe_rel_path`, `validate_manifest_subdir`, `validate_custom_restore_path` (`src/win.rs:325-420`), `validate_safe_cli_id` (`src/win.rs:379`), chặn thẳng `--password` / `-p` trên CLI (`src/cli.rs:4-6`).
4. **Harden đúng hướng ở `v3.3.3`**: `WorkerOutcome` typed enum thay vì match string tiếng Anh, chặn silent downgrade encrypted `Backup_Latest`, staging `.unlock_staging`, `is_file_unchanged` chính xác theo NTFS vs FAT/exFAT (`src/fs_ops.rs:274-295`).
5. **CI/Release tự động bài bản**: Windows `ci.yml` và `release.yml` chạy `fmt`, `clippy --locked -- -D warnings`, `test --locked`, release build, CLI smoke test, checksums.
6. **Không gọi mạng nền / telemetry ngầm**: Điểm cộng lớn cho nhóm user privacy-conscious.

---

## 3. PHẪU THUẬT BUSINESS & PRODUCT (Cực gắt)

### B1. [CHẾT NGƯỜI] Distribution & Trust = 2.5 / 10
- **Không có Authenticode Code Signing**: User phổ thông vừa mở `Rust Restore.exe` là ăn ngay màn xanh *"Windows protected your PC"* (`README.md:61`). Trong thế giới app backup **có đọc `.ssh`, browser data, WiFi keys và tự update**, bắt user tự bấm *"More info → Run anyway"* là **tự sát về conversion rate** (rớt 60–80% user mới ngay tại cổng).
- **Nghịch lý tự cài đặt**: App quảng cáo backup & reinstall `Winget`, `Scoop`, `Chocolatey` nhưng **chính RustRestore lại không có manifest trên Winget / Scoop / Chocolatey**! Tech users phải tải ZIP tay trên GitHub.
- **Self-updater có hành vi giống malware dropper**: Một file EXE chưa ký số đi đẻ ra `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File %TEMP%\rr_update_...\apply_update.ps1` (`src/updater.rs:1086-1096`) để copy đè chính nó rồi relaunch. Windows Defender / CrowdStrike / Malwarebytes cực thích flag mẫu hành vi này.

### B2. [NẶNG] Zero Moat — Kẹt ở "No Man's Land"
RustRestore đang bị kẹp từ 3 phía mà chưa có vũ khí độc quyền:
- **Từ phía phổ thông**: **Windows Backup + OneDrive** miễn phí, có sẵn trong OS, ký số bởi Microsoft, sync cloud tự động, giữ được Edge passwords/settings.
- **Từ phía backup chuẩn chỉnh**: **Kopia / Restic / Duplicacy / Borg** có content-defined deduplication, snapshot immutable, hàng chục cloud backend (S3, B2, R2, SFTP, WebDAV, GDrive), crypto được audit bởi cộng đồng security toàn cầu.
- **Từ phía dev**: **Chezmoi / GNU Stow / Mackup / Winget DSC (`winget configure`)** scriptable, version-control bằng Git, chuẩn hóa toàn team.

**Câu hỏi sống còn chưa trả lời được**: *Tại sao một dev đã biết Git + Restic/Kopia lại chọn RustRestore? Tại sao một người không rành tech lại dám bấm "Run anyway" vượt qua SmartScreen để dùng RustRestore thay vì bật Windows Backup?*

### B3. [NẶNG] Lệch Core Job-To-Be-Done (Reinstall Windows / New PC)
- User không thức dậy với ước mơ "mở một cái cây 5 cấp để check subkey `exclude::`". Họ muốn: **"Tối nay tôi format ổ `C:`, sáng mai bật máy lên vẫn còn nguyên đồ nghề làm việc."**
- App **không có Guided Migration Wizard** (Bước 1: Đánh giá máy cũ & cảnh báo rủi ro → Bước 2: Kiểm tra đích khác ổ `C:` + đủ dung lượng → Bước 3: Chụp snapshot + verify → Bước 4: Checklist trước khi format gồm DPAPI/2FA/BitLocker/License → Bước 5: Restore 1 chạm trên máy mới).
- **Lỗ hổng niềm tin chí mạng về trình duyệt**: `Login Data` (mật khẩu) và `Cookies` bị DPAPI / App-Bound Encryption chặn khi đổi bản Windows. User tích xanh `Brave`/`Chrome`/`Edge` tưởng "đã backup hết trình duyệt", cài lại Win xong mất sạch mật khẩu và session → **mất niềm tin hoàn toàn**.

### B4. [NẶNG] Không phải 3-2-1 Backup (Không có Offsite / Cloud / NAS)
- Backup chỉ ghi ra folder local. Không có S3, Cloudflare R2, Backblaze B2, WebDAV, SFTP, Google Drive, thậm chí không có wrapper `rclone`.
- Kịch bản thực tế: Cháy SSD / mất laptop / nhiễm ransomware → backup trên máy mất sạch cùng máy gốc. RustRestore hiện tại chỉ là **"tool dọn nhà khi cài lại Win"**, chưa phải **"giải pháp backup"**.

### B5. [NẶNG] Zero Traction, Monetization = 0 & Burnout Risk cực cao
- **Sự thật tàn nhẫn từ GitHub live**: **`0` stars · `0` forks · `0` watchers · `0` issues · `0` PRs · `45` lượt tải `.zip` gộp cả 9 releases** (phần lớn gần như chắc chắn là tác giả tự tải test).
- MIT License, free 100%, `fundingLinks: []`, không có paid tier, không có Pro license, không có managed encrypted cloud storage, không có team/MSP fleet policy.
- Nhìn timestamp từ `gh release list`:
  - `v2.2.0` (`2026-11-27 12:37Z`) → `v3.0.0` (`2026-12-03 02:34Z`) → `v3.1.0` (`2026-12-07 03:00Z`) → **`v3.1.1` (`2026-12-07 03:54Z`, hotfix sau 54 phút)** → `v3.2.0` (`2026-12-14 09:15Z`) → **`v3.3.0` (`2026-12-14 17:29Z`, rewrite nguyên GUI sang GPUI chỉ sau 8 giờ!)** → `v3.3.1` (`2026-12-15`) → `v3.3.2` (`2026-12-20`) → `v3.3.3` (`2026-12-25`).
  - **1 người (`13` commits) tự ship 9 releases, 8 ngôn ngữ, 38 targets, 37,945 LOC và rewrite cả GUI trong 28 ngày — nhưng có 0 external users!** Đây là textbook *"building in a vacuum / feature factory"*: tối ưu code & giao diện cho 0 người dùng thực. Rất dễ kiệt sức rồi bỏ rơi repo sau 3–6 tháng.

### B6. [TRUNG BÌNH] Scope Drift & Lỗi Hình ảnh Thương hiệu ngay trên README
- **Premature Localization**: Viết và duy trì gần **`8,021` dòng** trong `src/i18n/` cho **8 ngôn ngữ** trong khi app chưa có signing, chưa có Winget, chưa có recursive-backup guard! Mỗi feature mới bị nhân 8 lần chi phí sửa copy.
- **Screenshot trong `README.md` đang tự bắn vào chân mình**:
  1. Tiêu đề cửa sổ hiện **`v3.3.1`** dù repo là `v3.3.3`.
  2. Đường dẫn backup trong ảnh là **`C:\Users\Admin\OneDrive - NLU - ST\Documents\RustRestore Backu...`** — lộ dấu vết tổ chức cá nhân (`NLU - ST`), vừa **tự làm gương xấu** (lưu backup cài lại Win ngay trong ổ `C:` và trong OneDrive!).
  3. Mép dưới `docs/screenshots/auto-backup-dark.png` còn dính dòng chữ rác **`Exploring 48s >`** bị crop sót.

---

## 4. PHẪU THUẬT TECHNICAL (Chi tiết có `file:line`)

### P0 — CRITICAL (Có thể gây mất dữ liệu / đầy ổ / backup hỏng âm thầm)

#### T1. Recursive Self-Backup Bomb ngay cấu hình mặc định
- **Bằng chứng**:
  - `src/discovery.rs:268`: `resolve_default_backup_root()` mặc định trỏ vào `shell_folder("Personal", "Documents").join("RustRestore Backups")`.
  - `src/targets/catalog.rs:73`: target `documents` đặt **`default_on: true`**.
  - `src/runner.rs:394-404` và `src/fs_ops.rs:630-660`: **KHÔNG hề có check loại trừ `backup_dir` khi nó nằm bên trong thư mục nguồn** (`Documents`, `Desktop`, hoặc `CustomPath`). `normalize_backup_target_root` (`src/runner.rs:1873`) chỉ bước lên 1 cấp nếu thư mục đích đã có sẵn `backup_manifest.json`.
- **Hậu quả**: User mới tải app → giữ nguyên mặc định → bấm **Start Backup** → `Documents\RustRestore Backups\Backup_1` vừa được tạo liền bị `copy_path_with_options` copy lại vào chính `Backup_1\UserFolders\Documents\RustRestore Backups\Backup_1\...`. Backup lần 2 lại nuốt tiếp lần 1 → **phình ổ đĩa theo cấp số nhân** tới khi đầy cứng hoặc đụng giới hạn đường dẫn.
- **Fix bắt buộc**:
  1. Đổi default backup root sang ổ đĩa **khác** `%SystemDrive%` nếu có (VD `D:\RustRestore Backups`), hoặc nếu chỉ có `C:` thì đặt ngoài User Shell Folders (và bắt buộc hiện cảnh báo vàng/đỏ).
  2. Thêm canonical containment guard ở **cả** `fs_ops.rs` (skip nếu `entry_path == backup_root` hoặc là tiền tố/con của `backup_dir`) và `runner.rs` (pre-flight error hoặc tự exclude + log cảnh báo rõ).

#### T2. Không cảnh báo Same-Drive (`C:`) & Không cảnh báo đích là thư mục Cloud (OneDrive/Dropbox/GDrive)
- **Bằng chứng**: Tìm toàn bộ `src/` không có cảnh báo same-drive / `%SystemDrive%` (`src/discovery.rs:264-311`). `docs/screenshots/backup-dark.png` lưu thẳng vào `C:\Users\Admin\OneDrive - NLU - ST\Documents\...`.
- **Hậu quả**: (a) User format `C:` mất luôn backup; (b) Backup không mã hóa chứa `.ssh` & `Network\WiFi\AllPasswords.txt` tự động sync lên cloud công ty/trường học.

#### T3. OneDrive Files On-Demand bị BỎ QUA ÂM THẦM
- **Bằng chứng**: `src/fs_ops.rs:137-148` định nghĩa `is_reparse_point` chỉ check `(meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0` mà **không kiểm tra `WIN32_FIND_DATAW.dwReserved0` (reparse tag)**. Toàn bộ `probe_path`, `copy_path_with_options`, `dir_size_and_count`, `collect_snapshot_files` đều `continue`/`skip` khi gặp flag này.
- **Hậu quả**: Trên **Windows 11 mặc định**, `Desktop`, `Documents`, `Pictures` đều nằm trong OneDrive và gắn tag `IO_REPARSE_TAG_CLOUD*` (`0x9000xxxx`). App có thể **âm thầm bỏ sót cả nghìn file tài liệu của user** mà không báo lỗi đỏ!
- **Fix bắt buộc**: Đọc `dwReserved0` để phân biệt symlink/junction nguy hiểm (`IO_REPARSE_TAG_SYMLINK`, `IO_REPARSE_TAG_MOUNT_POINT`) với cloud files (`IO_REPARSE_TAG_CLOUD*` — cho phép backup file đã hydrate hoặc cảnh báo rõ file dehydrated cần download trước).

#### T4. Không có Single-Instance Mutex & Không có Backup Folder Lockfile
- **Bằng chứng**: Không tồn tại `CreateMutex`, `flock`, `try_lock`, hay lockfile nào trong `src/`.
- **Hậu quả**: Scheduled task `--auto-backup` chạy lúc `22:00` trùng lúc user đang mở GUI bấm backup/unlock/delete trên cùng `Backup_Latest` → race condition ghi đè nát manifest, `.inc_staging`, hoặc `snapshot.rrbak`.

#### T5. Không có VSS (Volume Shadow Copy)
- **Bằng chứng**: Không có hỗ trợ VSS trong toàn bộ repo.
- **Hậu quả**: File đang bị app giữ exclusive lock (SQLite DBs, browser profiles đang mở, game saves, app data) sẽ fail copy hoặc bị copy ở trạng thái không nhất quán (corrupt WAL/SHM). Dù có check `is_process_running`, đó chỉ là giải pháp tạm.

#### T6. Scoop / Chocolatey Restore có Bug chức năng thực tế
- **Bằng chứng**:
  - `src/win.rs:1889-1924` có parse `bucket` vào `AppPackage.extra`, **nhưng `src/targets/packages.rs:243` chỉ chạy `scoop install <id>` mà KHÔNG chạy `scoop bucket add <bucket>` trước**. Trên máy Windows mới cài, mọi app Scoop nằm ở `extras`, `nerd-fonts`, `versions`, `java`... đều **FAIL 100%**.
  - `src/targets/packages.rs:258`: `choco install <id> -y` không check `is_admin()` (Chocolatey cần Admin → fail hàng loạt nếu user chạy thường).
  - Bỏ qua hoàn toàn `version` và custom source flags dù đã parse ra.
  - `src/targets/packages.rs:70-134`: Export `winget`/`scoop`/`choco` nuốt lỗi im lặng (`if let Ok((ok, _, _, _))`), không log stderr khi tool fail; `has_winget()`/`has_scoop()`/`has_choco()` không nhận `CancelToken`.
  - Restore chạy tuần tự từng gói với timeout `300s`/gói → 1 gói treo = đơ queue 5 phút.

---

### P1 — SECURITY, CRYPTOGRAPHY & SUPPLY CHAIN

#### T7. Tự chế Custom Crypto Container (`RRBAK002` / `RRARC001`) có lỗ hổng thiết kế
- **Bằng chứng**: `src/crypto.rs:24-27`, `418-432`, `605-614`.
  1. **Header không được bind vào AAD**: `build_chunk_aad()` (`src/crypto.rs:418-432`) chỉ hash `chunk_index, is_final, compressed, plain_len, stored_len`. Header (`FILE_MAGIC`, `flags`, `iterations`, `salt`, `base_nonce`) **không nằm trong AAD**; thậm chí `let _flags = u32::from_le_bytes(u32_buf);` (`src/crypto.rs:607`) bị đọc xong **vứt đi không validate**. Kẻ tấn công sửa byte `flags` mà AES-GCM vẫn pass!
  2. **Thiếu minimum PBKDF2 iteration floor**: `if iterations == 0 || iterations > 5_000_000` (`src/crypto.rs:611`). Không có ngưỡng sàn chống downgrade nếu file header bị chế tạo (`iterations = 1`), và ngưỡng trần `5,000,000` đủ gây CPU DoS nhiều giây khi user mở archive lạ.
  3. **Compress-then-Encrypt (`MSZIP` per chunk)**: Chưa có framing tiêu chuẩn công nghiệp (không tool bên thứ 3 nào giải mã được `snapshot.rrbak` nếu dự án chết!).
  4. **Lợi ích bảo trì âm**: Hơn `1,521` dòng code crypto tự viết + `495` dòng `cng.rs` tự bọc SHA-256/Base64/zeroize thay vì dùng chuẩn đã được kiểm toán rộng rãi (`age` format hoặc `aes-gcm` + `argon2` + `zeroize` + `base64`).
- **Ghi nhận**: `src/crypto.rs:685-692` đã có check trailing bytes sau final chunk (tốt) và `derive_chunk_nonce` XOR với `chunk_index` an toàn chừng nào `base_nonce` random mỗi archive. Nhưng *rolling your own container format* vẫn là rủi ro bảo mật & bus-factor cực lớn (đặc biệt khi không có fuzz test!).

#### T8. Self-Updater: Bảo vệ chống CDN lỗi, KHÔNG chống Supply-Chain Compromise
- **Bằng chứng**: `src/updater.rs:1115-1145`.
  - Tải `SHA256SUMS.txt` từ **cùng một GitHub Release** với file `.zip`. Nếu tài khoản GitHub hoặc release token bị chiếm, attacker thay đồng thời cả `.zip` lẫn `SHA256SUMS.txt` → updater vẫn báo *"SHA-256 OK"* rồi chạy mã độc.
  - **Không có chữ ký số bất đối xứng**: không Authenticode check (`WinVerifyTrust`), không Ed25519 signature pin public key trong binary, không Sigstore/SLSA provenance.
  - **PowerShell `extract_zip_safe`** (`src/updater.rs:903-942`): thiếu giới hạn tổng dung lượng giải nén (zip bomb DoS) và regex chưa chặn NTFS Alternate Data Streams (`foo.exe:stream`).
  - **PowerShell `apply_update.ps1`** (`src/updater.rs:1013-1100`): chạy `-ExecutionPolicy Bypass` từ `%TEMP%` (AV/EDR red flag), dòng `1072` xóa luôn log sau khi `Start-Process`, dòng `1061` thoát im lặng không báo UI nếu copy fail, dòng `1043` không bọc `try/catch` quanh backup EXE cũ.
  - Tự parse tay HTTP redirects (`src/updater.rs:505-643`), URL (`parse_https_url`), SemVer (`SemVer::parse`), PE header (`verify_pe_header`) → gần `1,481` dòng code dễ sinh edge-case.

#### T9. Security Hygiene lẻ nhưng đáng chém
- `src/targets/system.rs:800`: Luôn ghi file `AllPasswords.txt` chứa plaintext WiFi keys ra đĩa kể cả khi path native WLAN API tồn tại, làm tăng diện tích lộ secret nếu user quên mã hóa.
- `src/targets/catalog.rs:195`: Coc Coc kiểm tra `process_exe: "browser.exe"` — tên cực chung, sẽ báo nhầm với bất kỳ app nào khác tên `browser.exe`.
- `src/targets/packages.rs` & `src/targets/dev.rs:259`: Vẫn gọi `cmd /c` cho `scoop`, `choco`, `code`, `cursor`. Tuy `validate_safe_cli_id` đã lọc khá gắt, đây vẫn là pattern xấu nên thay bằng resolve đường dẫn tuyệt đối trực tiếp.
- `src/main.rs:94`: Khối `unsafe` gọi `MessageBoxW` thiếu comment `// SAFETY:`.

---

### P1/P2 — ARCHITECTURE, BLOAT & DEPENDENCY PARADOX

#### T10. Nghịch lý Dependency ("790 Crates nhưng Tự Viết Mọi Thứ")
- `Cargo.lock` chứa **790 packages** — nặng tương đương một app Electron/Tauri lớn ở tầng supply-chain/compile time — chủ yếu do `gpui-kit = "1.0.0"` kéo theo **`gpui = "0.3.0"` (`gpui-pre`, pre-release ecosystem của Zed)** cùng toàn bộ D3D11/DirectWrite/AccessKit/SVG stack.
- Trong khi đó, repo lại cố từ chối các crate nhỏ, nhẹ, đã được audit cực kỹ (`zip`, `base64`, `zeroize`, `semver`, `url`, `sha2`) và tự viết hàng trăm dòng parser/wrapper thủ công bằng `unsafe` hoặc spawn PowerShell!
- **Rủi ro dài hạn**: `gpui-pre` / `gpui-kit` không ổn định bằng Win32/egui/iced/slint — chỉ cần 1 bản breaking update từ upstream là phải rewrite lại `8,800` dòng `src/ui/` lần nữa.

#### T11. God Files & Code Bloat (`37,945` dòng cho một backup tool)
| File | Dòng | Vấn đề |
| :--- | ---: | :--- |
| `src/i18n/translations.rs` | `3,586` | Hardcoded match table khổng lồ cho 8 ngôn ngữ — khó review, không dùng `.ftl`/JSON/TOML. |
| `src/runner.rs` | `2,670` | Trộn worker events, Win32 `PostMessageW`, fingerprint, dry-run, verify, sync backup/restore, encryption orchestration. |
| `src/ui/actions.rs` | `2,444` | Nhồi toàn bộ handlers của cả 3 tab + updater + modals + settings + worker dispatch vào 1 file. |
| `src/win.rs` | `2,431` | "Kitchen sink" 90 functions (validation, Win32 registry, fonts, WLAN, package parsers, path remapping, process kill). |
| `src/ui/views.rs` | `2,165` | Render tree khổng lồ, khó tái sử dụng component. |
| `src/i18n/formatters.rs` | `1,963` | 8 ngôn ngữ × hàng chục hàm format lặp pattern. |
| `src/cli.rs` | `1,567` | Tự parse CLI args tay thay vì `clap` / `lexopt`. |
| `src/ui/tree.rs` | `1,546` | Tree state + selection logic quá nặng. |
| `src/crypto.rs` | `1,521` | Custom crypto container. |
| `src/updater.rs` | `1,480` | Tự viết HTTP client + SemVer + PowerShell unzipper/swapper. |
| `src/discovery.rs` | `1,393` | Quét snapshot + compare + edit manifest + default root. |
| `src/fs_ops.rs` | `1,371` | Copy + mirror + probe + smart trace classifier. |
| `src/ui/modals.rs` | `1,285` | Toàn bộ dialogs tập trung 1 file. |

#### T12. Nợ di trú Win32 còn sót lại sau v3.3.0 GPUI rewrite
1. **Dead `WM_APP_WORKER` / `PostMessageW` wakeup**: `src/runner.rs:46,187-194` và `src/updater.rs:27,190-198` vẫn gọi `PostMessageW(hwnd_raw, WM_APP_WORKER, 0, 0)` khắp hơn 15 chỗ dù UI đã chuyển sang GPUI!
2. **Thread `worker-relay` thừa thãi** (`src/ui/mod.rs:55-66`): Tốn 1 OS thread chỉ để đọc `std::sync::mpsc::Receiver` rồi đẩy vào `async_channel::Sender::send_blocking` (trong khi `async_channel::Sender` vốn đã `Send + Sync` và hỗ trợ `send_blocking` trực tiếp!).
3. **Duplicate structs**: `SavedAppData` (`src/schedule.rs:52`) trùng y hệt `SavedAppDataPref` (`src/i18n/prefs.rs:11`).
4. **Chưa sạch chuỗi tiếng Anh hardcode** (đi ngược cam kết `v3.3.3`!):
   - `src/ui/views.rs:73-83`: `log_line_color` vẫn match substring `"ERROR"`, `"FAILED"`, `"WARN"`, `"Skipped"`, `"Complete"`, `"SUCCESS"` → log ngôn ngữ khác mất màu ngữ nghĩa!
   - `src/runner.rs:438`: `on_log("[OK] Source fingerprint unchanged — existing encrypted snapshot kept intact.");`
   - `src/targets/catalog.rs:31-250`: Giữ song song string `display` & `restore_note` tiếng Anh bên cạnh `src/i18n/items.rs`.

---

### P2 — PERFORMANCE, RELIABILITY & UX

#### T13. "Incremental Sync (Fast)" là QUẢNG CÁO SAI khi bật Encryption
- **Bằng chứng**: `src/runner.rs:419-457`.
- Khi bật cả **Incremental** lẫn **Password (AES-256)**, mỗi khi **1 file duy nhất 1 KB thay đổi** trong snapshot `20 GB`, app sẽ:
  1. Giải mã **toàn bộ 20 GB** `snapshot.rrbak` ra `.inc_staging` (cần thêm `20 GB` đĩa trống!).
  2. Chạy copy incremental vào `.inc_staging`.
  3. Nén & mã hóa lại **toàn bộ 20 GB** sang `snapshot.rrbak.tmp`.
- Chẳng có content-addressed chunks, không dedup, thậm chí không mã hóa theo từng file để tái sử dụng ciphertext cũ. **Bật mã hóa = mất luôn ý nghĩa incremental nhanh.**

#### T14. Startup UI Thread Blocking & Mất Debounce Search
- `src/ui/mod.rs:230-249`: `RustRestoreApp::new()` gọi `probe_path(&p, CACHE_DIR_EXCLUDES, 256)` đồng bộ trên **UI thread** cho mọi `saved_custom_paths`. Nếu có 1 path nằm trên ổ HDD đang ngủ / USB chậm / network share đứt, app **treo cứng trước cả khi vẽ frame 1**.
- `src/ui/mod.rs:138-159`: `InputEvent::Change` rebuild cả tree ngay lập tức trên từng phím gõ (mất debounce `120ms` từng có ở bản Win32 `v3.2.0`).

#### T15. Spam `powershell.exe` (Cold-start 0.5–1.5s mỗi lần)
- Gọi `powershell.exe` ở: query Scheduled Task (`src/schedule.rs:308`), unzip update (`src/updater.rs:909`), export installed apps (`src/targets/packages.rs:47`), export Store apps (`src/targets/packages.rs:290`), network ref (`src/targets/system.rs:893`), activation (`src/targets/system.rs:905`).
- Trong khi đó Rust hoàn toàn đọc trực tiếp được Uninstall Registry bằng `win.rs`, unzip bằng crate `zip`, query task bằng COM `ITaskService` hoặc `schtasks /FO CSV` trực tiếp!

#### T16. Auto-Backup Portable Path Fragile & Low-Disk Check Ngây thơ
- `src/schedule.rs:202-206`: Task Scheduler hardcode đường dẫn tuyệt đối của `exe_path` và `config_path`. Portable app đặt trên USB đổi drive letter hoặc user di dời thư mục → schedule hỏng im lặng. Chỉ đặt `/RL HIGHEST` nếu lúc save đang là Admin (`src/schedule.rs:216`).
- `src/runner.rs:396-404`: Chỉ chặn khi dung lượng trống `< 16 MB`! Một backup `5 GB` chạy trên ổ còn `50 MB` vẫn phi thẳng vào tường rồi chết giữa đường để lại `.backup_in_progress`.

#### T17. Không nhất quán Browser Backup & Thiếu Pre-Restore Safety
- **Bất nhất**: `opera` (`src/targets/catalog.rs:213-234`) dùng `FolderPairs` nên copy **cả thư mục** (dính cả `Login Data`/Cookies/History/Sessions/cache lạ), trong khi Chrome/Brave/Edge/Vivaldi dùng `ChromiumBrowser` (`src/targets/browsers.rs:21-32`) chỉ whitelist **10 mục** (thiếu `Sessions`/tabs đang mở, `History`, `Local Storage`, `IndexedDB`, và `detect_chromium_profiles` bỏ qua custom/Guest profiles).
- **Pre-restore chưa đủ**: `src/targets/browsers.rs:201-208` chỉ backup trước `Bookmarks` & `Preferences` khi restore — **ghi đè thẳng không backup** `Extensions`, `Local Extension Settings`, `Secure Preferences`, `Web Data`, `Favicons`, `Local State`.

#### T18. Phê bình UI/UX trực tiếp từ Screenshot (`docs/screenshots/`)
1. **`auto-backup-dark.png` — Mâu thuẫn nghiêm trọng ngay trên 1 màn hình**:
   - Card 1 có toggle `Incremental Sync (Fast — Updates latest)` = **OFF**.
   - Card 2 ngay bên dưới lại có dropdown `Auto Mode:` = **`Incremental Sync (Recommended)`**.
   - Tiêu đề Card 1 lặp nguyên văn nhãn toggle đầu tiên (`Incremental Sync (Fast — Updates latest)`).
   - Chuỗi `"Auto-Backup targets: 20 built-in, 0 AppData, 0 custom (live from Backup tab)"` lặp **2 lần** (góc phải Card 1 và thanh footer).
2. **`backup-dark.png` — Lãng phí không gian & giấu tính năng quan trọng**:
   - Cột `Details` spam `"copy back"` / `"copy back (close browser first)"` chiếm ~25% bề ngang vô ích.
   - Ô `Backup Folder` bị cắt chữ (`...RustRestore Backu ×`) ngay ở kích thước chuẩn `1136px`.
   - Cột `Status` của Brave/CocCoc/Zen chỉ ghi `"found"`, không có dung lượng/số file (user không biết profile nặng 5 MB hay 20 GB).
   - Nút `Expand / Collapse All` chiếm đất quý trên toolbar, trong khi **`Preview...` (Dry Run)** bị đẩy xuống góc dưới trái cạnh progress bar.
   - Nhãn `Installed Apps List (CSV + TXT + Winget)` lỗi thời, không ghi Scoop/Chocolatey.

#### T19. Testing, CI/CD & Observability Gaps
- Có `159` `#[test]` functions và Windows CI chạy sạch (`ci.yml`), nhưng:
  - **Không có** `cargo-audit` / `cargo-deny` / Dependabot / CodeQL (dù `Cargo.lock` có `790` crates!).
  - **Không có** fuzzing (`cargo-fuzz`) cho parser binary `src/crypto.rs`, `src/win.rs` path validators, `parse_netsh_profiles_output`, `parse_scheduled_task_csv`.
  - **Không có** code coverage tracking.
  - **Không có** `std::panic::set_hook` hay crash log / diagnostic bundle (`src/main.rs`) — nếu release binary (`panic = "abort"`) crash ở GPUI trên máy user, user chỉ thấy cửa sổ biến mất hoàn toàn!

---

## 5. KẾ HOẠCH HÀNH ĐỘNG (Remediation Roadmap)

### Sprint 0 — Cấp cứu P0 (1 tuần | Chặn mất dữ liệu & mất uy tín)
- [x] **P0-1 (`src/discovery.rs`, `src/runner.rs`, `src/ui/actions.rs`)**: Đã đổi `resolve_default_backup_root()` ưu tiên ổ đĩa dữ liệu khác `%SystemDrive%` (`D:\`..`Z:\`) không nằm trong cloud/Documents, thêm `is_same_drive_as_os` & `is_cloud_synced_path`, và cảnh báo rõ trên log/GUI. *(Chờ verify runtime Windows CI)*
- [x] **P0-2 (`src/fs_ops.rs`, `src/runner.rs`)**: Đã thêm `is_same_or_inside`, `copy_path_with_options_excluding_root`, `probe_path_excluding_root`, `check_self_backup_guard`, và `builtin_subkeys_with_self_excludes` (kể cả sibling snapshots trong `Documents\RustRestore Backups\`) kèm unit tests. *(Chờ verify runtime Windows CI)*
- [x] **P0-3 (`src/fs_ops.rs`)**: Đã thêm `ReparseKind` / `classify_reparse_tag` / `read_reparse_tag_win` đọc `WIN32_FIND_DATAW.dwReserved0` + `RECALL_ON_OPEN`/`RECALL_ON_DATA_ACCESS` (cho phép backup file OneDrive đã hydrate, bỏ qua có cảnh báo file dehydrated). *(Chờ verify runtime Windows 11)*
- [x] **P0-4 (`src/main.rs`, `src/runner.rs`, `src/crypto.rs`)**: Đã thêm GUI-only named mutex `Local\RustRestoreGuiSingleInstance` và RAII `BackupLockGuard` (`.rr.lock`, stale recovery 24h, wired vào backup/restore/crypto/delete, đã thêm `.rr.lock` vào `SKIP_TOP_FILES`). *(Chờ verify runtime Windows CI)*
- [x] **P0-5 (`src/targets/packages.rs`, `src/targets/tests.rs`)**: Đã thêm `unique_scoop_buckets` + `scoop bucket add` trước khi install, preflight `is_admin()` cho Chocolatey, kiểm tra `cancel`, và ngừng nuốt lỗi khi export `winget`/`scoop`/`choco`. *(Chờ verify runtime Windows CI)*
- [x] **P0-6 (`src/runner.rs`)**: Đã thay hằng số `16 MB` bằng `required_backup_free_bytes` (`>= 64 MB` floor, `1.05x` plaintext / `2.0x` encrypted) + `estimate_selection_bytes`. *(Chờ verify runtime Windows CI)*
- [~] **P0-7 (`docs/screenshots/`, `README.md`)**: Đã cập nhật cảnh báo an toàn & roadmap trong `README.md`; **chưa chụp lại** 4 screenshot `v3.4+` vì máy hiện tại là Linux (cần chụp lại trên Windows 11 thật theo `docs/DISTRIBUTION.md`).

### Sprint 1 — Trust, Distribution & Hardening (2–3 tuần)
- [x] **P1-1 (Release Pipeline)**: Bỏ qua **paid Authenticode cert** (chốt mô hình 100% free open-source trên GitHub); tài liệu hóa free GitHub-native trust (`SHA256SUMS.txt`, free **Ed25519 signing**, optional **SignPath OSS** miễn phí) tại `docs/DISTRIBUTION.md`.
- [~] **P1-2 (`src/updater.rs`, `release.yml`)**: Đã ghi chú rõ lỗ hổng supply-chain cùng nguồn `SHA256SUMS.txt` và quy trình ký offline Ed25519 tại `docs/DISTRIBUTION.md` *(cần chủ repo tự sinh private key offline — agent không bao giờ sinh/giữ private key phát hành)*.
- [~] **P1-3 (`src/updater.rs`, `Cargo.toml`)**: Đã siết `build_extract_zip_script` (chặn `:`, ADS, UNC, overflow-safe `MAX_ZIP_ENTRIES=200`, `MAX_EXTRACTED_BYTES=256 MiB`, streaming cap) và `build_apply_update_script` (`try/catch`, giữ log lỗi, `Write-UpdateError`). *(Chưa thay bằng crate `zip` vì tránh thêm dep ngoài)*
- [x] **P1-4 (Distribution — GitHub-only)**: Đã **gỡ bỏ hoàn toàn `packaging/winget/`** (và Azure Trusted Signing / Microsoft Store / Chocolatey khỏi `docs/DISTRIBUTION.md` & `README.md`) theo quyết định **100% Free Open-Source trên GitHub**; giữ lại draft optional `packaging/scoop/rust-restore.json` (git-based, free). *(Chủ repo điền `<SHA256_OF_ZIP>` khi tag release mới)*
- [x] **P1-5 (`src/crypto.rs`)**: Đã viết `RRBAK003` bind full 44-byte header vào AAD (`build_chunk_aad_v3`, 62 bytes), giữ đọc tương thích `RRBAK002`, strict `flags == 1`, `MIN_PBKDF2_ITERATIONS=100_000..=MAX_PBKDF2_ITERATIONS=2_000_000` kèm negative unit tests. *(Đánh giá `age` ở `v4.0`)*
- [x] **P1-6 (`src/targets/*`, `src/win/`, `src/i18n/items.rs`)**: Đã tăng pre-restore safety backup cho browser (`Local State`, `Bookmarks.bak`, `Secure Preferences`, `Web Data`, `Favicons`), thêm cảnh báo plaintext WiFi & chặn ghi `AllPasswords.txt` rỗng, chặn `opera` copy nhầm DPAPI `Login Data` / `Cookies` / `-journal`, cập nhật ghi chú `opera` cả 8 ngôn ngữ, và sửa `coccoc` `browser.exe` false-positive bằng `QueryFullProcessImageNameW`. *(Tùy chọn `Sessions`/`History` để lại backlog `v4.x`)*

### Sprint 2 — Dọn nợ Kỹ thuật, Dependency & UX (2–4 tuần)
- [x] **P2-1 (Xóa Dead Code Win32)**: Đã xóa sạch `WM_APP_WORKER`, `post_worker_wakeup`, `post_wakeup`, `hwnd_raw`, `PostMessageW`, `WM_APP`, `std::sync::mpsc`, và thread `worker-relay` (`src/runner.rs`, `src/updater.rs`, `src/ui/{mod,state,actions,tree,profiles}.rs`); truyền thẳng `async_channel::Sender<WorkerEvent>`. `src/runner.rs` còn **0 `unsafe`** và **0 `windows_sys` imports**.
- [x] **P2-2 (Dọn Duplication & i18n Leaks)**: Đã sửa `log_line_color` ưu tiên prefix tag, rút gọn log fingerprint, **hợp nhất `SavedAppData` = `SavedAppDataPref`**, và **cập nhật `src/i18n/items.rs` cả 8 ngôn ngữ (`Winget / Scoop / Choco` + `opera` logins/cookies excluded)**.
- [~] **P2-3 (Startup & UI Perf)**: Đã đẩy `probe_path` của `saved_custom_paths` khỏi UI thread lúc startup (`custom-probe` + `async_channel`). *(Search debounce `120ms` để lại khi có Windows dev machine kiểm chứng API `gpui` timer)*
- [x] **P2-4 (Tách God Files & Dọn PowerShell)**: Đã cài `std::panic::set_hook` ghi `%LOCALAPPDATA%\RustRestore\crash.log`, thêm `// SAFETY:` cho `MessageBoxW`, **thay PowerShell Uninstall registry export bằng Win32 Registry API native**, lập roadmap `docs/ARCHITECTURE_SPLIT.md`, tách `src/win.rs` → `src/win/{mod,path,registry,process,packages,wifi}.rs`, tách `src/runner.rs` (3,232L) → `src/runner/{mod,lock,preflight,backup,restore,verify,workers,tests}.rs` (giữ **0 `unsafe` / 0 `windows_sys`**), tách `src/ui/actions.rs` (2,559L) → `src/ui/actions/{mod,backup,restore,auto_backup,updater,dialogs}.rs` và `src/ui/views.rs` (2,247L) → `src/ui/views/{mod,backup,restore,auto_backup}.rs` (mỗi file ≤ 910 dòng), đồng thời sửa `running_restore_processes` không còn false-positive `browser.exe` với Coc Coc.
- [~] **P2-5 (CI Security & Fuzzing)**: Đã thêm `.github/dependabot.yml`, `deny.toml` (clean, 0 warnings), strict job `security-audit`, bump `serde_json` `1.0.154 -> 1.0.157` vá 3 RUSTSEC (`0649`, `0650`, `0659`), **tách `src/lib.rs` (giữ `src/main.rs` mỏng), mở `pub mod targets::system` (`parse_fonts_reg_entries`, `parse_netsh_profiles_output`), và tạo standalone `fuzz/` crate gồm 3 targets** (`fuzz_crypto_reader`, `fuzz_win_path_validators`, `fuzz_cli_parsers`). *(Chờ chạy `cargo +nightly fuzz` trên máy Windows/nightly thật)*
- [x] **P2-6 (Sửa UX Backup & Auto-Backup)**: Đã gỡ mâu thuẫn 2 control Incremental và tag trùng trên tab Auto-Backup, đồng bộ `amode_idx`/`incremental`/`mirror`, mở rộng ô `Backup Folder`, **dời `Preview...` (Dry Run) lên Backup toolbar**, **dọn nhiễu `"copy back"` (`format_backup_details`)**, **hiện dung lượng/số file thật cho Chromium/Gecko profiles**, và cập nhật nhãn `apps_list` cả 8 ngôn ngữ.
- [x] **P2-7 (Vấn đề `gpui-pre`)**: Đã **pin chính xác `gpui-kit = "=1.0.0"`** trong `Cargo.toml`, thêm quy tắc `ignore` cho `gpui*` minor/major trong `.github/dependabot.yml`, và lập chiến lược cô lập UI-adapter trong `docs/ARCHITECTURE_SPLIT.md`.

### Sprint 3 — Tạo Moat, Chiến lược Sản phẩm & Kiếm tiền (4–8 tuần)
- [~] **P3-1 (Killer UX — Pre-Format Readiness Checklist MVP)**: Đã xây module pure Rust `src/readiness.rs` (4/4 unit tests + `clippy-driver -D warnings` pass) + nút `ShieldCheck` ngay trên TitleBar (`src/ui/views.rs`, `src/ui/actions.rs`) kiểm tra đủ 7 hạng mục trước khi format Win. *(Bản 5-step interactive wizard đầy đủ để dành `v4.0`)*
- [ ] **P3-2 (Incremental Backup Thật — Epic `v4.0`)**: Tách sang per-file encrypted blobs hoặc content-defined chunking (kiểu Restic/Kopia) để thay đổi `1 KB` chỉ ghi lại `1 KB`, bỏ giới hạn 2× temp space. *(Thay đổi định dạng snapshot lớn — cần thiết kế riêng trước khi code)*
- [ ] **P3-3 (3-2-1 Offsite Backend — Epic `v4.0`)**: Tích hợp native S3-compatible / Cloudflare R2 / WebDAV / SFTP hoặc optional `rclone` adapter.
- [ ] **P3-4 (Optional VSS khi chạy Admin — Epic `v4.0`)**: Chụp snapshot sạch các file đang bị lock (cần test trực tiếp trên Windows 11 thật với Volume Shadow Copy COM API).
- [x] **P3-5 (Chốt Business Model rõ ràng) — ĐÃ CHỐT Phương án A**: **100% Free Open-Source trên GitHub** — KHÔNG SaaS trả phí, KHÔNG big tech stores (Microsoft Store/paid stores), KHÔNG paid certs. Tập trung làm **Portable Windows Reinstall Tool for Developers**: phát hành qua GitHub Releases + `SHA256SUMS.txt` + free Ed25519 signing + optional community Scoop bucket, từng bước gọn hóa codebase theo `docs/ARCHITECTURE_SPLIT.md`.

---

## 6. Gate kiểm tra bắt buộc trước khi release `v3.4.0`

- [~] Backup mặc định lần đầu trên Windows 11 sạch (có bật OneDrive) **KHÔNG** ghi vào `C:\...\Documents`, **KHÔNG** tự backup đệ quy, và **cảnh báo rõ** mọi file OneDrive dehydrated bị bỏ qua *(code done & unit-tested; chờ smoke test trên Windows 11 thật)*.
- [~] Mở đồng thời 2 instance (hoặc GUI + `--auto-backup`) lên cùng 1 `backup_root` → instance thứ 2 từ chối sạch bằng lock error rõ ràng *(code done; Windows CI unit tests PASS)*.
- [~] Test thực tế restore Scoop package từ bucket `extras` trên máy sạch → tự add bucket & cài thành công *(code done; chờ smoke test trên Windows)*.
- [x] `cargo deny check`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` đều xanh trên CI *(Wave 6 run `53286911475`, commit `f1f3329`: Windows `189/189` tests, `fmt`, `clippy -D warnings`, binary `13,514,752 bytes`; strict Linux `cargo-deny` `40s` zero warnings)*.
- [ ] Release có chữ ký số miễn phí (Ed25519 offline key do chủ repo sinh; optional SignPath OSS sau này) và đã test kịch bản fail-closed khi `SHA256SUMS.txt` + `.zip` cùng bị sửa giả mạo.
- [x] `src/crypto.rs` bind header vào AAD (`RRBAK003`) và reject `iterations < 100_000` (Windows CI unit tests PASS).
- [x] Đã xóa sạch dead `WM_APP_WORKER`/`PostMessageW` và `worker-relay` thread.
- [~] Tab Auto-Backup không còn 2 control Incremental mâu thuẫn *(code done)*; screenshot README cần cập nhật lại trên Windows 11 đúng phiên bản, sạch PII và sạch artifact crop.
- [x] Chốt định vị sản phẩm: **Phương án A — 100% Free Open-Source trên GitHub** (đã gỡ `packaging/winget/`, không big tech stores, không paid SaaS/certs) và **dừng mở rộng ngôn ngữ/target mới**.
