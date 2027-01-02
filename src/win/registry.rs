#[cfg(any(windows, test))]
use std::collections::HashSet;
#[cfg(windows)]
use std::ffi::c_void;
use std::path::Path;

use anyhow::{bail, Result};

use super::{from_wide_buf, to_wide};

/// Query a `REG_SZ` or `REG_EXPAND_SZ` registry string via Win32 `RegGetValueW` (zero child processes).
pub fn reg_query_string(hklm: bool, subkey: &str, value_name: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ,
            RRF_RT_REG_SZ,
        };

        let root = if hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let sub_w = to_wide(subkey);
        let val_w = to_wide(value_name);
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        let mut bytes_needed = 0u32;
        // SAFETY: First `RegGetValueW` queries byte length with null data pointer.
        let rc = unsafe {
            RegGetValueW(
                root,
                sub_w.as_ptr(),
                val_w.as_ptr(),
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes_needed,
            )
        };
        if rc != ERROR_SUCCESS || bytes_needed < 2 {
            return None;
        }
        let mut buf = vec![0u16; (bytes_needed as usize).div_ceil(2) + 1];
        let mut actual_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is large enough for `actual_bytes`; `RegGetValueW` writes NUL-terminated UTF-16.
        let rc2 = unsafe {
            RegGetValueW(
                root,
                sub_w.as_ptr(),
                val_w.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast::<c_void>(),
                &mut actual_bytes,
            )
        };
        if rc2 != ERROR_SUCCESS {
            return None;
        }
        let s = from_wide_buf(&buf);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hklm, subkey, value_name);
        None
    }
}

/// Enumerate all `REG_SZ` and `REG_EXPAND_SZ` values in a registry key without expanding `%VAR%` strings.
pub fn reg_enum_string_values(hklm: bool, subkey: &str) -> Result<Vec<(String, String, bool)>> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            KEY_READ, REG_EXPAND_SZ, REG_SZ,
        };

        let root = if hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let sub_w = to_wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: Standard registry open for read-only enumeration, closed via `RegCloseKey`.
        let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc != ERROR_SUCCESS {
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        let mut idx = 0u32;
        let mut name_buf = vec![0u16; 1024];
        let mut data_buf = vec![0u8; 8192];

        loop {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = data_buf.len() as u32;
            let mut val_type = 0u32;
            // SAFETY: Enumerates value at `idx` into owned buffers `name_buf` and `data_buf`.
            let er = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut val_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if er == ERROR_NO_MORE_ITEMS {
                break;
            }
            if er == ERROR_MORE_DATA {
                let mut grew = false;
                if name_len as usize + 2 > name_buf.len() {
                    name_buf.resize(name_len as usize + 256, 0);
                    grew = true;
                }
                if data_len as usize + 4 > data_buf.len() {
                    data_buf.resize(data_len as usize + 1024, 0);
                    grew = true;
                }
                if !grew {
                    if name_buf.len() < 32_768 {
                        name_buf.resize(name_buf.len() * 2, 0);
                    } else if data_buf.len() < 16 * 1024 * 1024 {
                        data_buf.resize(data_buf.len() * 2, 0);
                    } else {
                        break;
                    }
                }
                continue;
            }
            idx += 1;
            if er != ERROR_SUCCESS {
                continue;
            }
            if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let units: Vec<u16> = data_buf[..data_len as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            let val = from_wide_buf(&units);
            if !name.is_empty() {
                out.push((name, val, val_type == REG_EXPAND_SZ));
            }
        }
        // SAFETY: `hkey` was opened by `RegOpenKeyExW` above.
        unsafe { RegCloseKey(hkey) };
        out.sort_by_key(|a| a.0.to_ascii_lowercase());
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = (hklm, subkey);
        Ok(Vec::new())
    }
}

/// Write a `REG_SZ` or `REG_EXPAND_SZ` string value to `HKCU\<subkey>`.
pub fn reg_set_hkcu_string(subkey: &str, name: &str, value: &str, expand_sz: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
            REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let sub_w = to_wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: Opens/creates HKCU subkey for writing and always closes `hkey`.
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            bail!("RegCreateKeyExW({subkey}) failed (code {rc})");
        }
        let name_w = to_wide(name);
        let val_w = to_wide(value);
        let bytes: Vec<u8> = val_w.iter().flat_map(|u| u.to_le_bytes()).collect();
        let ty = if expand_sz { REG_EXPAND_SZ } else { REG_SZ };
        // SAFETY: `bytes` contains the NUL-terminated UTF-16 value for `RegSetValueExW`.
        let wrc = unsafe {
            RegSetValueExW(
                hkey,
                name_w.as_ptr(),
                0,
                ty,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        // SAFETY: `hkey` was opened by `RegCreateKeyExW`.
        unsafe { RegCloseKey(hkey) };
        if wrc != ERROR_SUCCESS {
            bail!("RegSetValueExW({name}) failed (code {wrc})");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (subkey, name, value, expand_sz);
        Ok(())
    }
}

/// Installed application entry read directly from Windows Uninstall registry keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledAppEntry {
    pub display_name: String,
    pub display_version: String,
    pub publisher: String,
    pub install_date: String,
    pub install_location: String,
}

#[cfg(windows)]
struct RegKeyGuard(windows_sys::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Closes a valid registry handle acquired from `RegOpenKeyExW` once on Drop.
            unsafe {
                windows_sys::Win32::System::Registry::RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn reg_open_key_string(
    hkey: windows_sys::Win32::System::Registry::HKEY,
    value_name: &str,
) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};

    let val_w = to_wide(value_name);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut bytes_needed = 0u32;
    // SAFETY: First `RegGetValueW` queries required byte length with null data pointer.
    let rc = unsafe {
        RegGetValueW(
            hkey,
            std::ptr::null(),
            val_w.as_ptr(),
            flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes_needed,
        )
    };
    if rc != ERROR_SUCCESS || bytes_needed < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes_needed as usize).div_ceil(2) + 1];
    let mut actual_bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` is large enough for `actual_bytes`; `RegGetValueW` writes NUL-terminated UTF-16.
    let rc2 = unsafe {
        RegGetValueW(
            hkey,
            std::ptr::null(),
            val_w.as_ptr(),
            flags,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut actual_bytes,
        )
    };
    if rc2 != ERROR_SUCCESS {
        return None;
    }
    let s = from_wide_buf(&buf);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(any(windows, test))]
pub(super) fn dedup_and_sort_installed_apps(
    apps: Vec<InstalledAppEntry>,
) -> Vec<InstalledAppEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(apps.len());
    for entry in apps {
        let name = entry.display_name.trim();
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if seen.insert(key) {
            out.push(InstalledAppEntry {
                display_name: name.to_string(),
                ..entry
            });
        }
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    out
}

/// Enumerate installed desktop applications from HKLM (64-bit & 32-bit views) and HKCU Uninstall keys.
pub fn enum_installed_apps() -> Result<Vec<InstalledAppEntry>> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
            KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        };

        const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
        let roots = [
            (
                HKEY_LOCAL_MACHINE,
                UNINSTALL_KEY,
                KEY_READ | KEY_WOW64_64KEY,
            ),
            (
                HKEY_LOCAL_MACHINE,
                UNINSTALL_KEY,
                KEY_READ | KEY_WOW64_32KEY,
            ),
            (HKEY_CURRENT_USER, UNINSTALL_KEY, KEY_READ),
        ];

        let mut entries = Vec::new();
        let mut opened_any = false;
        let mut last_rc = 0u32;

        for (root, subkey, access) in roots {
            let sub_w = to_wide(subkey);
            let mut root_hkey: HKEY = std::ptr::null_mut();
            // SAFETY: Read-only open of Uninstall registry key; owned immediately by `RegKeyGuard`.
            let rc = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, access, &mut root_hkey) };
            if rc != ERROR_SUCCESS || root_hkey.is_null() {
                last_rc = rc;
                continue;
            }
            opened_any = true;
            let _root_guard = RegKeyGuard(root_hkey);

            let mut name_buf = vec![0u16; 256];
            let mut idx = 0u32;
            loop {
                let mut name_len = name_buf.len() as u32;
                // SAFETY: `name_buf` holds `name_len` UTF-16 code units; `root_hkey` is open for `KEY_READ`.
                let er = unsafe {
                    RegEnumKeyExW(
                        root_hkey,
                        idx,
                        name_buf.as_mut_ptr(),
                        &mut name_len,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                };
                if er == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if er == ERROR_MORE_DATA {
                    if name_buf.len() < 4096 {
                        name_buf.resize(name_buf.len() * 2, 0);
                    } else {
                        idx += 1;
                    }
                    continue;
                }
                idx += 1;
                if er != ERROR_SUCCESS || name_len == 0 {
                    continue;
                }
                let end = (name_len as usize).min(name_buf.len());
                let mut sub_key_w = name_buf[..end].to_vec();
                sub_key_w.push(0);

                let mut app_hkey: HKEY = std::ptr::null_mut();
                // SAFETY: `sub_key_w` is NUL-terminated UTF-16; valid `app_hkey` is immediately owned by `RegKeyGuard`.
                let orc = unsafe {
                    RegOpenKeyExW(root_hkey, sub_key_w.as_ptr(), 0, access, &mut app_hkey)
                };
                if orc != ERROR_SUCCESS || app_hkey.is_null() {
                    continue;
                }
                let _app_guard = RegKeyGuard(app_hkey);

                let Some(display_name) = reg_open_key_string(app_hkey, "DisplayName")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                entries.push(InstalledAppEntry {
                    display_name,
                    display_version: reg_open_key_string(app_hkey, "DisplayVersion")
                        .unwrap_or_default(),
                    publisher: reg_open_key_string(app_hkey, "Publisher").unwrap_or_default(),
                    install_date: reg_open_key_string(app_hkey, "InstallDate").unwrap_or_default(),
                    install_location: reg_open_key_string(app_hkey, "InstallLocation")
                        .unwrap_or_default(),
                });
            }
        }

        if !opened_any {
            bail!("failed to open Uninstall registry keys (code {last_rc})");
        }
        Ok(dedup_and_sort_installed_apps(entries))
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

fn csv_escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// Format installed applications as RFC-4180 CSV with CRLF endings matching PowerShell `Export-Csv`.
pub fn format_installed_apps_csv(apps: &[InstalledAppEntry]) -> String {
    let mut out = String::from(
        "\"DisplayName\",\"DisplayVersion\",\"Publisher\",\"InstallDate\",\"InstallLocation\"\r\n",
    );
    for app in apps {
        out.push_str(&csv_escape_field(&app.display_name));
        out.push(',');
        out.push_str(&csv_escape_field(&app.display_version));
        out.push(',');
        out.push_str(&csv_escape_field(&app.publisher));
        out.push(',');
        out.push_str(&csv_escape_field(&app.install_date));
        out.push(',');
        out.push_str(&csv_escape_field(&app.install_location));
        out.push_str("\r\n");
    }
    out
}

fn sanitize_table_cell(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            _ => c,
        })
        .collect()
}

/// Format installed applications as an aligned plain-text table with CRLF endings.
pub fn format_installed_apps_txt(apps: &[InstalledAppEntry]) -> String {
    const HEADERS: [&str; 5] = [
        "DisplayName",
        "DisplayVersion",
        "Publisher",
        "InstallDate",
        "InstallLocation",
    ];
    let mut widths = HEADERS.map(str::len);
    let rows: Vec<[String; 5]> = apps
        .iter()
        .map(|a| {
            let row = [
                sanitize_table_cell(&a.display_name),
                sanitize_table_cell(&a.display_version),
                sanitize_table_cell(&a.publisher),
                sanitize_table_cell(&a.install_date),
                sanitize_table_cell(&a.install_location),
            ];
            for (w, cell) in widths.iter_mut().zip(row.iter()) {
                *w = (*w).max(cell.chars().count());
            }
            row
        })
        .collect();

    let mut out = String::new();
    let write_row = |buf: &mut String, cols: [&str; 5], widths: [usize; 5]| {
        let line = format!(
            "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}",
            cols[0],
            cols[1],
            cols[2],
            cols[3],
            cols[4],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
        );
        buf.push_str(line.trim_end());
        buf.push_str("\r\n");
    };

    write_row(&mut out, HEADERS, widths);
    let sep: [String; 5] = widths.map(|w| "-".repeat(w));
    write_row(
        &mut out,
        [
            sep[0].as_str(),
            sep[1].as_str(),
            sep[2].as_str(),
            sep[3].as_str(),
            sep[4].as_str(),
        ],
        widths,
    );
    for row in &rows {
        write_row(
            &mut out,
            [
                row[0].as_str(),
                row[1].as_str(),
                row[2].as_str(),
                row[3].as_str(),
                row[4].as_str(),
            ],
            widths,
        );
    }
    out
}

/// Broadcast `WM_SETTINGCHANGE` (e.g. `"Environment"`) once with a 1s abort-if-hung timeout.
pub fn broadcast_setting_change(area: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{LPARAM, WPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        };
        let area_w = to_wide(area);
        let mut res = 0usize;
        // SAFETY: `area_w` stays valid for the duration of `SendMessageTimeoutW`.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0 as WPARAM,
                area_w.as_ptr() as LPARAM,
                SMTO_ABORTIFHUNG,
                1000,
                &mut res,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = area;
}

/// Notify top-level Windows apps that user fonts changed (`AddFontResourceW` + `WM_FONTCHANGE`).
pub fn register_font_file_live(font_path: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;
        let pw = to_wide(&font_path.to_string_lossy());
        // SAFETY: `pw` is NUL-terminated UTF-16 font path.
        unsafe { AddFontResourceW(pw.as_ptr()) > 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = font_path;
        false
    }
}

pub fn broadcast_font_change() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_FONTCHANGE,
        };
        let mut res = 0usize;
        // SAFETY: `WM_FONTCHANGE` uses zero wParam/lParam.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_FONTCHANGE,
                0,
                0,
                SMTO_ABORTIFHUNG,
                1000,
                &mut res,
            );
        }
    }
}
