#[cfg(windows)]
use std::collections::HashSet;
#[cfg(windows)]
use std::ffi::c_void;

#[cfg(windows)]
use anyhow::{bail, Context, Result};

#[cfg(windows)]
use super::{from_wide_buf, to_wide};

/// Native Windows WiFi profile list & XML export via dynamically loaded `wlanapi.dll` (locale-independent).
#[cfg(windows)]
pub mod wifi_native {
    use super::{bail, c_void, from_wide_buf, to_wide, Context, HashSet, Result};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    const WLAN_PROFILE_GET_PLAINTEXT_KEY: u32 = 4;

    #[repr(C)]
    struct WlanInterfaceInfo {
        interface_guid: GUID,
        interface_description: [u16; 256],
        is_state: u32,
    }

    #[repr(C)]
    struct WlanInterfaceInfoList {
        number_of_items: u32,
        index: u32,
        interface_info: [WlanInterfaceInfo; 1],
    }

    #[repr(C)]
    struct WlanProfileInfo {
        profile_name: [u16; 256],
        flags: u32,
    }

    #[repr(C)]
    struct WlanProfileInfoList {
        number_of_items: u32,
        index: u32,
        profile_info: [WlanProfileInfo; 1],
    }

    type FarProc = unsafe extern "system" fn() -> isize;
    type FnWlanOpenHandle =
        unsafe extern "system" fn(u32, *mut c_void, *mut u32, *mut HANDLE) -> u32;
    type FnWlanCloseHandle = unsafe extern "system" fn(HANDLE, *mut c_void) -> u32;
    type FnWlanFreeMemory = unsafe extern "system" fn(*mut c_void);
    type FnWlanEnumInterfaces =
        unsafe extern "system" fn(HANDLE, *mut c_void, *mut *mut WlanInterfaceInfoList) -> u32;
    type FnWlanGetProfileList = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *mut c_void,
        *mut *mut WlanProfileInfoList,
    ) -> u32;
    type FnWlanGetProfile = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        *const u16,
        *mut c_void,
        *mut *mut u16,
        *mut u32,
        *mut u32,
    ) -> u32;
    type FnWlanSetProfile = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        u32,
        *const u16,
        *const u16,
        i32,
        *mut c_void,
        *mut u32,
    ) -> u32;

    struct WlanLib {
        hmod: windows_sys::Win32::Foundation::HMODULE,
        open_handle: FnWlanOpenHandle,
        close_handle: FnWlanCloseHandle,
        free_memory: FnWlanFreeMemory,
        enum_interfaces: FnWlanEnumInterfaces,
        get_profile_list: FnWlanGetProfileList,
        get_profile: FnWlanGetProfile,
        set_profile: Option<FnWlanSetProfile>,
    }

    impl Drop for WlanLib {
        fn drop(&mut self) {
            if !self.hmod.is_null() {
                // SAFETY: `self.hmod` was opened by `LoadLibraryW("wlanapi.dll")`.
                unsafe { FreeLibrary(self.hmod) };
            }
        }
    }

    impl WlanLib {
        fn load() -> Option<Self> {
            struct LibGuard(windows_sys::Win32::Foundation::HMODULE);
            impl Drop for LibGuard {
                fn drop(&mut self) {
                    if !self.0.is_null() {
                        // SAFETY: Frees `wlanapi.dll` if symbol resolution fails before `WlanLib` takes ownership.
                        unsafe { FreeLibrary(self.0) };
                    }
                }
            }

            let dll = to_wide("wlanapi.dll");
            // SAFETY: Dynamically loads standard system `wlanapi.dll` if present.
            unsafe {
                let hmod = LoadLibraryW(dll.as_ptr());
                if hmod.is_null() {
                    return None;
                }
                let guard = LibGuard(hmod);
                let open_handle = GetProcAddress(hmod, c"WlanOpenHandle".as_ptr().cast())?;
                let close_handle = GetProcAddress(hmod, c"WlanCloseHandle".as_ptr().cast())?;
                let free_memory = GetProcAddress(hmod, c"WlanFreeMemory".as_ptr().cast())?;
                let enum_interfaces = GetProcAddress(hmod, c"WlanEnumInterfaces".as_ptr().cast())?;
                let get_profile_list = GetProcAddress(hmod, c"WlanGetProfileList".as_ptr().cast())?;
                let get_profile = GetProcAddress(hmod, c"WlanGetProfile".as_ptr().cast())?;
                let set_profile = GetProcAddress(hmod, c"WlanSetProfile".as_ptr().cast())
                    .map(|p| std::mem::transmute::<FarProc, FnWlanSetProfile>(p));
                std::mem::forget(guard);
                Some(Self {
                    hmod,
                    open_handle: std::mem::transmute::<FarProc, FnWlanOpenHandle>(open_handle),
                    close_handle: std::mem::transmute::<FarProc, FnWlanCloseHandle>(close_handle),
                    free_memory: std::mem::transmute::<FarProc, FnWlanFreeMemory>(free_memory),
                    enum_interfaces: std::mem::transmute::<FarProc, FnWlanEnumInterfaces>(
                        enum_interfaces,
                    ),
                    get_profile_list: std::mem::transmute::<FarProc, FnWlanGetProfileList>(
                        get_profile_list,
                    ),
                    get_profile: std::mem::transmute::<FarProc, FnWlanGetProfile>(get_profile),
                    set_profile,
                })
            }
        }
    }

    unsafe fn enum_interfaces_slice(
        lib: &WlanLib,
        client: HANDLE,
    ) -> std::result::Result<(*mut WlanInterfaceInfoList, usize), u32> {
        // SAFETY: Caller ensures `client` is an open `WlanOpenHandle` handle; frees returned list via `free_memory`.
        unsafe {
            let mut if_list: *mut WlanInterfaceInfoList = std::ptr::null_mut();
            let erc = (lib.enum_interfaces)(client, std::ptr::null_mut(), &mut if_list);
            if erc != 0 || if_list.is_null() {
                return Err(erc);
            }
            let count = (*if_list).number_of_items as usize;
            Ok((if_list, count))
        }
    }

    pub fn list_ssids() -> Option<Vec<String>> {
        let lib = WlanLib::load()?;
        // SAFETY: Standard Win32 Native WiFi API sequence; all handles and lists are freed on all paths.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            if (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client) != 0 {
                return None;
            }
            let mut ssids = Vec::new();
            let mut seen = HashSet::new();
            if let Ok((if_list, count)) = enum_interfaces_slice(&lib, client) {
                let base_ptr =
                    std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
                for i in 0..count {
                    let iface = &*base_ptr.add(i);
                    let mut prof_list: *mut WlanProfileInfoList = std::ptr::null_mut();
                    if (lib.get_profile_list)(
                        client,
                        &iface.interface_guid,
                        std::ptr::null_mut(),
                        &mut prof_list,
                    ) == 0
                        && !prof_list.is_null()
                    {
                        let pcount = (*prof_list).number_of_items as usize;
                        let pbase =
                            std::ptr::addr_of!((*prof_list).profile_info).cast::<WlanProfileInfo>();
                        for j in 0..pcount {
                            let prof = &*pbase.add(j);
                            let name = from_wide_buf(&prof.profile_name);
                            if !name.is_empty() && seen.insert(name.clone()) {
                                ssids.push(name);
                            }
                        }
                        (lib.free_memory)(prof_list.cast());
                    }
                }
                (lib.free_memory)(if_list.cast());
            }
            (lib.close_handle)(client, std::ptr::null_mut());
            Some(ssids)
        }
    }

    /// Export `(ssid, xml)` for every matching WiFi profile via Native WiFi API (`WLAN_PROFILE_GET_PLAINTEXT_KEY`).
    pub fn export_profiles_xml(filter: Option<&HashSet<String>>) -> Option<Vec<(String, String)>> {
        let lib = WlanLib::load()?;
        // SAFETY: Queries interface & profile XMLs and frees each allocated XML string with `WlanFreeMemory`.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            if (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client) != 0 {
                return None;
            }
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            if let Ok((if_list, count)) = enum_interfaces_slice(&lib, client) {
                let base_ptr =
                    std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
                for i in 0..count {
                    let iface = &*base_ptr.add(i);
                    let mut prof_list: *mut WlanProfileInfoList = std::ptr::null_mut();
                    if (lib.get_profile_list)(
                        client,
                        &iface.interface_guid,
                        std::ptr::null_mut(),
                        &mut prof_list,
                    ) == 0
                        && !prof_list.is_null()
                    {
                        let pcount = (*prof_list).number_of_items as usize;
                        let pbase =
                            std::ptr::addr_of!((*prof_list).profile_info).cast::<WlanProfileInfo>();
                        for j in 0..pcount {
                            let prof = &*pbase.add(j);
                            let name = from_wide_buf(&prof.profile_name);
                            if name.is_empty() || !seen.insert(name.clone()) {
                                continue;
                            }
                            if let Some(f) = filter {
                                if !f.contains(&name) {
                                    continue;
                                }
                            }
                            let name_w = to_wide(&name);
                            let mut xml_ptr: *mut u16 = std::ptr::null_mut();
                            let mut flags = WLAN_PROFILE_GET_PLAINTEXT_KEY;
                            let mut access = 0u32;
                            if (lib.get_profile)(
                                client,
                                &iface.interface_guid,
                                name_w.as_ptr(),
                                std::ptr::null_mut(),
                                &mut xml_ptr,
                                &mut flags,
                                &mut access,
                            ) == 0
                                && !xml_ptr.is_null()
                            {
                                let mut len = 0usize;
                                while *xml_ptr.add(len) != 0 {
                                    len += 1;
                                }
                                let xml = String::from_utf16_lossy(std::slice::from_raw_parts(
                                    xml_ptr, len,
                                ));
                                (lib.free_memory)(xml_ptr.cast());
                                out.push((name, xml));
                            }
                        }
                        (lib.free_memory)(prof_list.cast());
                    }
                }
                (lib.free_memory)(if_list.cast());
            }
            (lib.close_handle)(client, std::ptr::null_mut());
            Some(out)
        }
    }

    /// Import a WiFi profile XML across all present WLAN interfaces via `WlanSetProfile`.
    pub fn import_profile_xml(xml: &str) -> Result<()> {
        let lib = WlanLib::load().context("wlanapi.dll unavailable")?;
        let set_profile = lib.set_profile.context("WlanSetProfile unavailable")?;
        // SAFETY: Sets profile XML on all enumerated WLAN interfaces; handles freed cleanly.
        unsafe {
            let mut neg_ver = 0u32;
            let mut client: HANDLE = std::ptr::null_mut();
            let rc = (lib.open_handle)(2, std::ptr::null_mut(), &mut neg_ver, &mut client);
            if rc != 0 {
                bail!("WlanOpenHandle failed ({rc})");
            }
            let (if_list, count) = match enum_interfaces_slice(&lib, client) {
                Ok(v) => v,
                Err(erc) => {
                    (lib.close_handle)(client, std::ptr::null_mut());
                    bail!("WlanEnumInterfaces failed ({erc})");
                }
            };
            if count == 0 {
                (lib.free_memory)(if_list.cast());
                (lib.close_handle)(client, std::ptr::null_mut());
                bail!("No wireless network adapters found");
            }
            let base_ptr =
                std::ptr::addr_of!((*if_list).interface_info).cast::<WlanInterfaceInfo>();
            let xml_w = to_wide(xml);
            let mut ok_count = 0usize;
            let mut last_err = 0u32;
            let mut last_reason = 0u32;
            for i in 0..count {
                let iface = &*base_ptr.add(i);
                let mut reason = 0u32;
                let src = set_profile(
                    client,
                    &iface.interface_guid,
                    0,
                    xml_w.as_ptr(),
                    std::ptr::null(),
                    1,
                    std::ptr::null_mut(),
                    &mut reason,
                );
                if src == 0 {
                    ok_count += 1;
                } else {
                    last_err = src;
                    last_reason = reason;
                }
            }
            (lib.free_memory)(if_list.cast());
            (lib.close_handle)(client, std::ptr::null_mut());
            if ok_count == 0 {
                bail!("WlanSetProfile failed (err={last_err}, reason={last_reason})");
            }
            Ok(())
        }
    }
}
