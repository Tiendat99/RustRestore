//! Self-updater client for GitHub Releases (`Tiendat99/RustRestore`).
//!
//! # Security & Supply-Chain Trust Gap
//! Releases are currently verified against `SHA256SUMS.txt` fetched over HTTPS from the **same**
//! GitHub Release origin as the downloaded asset. That protects against CDN corruption, accidental
//! truncation, and download tampering in transit, but does **not** protect against compromise of
//! the GitHub account or release token (an attacker could replace both the archive/EXE and
//! `SHA256SUMS.txt`).
//!
//! Asymmetric signature verification (pinned Ed25519 release signature verification and/or
//! Authenticode `WinVerifyTrust` checking) is planned for the next milestone once official signing
//! keys/certificates are provisioned. Do not hardcode placeholder public keys here.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::env;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpQueryOption, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_URL, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

pub use crate::cng::sha256_file;
use crate::i18n::{fmt_update_applying_log, tr, Lang, K};
use crate::runner::{WorkerEvent, WM_APP_WORKER};
use crate::win::{
    from_wide_buf, hidden_cmd, powershell_exe_path, ps_quote, run_ps_with_timeout, to_wide,
    unique_temp_path, validate_single_segment_name, CancelToken,
};

pub const GITHUB_OWNER: &str = "Tiendat99";
pub const GITHUB_REPO: &str = "RustRestore";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_API_BYTES: usize = 2 * 1024 * 1024;
const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 200;
const MAX_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024;
const NOTES_PREVIEW_MAX_CHARS: usize = 420;
const NOTES_PREVIEW_MAX_LINES: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        if trimmed.is_empty() {
            return None;
        }
        let core_and_pre = trimmed.split('+').next().unwrap_or("");
        let (ver_part, pre) = match core_and_pre.split_once('-') {
            Some((v, p)) if !p.is_empty() => (v, Some(p.to_string())),
            Some((_, _)) => return None,
            None => (core_and_pre, None),
        };
        let parts: Vec<&str> = ver_part.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        let major = parts[0].parse::<u64>().ok()?;
        let minor = parts.get(1).copied().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.get(2).copied().unwrap_or("0").parse::<u64>().ok()?;
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    for (pa, pb) in a.split('.').zip(b.split('.')) {
        let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => pa.cmp(pb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.split('.').count().cmp(&b.split('.').count())
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => cmp_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone)]
pub struct UpdateCheckInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_name: String,
    pub published_date: String,
    pub notes_preview: String,
    pub has_update: bool,
    pub release: GitHubRelease,
}

#[derive(Debug, Clone)]
pub enum CheckOutcome {
    NoReleasesYet,
    Ready(Box<UpdateCheckInfo>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PackageKind {
    PortableZip,
    StandaloneExe,
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct StagingCleanupGuard {
    path: Option<PathBuf>,
}

impl StagingCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) -> Option<PathBuf> {
        self.path.take()
    }
}

impl Drop for StagingCleanupGuard {
    fn drop(&mut self) {
        if let Some(p) = &self.path {
            let _ = fs::remove_dir_all(p);
        }
    }
}

fn post_wakeup(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    // SAFETY: `hwnd_raw` is the main window handle; `PostMessageW` is thread-safe.
    unsafe {
        PostMessageW(hwnd_raw as _, WM_APP_WORKER, 0, 0);
    }
}

pub fn parse_https_url(url: &str) -> Result<(String, u16, String)> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .context("Only HTTPS URLs are permitted")?;
    if rest.is_empty() || rest.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("Invalid HTTPS URL");
    }
    let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
        Some(idx) => {
            let (auth, tail) = rest.split_at(idx);
            let path = if tail.starts_with('/') {
                tail.split('#').next().unwrap_or("/").to_string()
            } else if tail.starts_with('?') {
                format!("/{}", tail.split('#').next().unwrap_or(""))
            } else {
                "/".to_string()
            };
            (auth, path.to_string())
        }
        None => (rest, "/".to_string()),
    };
    let (host, port) = authority_host_port(authority)?;
    Ok((host, port, path_and_query))
}

fn authority_host_port(authority: &str) -> Result<(String, u16)> {
    if authority.is_empty() || authority.contains('@') {
        bail!("Invalid URL authority");
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            let port_num = p.parse::<u16>().context("Invalid URL port")?;
            if port_num == 0 {
                bail!("Invalid port 0");
            }
            (h.to_string(), port_num)
        }
        _ => (authority.to_string(), 443u16),
    };
    if host.is_empty() {
        bail!("Missing URL host");
    }
    Ok((host, port))
}

fn resolve_redirect_url(current_url: &str, location: &str) -> Result<String> {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Ok(loc.to_string());
    }
    let (host, port, _) = parse_https_url(current_url)?;
    let origin = if port == 443 {
        format!("https://{host}")
    } else {
        format!("https://{host}:{port}")
    };
    if loc.starts_with('/') {
        Ok(format!("{origin}{loc}"))
    } else {
        Ok(format!("{origin}/{loc}"))
    }
}

pub fn is_allowed_github_url(url: &str) -> bool {
    let Ok((host, port, _)) = parse_https_url(url) else {
        return false;
    };
    if port != 443 {
        return false;
    }
    let h = host.to_ascii_lowercase();
    matches!(
        h.as_str(),
        "github.com"
            | "api.github.com"
            | "codeload.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

pub fn format_notes_preview(body: Option<&str>) -> String {
    let Some(raw) = body else {
        return String::new();
    };
    let mut lines = Vec::new();
    let mut total_chars = 0usize;
    let mut truncated = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if lines.len() >= NOTES_PREVIEW_MAX_LINES {
            truncated = true;
            break;
        }
        let remaining = NOTES_PREVIEW_MAX_CHARS.saturating_sub(total_chars);
        if remaining == 0 {
            truncated = true;
            break;
        }
        let clean = trimmed
            .trim_start_matches('#')
            .trim()
            .replace(['\r', '\0'], "");
        if clean.is_empty() {
            continue;
        }
        let take: String = clean.chars().take(remaining).collect();
        if take.chars().count() < clean.chars().count() {
            lines.push(format!("{take}..."));
            truncated = true;
            break;
        }
        total_chars += take.chars().count() + 1;
        lines.push(take);
    }

    if truncated && !lines.last().is_some_and(|l| l.ends_with("...")) {
        lines.push("...".to_string());
    }
    lines.join("\n")
}

pub fn parse_sha256sums(content: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let cleaned = content.trim_start_matches('\u{FEFF}');
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((hash_part, name_part)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let hash = hash_part.trim().to_ascii_lowercase();
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let name = name_part
            .trim()
            .trim_start_matches('*')
            .trim_start_matches("./")
            .trim_start_matches(".\\")
            .to_ascii_lowercase();
        if !name.is_empty() {
            if let Some(base) = name.rsplit(['/', '\\']).next() {
                if base != name {
                    out.entry(base.to_string()).or_insert_with(|| hash.clone());
                }
            }
            out.insert(name, hash);
        }
    }
    out
}

fn select_release_assets(
    release: &GitHubRelease,
) -> Result<(&GitHubAsset, PackageKind, Option<&GitHubAsset>)> {
    let sums = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    let preferred_zip = release
        .assets
        .iter()
        .filter(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        .max_by_key(|a| {
            let lower = a.name.to_ascii_lowercase();
            let mut score: i16 = 0;
            if lower.contains("portable") {
                score += 4;
            }
            if lower.contains("win64") || lower.contains("x64") || lower.contains("x86_64") {
                score += 4;
            }
            if lower.contains("arm64") || lower.contains("aarch64") || lower.contains("win32") {
                score -= 8;
            }
            if lower.contains("rust-restore") {
                score += 1;
            }
            score
        });

    if let Some(zip_asset) = preferred_zip {
        return Ok((zip_asset, PackageKind::PortableZip, sums));
    }

    if let Some(exe_asset) = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
    {
        return Ok((exe_asset, PackageKind::StandaloneExe, sums));
    }

    bail!(
        "Release '{}' does not contain a portable ZIP or EXE asset",
        release.tag_name
    )
}

pub fn is_newer_version(current: &str, remote: &str) -> Result<bool> {
    let cur =
        SemVer::parse(current).with_context(|| format!("Invalid current version '{current}'"))?;
    let rem =
        SemVer::parse(remote).with_context(|| format!("Invalid remote release tag '{remote}'"))?;
    Ok(rem > cur)
}

pub fn verify_pe_header(exe_path: &Path) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = File::open(exe_path)
        .with_context(|| format!("Failed to read executable {}", exe_path.display()))?;
    let file_len = f.metadata()?.len();
    if file_len < 0x40 {
        bail!("Downloaded file is not a valid Windows executable (missing MZ header)");
    }
    let mut dos = [0u8; 0x40];
    f.read_exact(&mut dos)?;
    if dos[0] != b'M' || dos[1] != b'Z' {
        bail!("Downloaded file is not a valid Windows executable (missing MZ header)");
    }
    let pe_off = u32::from_le_bytes([dos[0x3C], dos[0x3D], dos[0x3E], dos[0x3F]]) as u64;
    let Some(pe_end) = pe_off.checked_add(4) else {
        bail!("Downloaded file has an invalid PE offset");
    };
    if pe_off == 0 || pe_end > file_len {
        bail!("Downloaded file has an invalid PE signature");
    }
    f.seek(SeekFrom::Start(pe_off))?;
    let mut sig = [0u8; 4];
    f.read_exact(&mut sig)?;
    if &sig != b"PE\0\0" {
        bail!("Downloaded file has an invalid PE signature");
    }
    Ok(())
}

fn query_final_winhttp_url(req: *mut c_void) -> Option<String> {
    let mut bytes_len: u32 = 0;
    // SAFETY: Queries required buffer size for `WINHTTP_OPTION_URL`.
    unsafe {
        WinHttpQueryOption(
            req,
            WINHTTP_OPTION_URL,
            std::ptr::null_mut(),
            &mut bytes_len,
        );
    }
    if !(2..=32 * 1024).contains(&bytes_len) {
        return None;
    }
    let mut buf = vec![0u16; (bytes_len as usize).div_ceil(2) + 1];
    let mut cap = (buf.len() * 2) as u32;
    // SAFETY: `buf` is sized to `cap` bytes for `WinHttpQueryOption(WINHTTP_OPTION_URL)`.
    let ok =
        unsafe { WinHttpQueryOption(req, WINHTTP_OPTION_URL, buf.as_mut_ptr().cast(), &mut cap) };
    if ok == 0 {
        return None;
    }
    Some(from_wide_buf(&buf))
}

fn query_redirect_location(req: *mut c_void) -> Option<String> {
    let mut bytes_len: u32 = 0;
    // SAFETY: Queries required byte size for the `Location` response header.
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_LOCATION,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut bytes_len,
            std::ptr::null_mut(),
        );
    }
    if bytes_len == 0 || bytes_len > 32 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (bytes_len as usize / 2) + 2];
    let mut actual_len = (buf.len() * 2) as u32;
    // SAFETY: Reads the `Location` response header into `buf`.
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_LOCATION,
            std::ptr::null(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut actual_len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    Some(from_wide_buf(&buf))
}

fn open_winhttp_request(
    url: &str,
    accept_header: Option<&str>,
    cancel: Option<&CancelToken>,
) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle)> {
    const MAX_REDIRECTS: usize = 5;
    let ua = to_wide(&format!("RustRestore/{CURRENT_VERSION}"));
    let mut session_raw = unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session_raw.is_null() {
        session_raw = unsafe {
            WinHttpOpen(
                ua.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
    }
    if session_raw.is_null() {
        bail!("WinHttpOpen failed (error {})", unsafe { GetLastError() });
    }
    let session = WinHttpHandle(session_raw);
    unsafe {
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 60_000);
    }

    let mut current_url = url.to_string();

    for _hop in 0..=MAX_REDIRECTS {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            bail!("Operation cancelled");
        }
        if !is_allowed_github_url(&current_url) {
            bail!("Blocked untrusted URL: {current_url}");
        }
        let (host, port, path) = parse_https_url(&current_url)?;
        let host_w = to_wide(&host);
        let conn_raw = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
        if conn_raw.is_null() {
            bail!("WinHttpConnect failed (error {})", unsafe {
                GetLastError()
            });
        }
        let conn = WinHttpHandle(conn_raw);

        let verb_w = to_wide("GET");
        let path_w = to_wide(&path);

        let req_raw = unsafe {
            WinHttpOpenRequest(
                conn.0,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if req_raw.is_null() {
            bail!("WinHttpOpenRequest failed (error {})", unsafe {
                GetLastError()
            });
        }
        let req = WinHttpHandle(req_raw);

        // Disable automatic redirects so every redirect target is validated against the allowlist before connecting.
        let redir_policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let policy_ok = unsafe {
            WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&redir_policy as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if policy_ok == 0 {
            bail!(
                "WinHttpSetOption(REDIRECT_POLICY_NEVER) failed (error {})",
                unsafe { GetLastError() }
            );
        }

        let extra_headers = accept_header.map(|h| to_wide(&format!("Accept: {h}\r\n")));
        let (hdr_ptr, hdr_len) = match &extra_headers {
            Some(w) => (w.as_ptr(), u32::MAX),
            None => (std::ptr::null(), 0),
        };

        let sent =
            unsafe { WinHttpSendRequest(req.0, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) };
        if sent == 0 {
            bail!("WinHttpSendRequest failed (error {})", unsafe {
                GetLastError()
            });
        }
        if cancel.is_some_and(CancelToken::is_cancelled) {
            bail!("Operation cancelled");
        }

        let recv = unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) };
        if recv == 0 {
            bail!("WinHttpReceiveResponse failed (error {})", unsafe {
                GetLastError()
            });
        }

        let (status, _) = query_http_status_and_len(req.0)?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = query_redirect_location(req.0)
                .context("Redirect response missing valid Location header")?;
            let next_url = resolve_redirect_url(&current_url, &loc)?;
            if !is_allowed_github_url(&next_url) {
                bail!("Blocked redirect to untrusted URL: {next_url}");
            }
            current_url = next_url;
            continue;
        }

        let final_url =
            query_final_winhttp_url(req.0).context("Failed to verify final WinHTTP URL")?;
        if !is_allowed_github_url(&final_url) {
            bail!("Blocked redirect to untrusted URL: {final_url}");
        }

        return Ok((session, conn, req));
    }

    bail!("Too many HTTP redirects while contacting GitHub")
}

fn query_http_status_and_len(req: *mut c_void) -> Result<(u32, Option<u64>)> {
    let mut status_code: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        bail!(
            "WinHttpQueryHeaders(STATUS_CODE) failed (error {})",
            unsafe { GetLastError() }
        );
    }

    let mut len_buf = [0u16; 32];
    let mut len_bytes = (len_buf.len() * 2) as u32;
    let has_len = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_CONTENT_LENGTH,
            std::ptr::null(),
            len_buf.as_mut_ptr().cast::<c_void>(),
            &mut len_bytes,
            std::ptr::null_mut(),
        )
    };
    let len_opt = if has_len != 0 {
        from_wide_buf(&len_buf)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| n > 0)
    } else {
        None
    };

    Ok((status_code, len_opt))
}

fn http_get_bytes(
    url: &str,
    accept_header: Option<&str>,
    max_bytes: usize,
    cancel: Option<&CancelToken>,
) -> Result<(u32, Vec<u8>)> {
    let (_session, _conn, req) = open_winhttp_request(url, accept_header, cancel)?;
    let (status, _) = query_http_status_and_len(req.0)?;
    let mut body = Vec::new();
    let mut buf = [0u8; 32 * 1024];

    loop {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            bail!("Operation cancelled");
        }
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            bail!("WinHttpQueryDataAvailable failed (error {})", unsafe {
                GetLastError()
            });
        }
        if avail == 0 {
            break;
        }
        let mut remaining = avail as usize;
        while remaining > 0 {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                bail!("Operation cancelled");
            }
            let chunk = remaining.min(buf.len());
            let mut read: u32 = 0;
            if unsafe {
                WinHttpReadData(
                    req.0,
                    buf.as_mut_ptr().cast::<c_void>(),
                    chunk as u32,
                    &mut read,
                )
            } == 0
            {
                bail!("WinHttpReadData failed (error {})", unsafe {
                    GetLastError()
                });
            }
            if read == 0 {
                break;
            }
            if body.len() + read as usize > max_bytes {
                bail!("HTTP response exceeded {max_bytes} byte limit");
            }
            body.extend_from_slice(&buf[..read as usize]);
            remaining -= read as usize;
        }
    }

    Ok((status, body))
}

fn http_download_to_file(
    url: &str,
    dest: &Path,
    max_bytes: usize,
    cancel: Option<&CancelToken>,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<()> {
    if !is_allowed_github_url(url) {
        bail!("Blocked untrusted download URL: {url}");
    }
    let (_session, _conn, req) = open_winhttp_request(url, None, cancel)?;
    let (status, content_len) = query_http_status_and_len(req.0)?;
    if status != 200 {
        bail!("Download returned HTTP {status}");
    }
    if let Some(len) = content_len {
        if len > max_bytes as u64 {
            bail!("Download size ({len} bytes) exceeds limit");
        }
    }

    let mut file = File::create(dest)
        .with_context(|| format!("Failed to create download file {}", dest.display()))?;
    let mut total_written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    let mut last_prog = std::time::Instant::now() - Duration::from_secs(1);

    loop {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            bail!("Update download cancelled");
        }
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            bail!("WinHttpQueryDataAvailable failed (error {})", unsafe {
                GetLastError()
            });
        }
        if avail == 0 {
            break;
        }
        let mut remaining = avail as usize;
        while remaining > 0 {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                bail!("Update download cancelled");
            }
            let chunk = remaining.min(buf.len());
            let mut read: u32 = 0;
            if unsafe {
                WinHttpReadData(
                    req.0,
                    buf.as_mut_ptr().cast::<c_void>(),
                    chunk as u32,
                    &mut read,
                )
            } == 0
            {
                bail!("WinHttpReadData failed (error {})", unsafe {
                    GetLastError()
                });
            }
            if read == 0 {
                break;
            }
            if total_written + (read as u64) > max_bytes as u64 {
                bail!("Download exceeded {max_bytes} byte limit");
            }
            file.write_all(&buf[..read as usize])?;
            total_written += read as u64;
            if last_prog.elapsed() >= Duration::from_millis(80) {
                last_prog = std::time::Instant::now();
                on_progress(total_written, content_len);
            }
            remaining -= read as usize;
        }
    }
    file.flush()?;
    on_progress(total_written, content_len);
    Ok(())
}

pub fn check_latest_release_with_cancel(cancel: Option<&CancelToken>) -> Result<CheckOutcome> {
    let url = format!("https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest");
    let (status, bytes) = http_get_bytes(
        &url,
        Some("application/vnd.github+json"),
        MAX_API_BYTES,
        cancel,
    )?;
    if status == 404 {
        return Ok(CheckOutcome::NoReleasesYet);
    }
    if status != 200 {
        let preview = String::from_utf8_lossy(&bytes);
        let msg: String = preview.chars().take(160).collect();
        bail!("GitHub API returned HTTP {status}: {msg}");
    }

    let release: GitHubRelease =
        serde_json::from_slice(&bytes).context("Failed to parse GitHub release JSON")?;
    let latest_semver = SemVer::parse(&release.tag_name)
        .with_context(|| format!("Invalid release tag '{}'", release.tag_name))?;
    let latest_version = format!(
        "{}.{}.{}{}",
        latest_semver.major,
        latest_semver.minor,
        latest_semver.patch,
        latest_semver
            .pre
            .as_deref()
            .map_or_else(String::new, |p| format!("-{p}"))
    );
    let has_update = is_newer_version(CURRENT_VERSION, &release.tag_name)?;
    let release_name = release
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&release.tag_name)
        .to_string();
    let published_date = release
        .published_at
        .as_deref()
        .and_then(|s| s.get(..10))
        .unwrap_or("")
        .to_string();
    let notes_preview = format_notes_preview(release.body.as_deref());

    Ok(CheckOutcome::Ready(Box::new(UpdateCheckInfo {
        current_version: CURRENT_VERSION.to_string(),
        latest_version,
        release_name,
        published_date,
        notes_preview,
        has_update,
        release,
    })))
}

pub fn verify_dir_writable(dir: &Path) -> Result<()> {
    let probe = dir.join(format!(".rr_update_probe_{}", std::process::id()));
    let _ = fs::remove_file(&probe);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .with_context(|| {
            format!(
                "Portable folder is not writable ({}): check permissions or run as Administrator",
                dir.display()
            )
        })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

fn build_extract_zip_script(zip_path: &Path, extract_dir: &Path) -> String {
    format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem\r\n\
         $maxEntries = {max_entries}\r\n\
         $maxBytes = [long]{max_bytes}\r\n\
         $zipPath = {zip}\r\n\
         $destFull = [System.IO.Path]::GetFullPath({dest})\r\n\
         if (-not $destFull.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {{\r\n\
             $destFull += [System.IO.Path]::DirectorySeparatorChar\r\n\
         }}\r\n\
         $zip = [System.IO.Compression.ZipFile]::OpenRead($zipPath)\r\n\
         try {{\r\n\
             if ($zip.Entries.Count -gt $maxEntries) {{\r\n\
                 throw \"Update ZIP contains too many entries ($($zip.Entries.Count) > $maxEntries)\"\r\n\
             }}\r\n\
             [long]$totalDeclaredBytes = 0\r\n\
             [long]$totalExtractedBytes = 0\r\n\
             $entryCount = 0\r\n\
             foreach ($entry in $zip.Entries) {{\r\n\
                 $entryCount++\r\n\
                 if ($entryCount -gt $maxEntries) {{\r\n\
                     throw \"Update ZIP exceeded entry limit ($maxEntries)\"\r\n\
                 }}\r\n\
                 if ([string]::IsNullOrEmpty($entry.Name)) {{ continue }}\r\n\
                 $fullName = $entry.FullName\r\n\
                 if ($fullName.IndexOf([char]0) -ge 0 -or $fullName.Contains(':') -or $fullName.StartsWith('\\') -or $fullName.StartsWith('/') -or $fullName.Contains('\\\\')) {{\r\n\
                     throw \"Unsafe zip entry path: $fullName\"\r\n\
                 }}\r\n\
                 if ($fullName -match '(^|[\\\\/])(\\.\\.|CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\\.[^\\\\/]*)?([\\\\/]|$)') {{\r\n\
                     throw \"Unsafe zip entry path: $fullName\"\r\n\
                 }}\r\n\
                 if ($entry.Length -lt 0 -or $entry.Length -gt $maxBytes -or $totalDeclaredBytes -gt ($maxBytes - [long]$entry.Length)) {{\r\n\
                     throw \"Update ZIP exceeds maximum extracted size ($maxBytes bytes)\"\r\n\
                 }}\r\n\
                 $totalDeclaredBytes += [long]$entry.Length\r\n\
                 $target = [System.IO.Path]::GetFullPath((Join-Path $destFull $fullName))\r\n\
                 if (-not $target.StartsWith($destFull, [System.StringComparison]::OrdinalIgnoreCase)) {{\r\n\
                     throw \"Unsafe zip entry path: $fullName\"\r\n\
                 }}\r\n\
                 $parent = Split-Path -Parent $target\r\n\
                 if ([string]::IsNullOrEmpty($parent)) {{\r\n\
                     throw \"Unsafe zip entry parent path: $fullName\"\r\n\
                 }}\r\n\
                 if (-not (Test-Path -LiteralPath $parent)) {{\r\n\
                     New-Item -ItemType Directory -Force -Path $parent | Out-Null\r\n\
                 }}\r\n\
                 $inStream = $entry.Open()\r\n\
                 try {{\r\n\
                     $outStream = [System.IO.File]::Open($target, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)\r\n\
                     try {{\r\n\
                         $buf = New-Object byte[] 65536\r\n\
                         while (($read = $inStream.Read($buf, 0, $buf.Length)) -gt 0) {{\r\n\
                             $totalExtractedBytes += [long]$read\r\n\
                             if ($totalExtractedBytes -gt $maxBytes) {{\r\n\
                                 throw \"Update ZIP exceeds maximum extracted size ($maxBytes bytes)\"\r\n\
                             }}\r\n\
                             $outStream.Write($buf, 0, $read)\r\n\
                         }}\r\n\
                     }} finally {{\r\n\
                         $outStream.Dispose()\r\n\
                     }}\r\n\
                 }} finally {{\r\n\
                     $inStream.Dispose()\r\n\
                 }}\r\n\
             }}\r\n\
         }} finally {{\r\n\
             $zip.Dispose()\r\n\
         }}\r\n",
        max_entries = MAX_ZIP_ENTRIES,
        max_bytes = MAX_EXTRACTED_BYTES,
        zip = ps_quote(zip_path),
        dest = ps_quote(extract_dir),
    )
}

fn extract_zip_safe(
    zip_path: &Path,
    extract_dir: &Path,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    fs::create_dir_all(extract_dir)?;
    let script = build_extract_zip_script(zip_path, extract_dir);
    let (ok, out) = run_ps_with_timeout(&script, Duration::from_secs(60), cancel)?;
    if !ok {
        bail!("Failed to extract update ZIP: {out}");
    }
    Ok(())
}

fn locate_extracted_exe(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let find_in = |dir: &Path| -> Option<PathBuf> {
        let entries = fs::read_dir(dir).ok()?;
        let mut fallback: Option<PathBuf> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("Rust Restore.exe")
                || name.eq_ignore_ascii_case("rust-restore.exe")
            {
                return Some(p);
            }
            if name.to_ascii_lowercase().ends_with(".exe") && fallback.is_none() {
                fallback = Some(p);
            }
        }
        fallback
    };

    if let Some(exe) = find_in(root) {
        return Ok((root.to_path_buf(), exe));
    }
    for entry in fs::read_dir(root)?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(exe) = find_in(&p) {
                return Ok((p, exe));
            }
        }
    }
    bail!("Extracted update archive does not contain Rust Restore.exe")
}

/// Verifies a downloaded file's SHA-256 against `sums` parsed from `SHA256SUMS.txt`.
///
/// NOTE: `SHA256SUMS.txt` currently comes from the same GitHub Release origin as the asset,
/// so this guards against corrupt downloads / CDN faults rather than repository account
/// compromise. Ed25519 / Authenticode signature verification is planned for the next milestone
/// once release signing keys/certs exist.
fn verify_expected_sha256(
    file_path: &Path,
    sums: &HashMap<String, String>,
    candidate_keys: &[&str],
    require_entry: bool,
) -> Result<()> {
    let expected = candidate_keys
        .iter()
        .find_map(|k| sums.get(&k.to_ascii_lowercase()));
    let Some(expected_hash) = expected else {
        if require_entry {
            bail!(
                "SHA256SUMS.txt does not contain an entry for {}",
                candidate_keys.first().copied().unwrap_or("asset")
            );
        }
        return Ok(());
    };
    let actual_hash = sha256_file(file_path)?;
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        bail!(
            "SHA-256 verification failed for {} (expected {}, got {})",
            file_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            expected_hash,
            actual_hash
        );
    }
    Ok(())
}

fn default_update_error_log(install_dir: &Path) -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|d| {
            PathBuf::from(d)
                .join("RustRestore")
                .join("update_error.log")
        })
        .unwrap_or_else(|| install_dir.join("update_error.log"))
}

#[allow(clippy::too_many_arguments)]
fn build_apply_update_script(
    pid: u32,
    target_exe: &Path,
    install_dir: &Path,
    new_dir: &Path,
    new_exe: &Path,
    backup_exe: &Path,
    stage_dir: &Path,
    update_log: &Path,
    error_log: &Path,
) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'\r\n\
         $oldPid = {pid}\r\n\
         $targetExe = {target_exe}\r\n\
         $installDir = {install_dir}\r\n\
         $newDir = {new_dir}\r\n\
         $newExe = {new_exe}\r\n\
         $backupExe = {backup_exe}\r\n\
         $stageDir = {stage_dir}\r\n\
         $logFile = {update_log}\r\n\
         $errorLog = {error_log}\r\n\
         function Log($m) {{\r\n\
             try {{ Add-Content -LiteralPath $logFile -Value (\"[\" + (Get-Date -Format 's') + \"] \" + $m) -Encoding UTF8 }} catch {{}}\r\n\
         }}\r\n\
         function Write-UpdateError($m) {{\r\n\
             Log (\"ERROR: \" + $m)\r\n\
             try {{\r\n\
                 $errDir = Split-Path -Parent $errorLog\r\n\
                 if (-not [string]::IsNullOrEmpty($errDir) -and -not (Test-Path -LiteralPath $errDir)) {{\r\n\
                     New-Item -ItemType Directory -Force -Path $errDir | Out-Null\r\n\
                 }}\r\n\
                 $content = \"[\" + (Get-Date -Format 's') + \"] RustRestore update failed: \" + $m + \"`r`nLog: \" + $logFile\r\n\
                 Set-Content -LiteralPath $errorLog -Value $content -Encoding UTF8 -Force\r\n\
             }} catch {{}}\r\n\
         }}\r\n\
         try {{\r\n\
             Log 'Waiting for Rust Restore process exit'\r\n\
             $deadline = (Get-Date).AddSeconds(30)\r\n\
             while ((Get-Date) -lt $deadline) {{\r\n\
                 if (-not (Get-Process -Id $oldPid -ErrorAction SilentlyContinue)) {{ break }}\r\n\
                 Start-Sleep -Milliseconds 150\r\n\
             }}\r\n\
             $backupOk = $false\r\n\
             if (Test-Path -LiteralPath $targetExe) {{\r\n\
                 try {{\r\n\
                     Copy-Item -LiteralPath $targetExe -Destination $backupExe -Force\r\n\
                     $backupOk = $true\r\n\
                 }} catch {{\r\n\
                     Log (\"Warning: failed to back up existing EXE: \" + $_.Exception.Message)\r\n\
                 }}\r\n\
             }}\r\n\
             $copied = $false\r\n\
             $lastErr = ''\r\n\
             for ($i = 0; $i -lt 30; $i++) {{\r\n\
                 try {{\r\n\
                     Copy-Item -LiteralPath $newExe -Destination $targetExe -Force\r\n\
                     $copied = $true\r\n\
                     break\r\n\
                 }} catch {{\r\n\
                     $lastErr = $_.Exception.Message\r\n\
                     Log (\"Copy attempt \" + ($i + 1) + \" failed: \" + $lastErr)\r\n\
                     Start-Sleep -Milliseconds 300\r\n\
                 }}\r\n\
             }}\r\n\
             if (-not $copied) {{\r\n\
                 Write-UpdateError (\"Swap failed after 30 attempts: \" + $lastErr)\r\n\
                 if ($backupOk -and (Test-Path -LiteralPath $backupExe)) {{\r\n\
                     try {{\r\n\
                         Copy-Item -LiteralPath $backupExe -Destination $targetExe -Force\r\n\
                         Log 'Restored previous EXE from backup'\r\n\
                     }} catch {{\r\n\
                         Write-UpdateError (\"Failed to restore backup EXE: \" + $_.Exception.Message)\r\n\
                     }}\r\n\
                 }}\r\n\
                 exit 1\r\n\
             }}\r\n\
             foreach ($doc in @('README.txt', 'LICENSE', 'SHA256SUMS.txt')) {{\r\n\
                 $srcDoc = Join-Path $newDir $doc\r\n\
                 if (Test-Path -LiteralPath $srcDoc) {{\r\n\
                     try {{ Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $installDir $doc) -Force }} catch {{}}\r\n\
                 }}\r\n\
             }}\r\n\
             Log 'Starting updated Rust Restore executable'\r\n\
             Start-Process -FilePath $targetExe -WorkingDirectory $installDir\r\n\
             try {{ Remove-Item -LiteralPath $errorLog -Force -ErrorAction SilentlyContinue }} catch {{}}\r\n\
             try {{ Remove-Item -LiteralPath $stageDir -Recurse -Force }} catch {{}}\r\n\
             try {{ Remove-Item -LiteralPath $logFile -Force }} catch {{}}\r\n\
         }} catch {{\r\n\
             Write-UpdateError $_.Exception.Message\r\n\
             exit 1\r\n\
         }}\r\n",
        target_exe = ps_quote(target_exe),
        install_dir = ps_quote(install_dir),
        new_dir = ps_quote(new_dir),
        new_exe = ps_quote(new_exe),
        backup_exe = ps_quote(backup_exe),
        stage_dir = ps_quote(stage_dir),
        update_log = ps_quote(update_log),
        error_log = ps_quote(error_log),
    )
}

fn stage_and_spawn_helper(
    stage_dir: &Path,
    new_dir: &Path,
    new_exe: &Path,
    target_exe: &Path,
    install_dir: &Path,
) -> Result<()> {
    let pid = std::process::id();
    let backup_exe = stage_dir.join("previous_rust_restore.exe.bak");
    let helper_script = stage_dir.join("apply_update.ps1");
    let update_log = unique_temp_path("rr_update").with_extension("log");
    let error_log = default_update_error_log(install_dir);

    let script = build_apply_update_script(
        pid,
        target_exe,
        install_dir,
        new_dir,
        new_exe,
        &backup_exe,
        stage_dir,
        &update_log,
        &error_log,
    );

    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    fs::write(&helper_script, &bytes).context("Failed to write self-update helper script")?;

    let ps_exe = powershell_exe_path();
    hidden_cmd(&ps_exe.to_string_lossy())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&helper_script)
        .spawn()
        .context("Failed to launch self-update helper process")?;

    Ok(())
}

/// Downloads, verifies (via same-origin `SHA256SUMS.txt` + PE header check), extracts safely,
/// and spawns the swap helper for a GitHub Release update.
///
/// # Trust Limitation
/// Asymmetric signature verification (Ed25519 / Authenticode) is not yet implemented because
/// release signing keys/certificates are not yet provisioned; see module-level documentation.
fn apply_update_sync(
    release: &GitHubRelease,
    lang: Lang,
    cancel: Option<&CancelToken>,
    mut on_progress: impl FnMut(usize, usize, String),
    mut on_log: impl FnMut(String),
) -> Result<String> {
    let target_exe = env::current_exe().context("Cannot locate running executable path")?;
    let install_dir = target_exe
        .parent()
        .context("Cannot resolve portable installation folder")?;
    verify_dir_writable(install_dir)?;

    let (asset, kind, sums_asset) = select_release_assets(release)?;
    validate_single_segment_name(&asset.name)
        .with_context(|| format!("Unsafe release asset filename '{}'", asset.name))?;
    if !is_allowed_github_url(&asset.browser_download_url) {
        bail!("Untrusted asset URL: {}", asset.browser_download_url);
    }
    let sums_info = sums_asset.context("Release is missing required SHA256SUMS.txt")?;
    if !is_allowed_github_url(&sums_info.browser_download_url) {
        bail!(
            "Untrusted SHA256SUMS URL: {}",
            sums_info.browser_download_url
        );
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stage_dir = env::temp_dir().join(format!("rr_update_{}_{}", std::process::id(), ts));
    fs::create_dir_all(&stage_dir)?;
    let mut cleanup = StagingCleanupGuard::new(stage_dir.clone());

    let (st, sum_bytes) =
        http_get_bytes(&sums_info.browser_download_url, None, MAX_API_BYTES, cancel)?;
    if st != 200 {
        bail!("Failed to download SHA256SUMS.txt (HTTP {st})");
    }
    let mut sums_map = parse_sha256sums(&String::from_utf8_lossy(&sum_bytes));
    if sums_map.is_empty() {
        bail!("SHA256SUMS.txt contained no valid checksums");
    }

    on_progress(5, 100, tr(lang, K::StatusDownloadingUpdate).into());
    on_log(fmt_update_applying_log(lang, &release.tag_name));

    let dl_path = stage_dir.join(&asset.name);
    let expected_size = if asset.size > 0 {
        Some(asset.size)
    } else {
        None
    };
    http_download_to_file(
        &asset.browser_download_url,
        &dl_path,
        MAX_ASSET_BYTES,
        cancel,
        |done, hdr_len| {
            let total = hdr_len.or(expected_size);
            let pct = match total {
                Some(t) if t > 0 => ((done * 75) / t).clamp(5, 80) as usize,
                _ => 45,
            };
            on_progress(pct, 100, tr(lang, K::StatusDownloadingUpdate).into());
        },
    )?;

    on_progress(85, 100, tr(lang, K::StatusVerifyingUpdate).into());

    let (new_dir, new_exe) = match kind {
        PackageKind::PortableZip => {
            verify_expected_sha256(&dl_path, &sums_map, &[&asset.name], true)?;
            let extract_dir = stage_dir.join("extracted");
            extract_zip_safe(&dl_path, &extract_dir, cancel)?;
            let (dir, exe) = locate_extracted_exe(&extract_dir)?;

            // Merge inner SHA256SUMS.txt entries for any files not listed in the release-level file
            let inner_sums = dir.join("SHA256SUMS.txt");
            if inner_sums.is_file() {
                if let Ok(txt) = fs::read_to_string(&inner_sums) {
                    for (k, v) in parse_sha256sums(&txt) {
                        sums_map.entry(k).or_insert(v);
                    }
                }
            }

            let exe_name = exe
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Rust Restore.exe".into());
            verify_expected_sha256(
                &exe,
                &sums_map,
                &[&exe_name, "Rust Restore.exe", "RUST RESTORE.exe"],
                true,
            )?;
            (dir, exe)
        }
        PackageKind::StandaloneExe => {
            verify_expected_sha256(
                &dl_path,
                &sums_map,
                &[&asset.name, "Rust Restore.exe", "RUST RESTORE.exe"],
                true,
            )?;
            (stage_dir.clone(), dl_path)
        }
    };

    verify_pe_header(&new_exe)?;
    on_progress(95, 100, tr(lang, K::StatusVerifyingUpdate).into());

    stage_and_spawn_helper(&stage_dir, &new_dir, &new_exe, &target_exe, install_dir)?;
    let _ = cleanup.disarm();
    on_progress(100, 100, tr(lang, K::StatusVerifyingUpdate).into());

    Ok(release.tag_name.clone())
}

pub fn spawn_check_update_worker(hwnd_raw: isize, tx: Sender<WorkerEvent>, cancel: CancelToken) {
    thread::spawn(move || {
        let res = check_latest_release_with_cancel(Some(&cancel)).map_err(|e| format!("{e:#}"));
        let _ = tx.send(WorkerEvent::UpdateCheckFinished(res));
        post_wakeup(hwnd_raw);
    });
}

pub fn spawn_apply_update_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    release: GitHubRelease,
    lang: Lang,
    cancel: CancelToken,
) {
    thread::spawn(move || {
        let res = apply_update_sync(
            &release,
            lang,
            Some(&cancel),
            |step, total, status| {
                let _ = tx.send(WorkerEvent::Progress(step, total, status));
                post_wakeup(hwnd_raw);
            },
            |line| {
                let _ = tx.send(WorkerEvent::Log(line));
                post_wakeup(hwnd_raw);
            },
        );
        match res {
            Ok(version) => {
                let _ = tx.send(WorkerEvent::UpdateReadyToRestart { version });
            }
            Err(err) => {
                let _ = tx.send(WorkerEvent::UpdateFailed(format!("{err:#}")));
            }
        }
        post_wakeup(hwnd_raw);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_follow_semver_rules() {
        assert!(is_newer_version("2.1.0", "v2.2.0").unwrap());
        assert!(is_newer_version("2.2.0", "v2.10.0").unwrap());
        assert!(is_newer_version("2.2.0-rc.1", "v2.2.0").unwrap());
        assert!(is_newer_version("2.2.0-rc.1", "v2.2.0-rc.2").unwrap());
        assert!(!is_newer_version("2.2.0", "v2.2.0").unwrap());
        assert!(!is_newer_version("2.2.0", "v2.1.9").unwrap());
        assert!(!is_newer_version("2.2.0", "v2.2.0-rc.1").unwrap());
        assert!(SemVer::parse("not-a-version").is_none());
    }

    #[test]
    fn https_and_github_host_validation_rejects_insecure_or_foreign_urls() {
        assert!(is_allowed_github_url(
            "https://api.github.com/repos/Tiendat99/RustRestore/releases/latest"
        ));
        assert!(is_allowed_github_url(
            "https://github.com/Tiendat99/RustRestore/releases/download/v2.2.0/RUST-RESTORE-win64-portable.zip"
        ));
        assert!(is_allowed_github_url(
            "https://objects.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(!is_allowed_github_url(
            "http://github.com/Tiendat99/RustRestore"
        ));
        assert!(!is_allowed_github_url("https://evilgithub.com/release.zip"));
        assert!(!is_allowed_github_url("https://example.com/release.zip"));
    }

    #[test]
    fn parse_sha256sums_handles_bom_star_and_dot_slash() {
        let sample = "\u{FEFF}0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  Rust Restore.exe\r\n\
                      FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210 *./RUST-RESTORE-win64-portable.zip\n\
                      bad_line_ignored\n";
        let map = parse_sha256sums(sample);
        assert_eq!(
            map.get("rust restore.exe").map(String::as_str),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            map.get("rust-restore-win64-portable.zip")
                .map(String::as_str),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn sha256_file_matches_standard_nist_vectors() {
        let base = env::temp_dir().join(format!("rr_sha256_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&base);
        let empty = base.join("empty.bin");
        let abc = base.join("abc.bin");
        fs::write(&empty, b"").unwrap();
        fs::write(&abc, b"abc").unwrap();

        assert_eq!(
            sha256_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn notes_preview_truncates_cleanly() {
        let body = "## What's Changed\n\n- Line 1\n- Line 2\n- Line 3\n- Line 4\n- Line 5\n- Line 6\n- Line 7\n- Line 8";
        let preview = format_notes_preview(Some(body));
        assert!(preview.contains("What's Changed"));
        assert!(preview.ends_with("..."));
        assert!(!preview.contains("Line 8"));
    }

    #[test]
    fn select_release_assets_prefers_portable_zip_and_finds_checksums() {
        let rel = GitHubRelease {
            tag_name: "v2.2.0".into(),
            name: None,
            body: None,
            published_at: None,
            assets: vec![
                GitHubAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url: "https://github.com/a/b/releases/download/v2.2.0/SHA256SUMS.txt".into(),
                    size: 200,
                },
                GitHubAsset {
                    name: "RUST-RESTORE-win64-portable.zip".into(),
                    browser_download_url: "https://github.com/a/b/releases/download/v2.2.0/RUST-RESTORE-win64-portable.zip".into(),
                    size: 500_000,
                },
            ],
        };
        let (pkg, kind, sums) = select_release_assets(&rel).unwrap();
        assert_eq!(pkg.name, "RUST-RESTORE-win64-portable.zip");
        assert_eq!(kind, PackageKind::PortableZip);
        assert_eq!(sums.unwrap().name, "SHA256SUMS.txt");
    }

    #[test]
    fn updater_fail_closed_sha256_pe_and_url_security_checks() {
        let base = env::temp_dir().join(format!("rr_upd_sec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let fake_exe = base.join("not_pe.exe");
        fs::write(&fake_exe, b"hello world").unwrap();
        assert!(verify_pe_header(&fake_exe).is_err());

        let mut sums = HashMap::new();
        assert!(verify_expected_sha256(&fake_exe, &sums, &["not_pe.exe"], true).is_err());

        let actual = sha256_file(&fake_exe).unwrap();
        sums.insert("not_pe.exe".into(), actual);
        assert!(verify_expected_sha256(&fake_exe, &sums, &["not_pe.exe"], true).is_ok());

        sums.insert("not_pe.exe".into(), "0".repeat(64));
        assert!(verify_expected_sha256(&fake_exe, &sums, &["not_pe.exe"], true).is_err());

        // Release without SHA256SUMS.txt must fail closed
        let rel_no_sums = GitHubRelease {
            tag_name: "v99.0.0".into(),
            name: None,
            body: None,
            published_at: None,
            assets: vec![GitHubAsset {
                name: "RUST-RESTORE-win64-portable.zip".into(),
                browser_download_url: "https://github.com/a/b/releases/download/v99.0.0/p.zip"
                    .into(),
                size: 100,
            }],
        };
        assert!(apply_update_sync(&rel_no_sums, Lang::En, None, |_, _, _| {}, |_| {}).is_err());

        assert!(!is_allowed_github_url("https://user@github.com/foo"));
        assert!(!is_allowed_github_url("https://github.com:0/foo"));
        assert!(!is_allowed_github_url(
            "https://evil.example.com/github.com"
        ));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn is_allowed_github_url_and_semver_and_sha256sums_edge_cases() {
        assert!(is_allowed_github_url(
            "https://api.github.com/repos/a/b/releases"
        ));
        assert!(is_allowed_github_url(
            "https://objects.githubusercontent.com/pkg.zip"
        ));
        assert!(!is_allowed_github_url("http://github.com/a/b"));
        assert!(!is_allowed_github_url(
            "https://github.com.evil.com/pkg.zip"
        ));
        assert!(!is_allowed_github_url("https://127.0.0.1/pkg.zip"));
        assert!(!is_allowed_github_url("https://gist.github.com/a/b"));
        assert!(!is_allowed_github_url(
            "https://raw.githubusercontent.com/a/b/main/x.exe"
        ));
        assert!(!is_allowed_github_url("https://github.com:8443/a/b"));

        let trav_rel = GitHubRelease {
            tag_name: "v99.0.0".into(),
            name: None,
            body: None,
            published_at: None,
            assets: vec![
                GitHubAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url:
                        "https://github.com/a/b/releases/download/v99.0.0/SHA256SUMS.txt".into(),
                    size: 128,
                },
                GitHubAsset {
                    name: r"..\..\evil.zip".into(),
                    browser_download_url:
                        "https://github.com/a/b/releases/download/v99.0.0/evil.zip".into(),
                    size: 100,
                },
            ],
        };
        assert!(apply_update_sync(&trav_rel, Lang::En, None, |_, _, _| {}, |_| {}).is_err());

        let v220 = SemVer::parse("v2.2.0").unwrap();
        let v220_rc = SemVer::parse("2.2.0-rc.1").unwrap();
        let v220_alpha = SemVer::parse("2.2.0-alpha.2").unwrap();
        assert!(v220 > v220_rc);
        assert!(v220_rc > v220_alpha);
        assert!(SemVer::parse("").is_none());
        assert!(SemVer::parse("1.2.3.4").is_none());

        let bad_sums = "short_hex  a.zip\nnothex!0000000000000000000000000000000000000000000000000000000000  b.zip\n";
        assert!(parse_sha256sums(bad_sums).is_empty());

        let no_asset_rel = GitHubRelease {
            tag_name: "v2.2.1".into(),
            name: None,
            body: None,
            published_at: None,
            assets: vec![GitHubAsset {
                name: "source.tar.gz".into(),
                browser_download_url: "https://github.com/a/b/archive/v2.2.1.tar.gz".into(),
                size: 100,
            }],
        };
        assert!(select_release_assets(&no_asset_rel).is_err());
    }

    #[test]
    fn extract_zip_script_enforces_ads_unc_traversal_and_zip_bomb_limits() {
        let script = build_extract_zip_script(
            Path::new(r"C:\Temp\update.zip"),
            Path::new(r"C:\Temp\extract"),
        );

        // Entry count and extracted size caps
        assert!(script.contains(&format!("$maxEntries = {MAX_ZIP_ENTRIES}")));
        assert!(script.contains(&format!("$maxBytes = [long]{MAX_EXTRACTED_BYTES}")));
        assert!(script.contains("$zip.Entries.Count -gt $maxEntries"));
        assert!(script.contains("$entry.Length -lt 0 -or $entry.Length -gt $maxBytes -or $totalDeclaredBytes -gt ($maxBytes - [long]$entry.Length)"));
        assert!(script.contains("$totalExtractedBytes -gt $maxBytes"));

        // Blocks drive letters, NTFS ADS (':'), rooted/UNC prefixes, and NUL bytes
        assert!(script.contains("$fullName.IndexOf([char]0) -ge 0"));
        assert!(script.contains("$fullName.Contains(':')"));
        assert!(script.contains(r"$fullName.StartsWith('\')"));
        assert!(script.contains("$fullName.StartsWith('/')"));
        assert!(script.contains(r"$fullName.Contains('\\')"));

        // Keeps traversal & Windows reserved device name checks
        assert!(script.contains("CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9]"));
        assert!(script.contains(r"\.\."));
        assert!(
            script.contains("StartsWith($destFull, [System.StringComparison]::OrdinalIgnoreCase)")
        );

        // Safe directory check and bounded streaming extraction (never unbounded ExtractToFile)
        assert!(script.contains("Test-Path -LiteralPath $parent"));
        assert!(script.contains("$inStream.Read($buf, 0, $buf.Length)"));
        assert!(!script.contains("ExtractToFile"));
    }

    #[test]
    fn apply_update_script_guards_backup_and_preserves_log_on_failure() {
        let script = build_apply_update_script(
            4242,
            Path::new(r"C:\Apps\Rust Restore.exe"),
            Path::new(r"C:\Apps"),
            Path::new(r"C:\Temp\stage\extracted"),
            Path::new(r"C:\Temp\stage\extracted\Rust Restore.exe"),
            Path::new(r"C:\Temp\stage\previous_rust_restore.exe.bak"),
            Path::new(r"C:\Temp\stage"),
            Path::new(r"C:\Temp\rr_update.log"),
            Path::new(r"C:\Users\u\AppData\Local\RustRestore\update_error.log"),
        );

        // Initial backup copy is wrapped in try/catch rather than aborting under Stop
        let backup_pos = script
            .find("Copy-Item -LiteralPath $targetExe -Destination $backupExe -Force")
            .unwrap();
        let before_backup = &script[..backup_pos];
        assert!(before_backup.contains("$backupOk = $false"));
        assert!(before_backup.trim_end().ends_with("try {"));

        // Failure paths record an explicit error marker file and restore the backup EXE
        assert!(script.contains("function Write-UpdateError($m)"));
        assert!(script.contains("Set-Content -LiteralPath $errorLog"));
        assert!(script.contains("if ($backupOk -and (Test-Path -LiteralPath $backupExe))"));
        assert!(
            script.contains("Write-UpdateError (\"Swap failed after 30 attempts: \" + $lastErr)")
        );
        assert!(script.contains("Write-UpdateError $_.Exception.Message"));

        // Log file is removed ONLY on the success path after Start-Process succeeds
        let start_pos = script
            .find("Start-Process -FilePath $targetExe -WorkingDirectory $installDir")
            .unwrap();
        let rm_log_pos = script.find("Remove-Item -LiteralPath $logFile").unwrap();
        assert!(rm_log_pos > start_pos);
        // Ensure there is only one Remove-Item for $logFile
        assert_eq!(
            script.matches("Remove-Item -LiteralPath $logFile").count(),
            1
        );
    }
}
