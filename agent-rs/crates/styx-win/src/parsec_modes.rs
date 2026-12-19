//! Parsec VDD custom display modes: sizes outside the driver's presets are remembered in its
//! registry slots so the next stream gets them natively. The slot policy is plain logic.

/// The modes the Parsec VDD offers out of the box.
pub const PRESETS: [(u32, u32); 27] = [
    (4096, 2160),
    (3840, 2160),
    (3840, 1600),
    (3840, 1080),
    (3440, 1440),
    (3240, 2160),
    (3200, 1800),
    (3000, 2000),
    (2880, 1800),
    (2880, 1620),
    (2736, 1824),
    (2560, 1600),
    (2560, 1440),
    (2560, 1080),
    (2496, 1664),
    (2256, 1504),
    (2048, 1152),
    (1920, 1200),
    (1920, 1080),
    (1800, 1200),
    (1680, 1050),
    (1600, 1200),
    (1600, 900),
    (1440, 900),
    (1366, 768),
    (1280, 800),
    (1280, 720),
];
/// Custom-mode slots the driver reads (`vdd\0..4`).
pub const SLOTS: usize = 5;

/// The slot list after remembering `want` (most recent first, oldest evicted), or `None` when
/// `want` is a preset, already stored, or outside 640..=8192 on either side.
pub fn next_slots(current: &[(u32, u32)], want: (u32, u32)) -> Option<Vec<(u32, u32)>> {
    let ok = |v: u32| (640..=8192).contains(&v);
    if !ok(want.0) || !ok(want.1) || PRESETS.contains(&want) || current.contains(&want) {
        return None;
    }
    let mut v = vec![want];
    v.extend_from_slice(current);
    v.truncate(SLOTS);
    Some(v)
}

/// File in the state dir that says "custom modes changed; restart the adapter".
pub const PENDING_FILE: &str = "parsec-modes-pending";

/// The portal's `framerate` setting (number or numeric string) clamped to 30..=240.
pub fn framerate(settings: &serde_json::Value) -> Option<u32> {
    let v = match settings.get("framerate")? {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    v.is_finite().then(|| v.clamp(30.0, 240.0) as u32)
}

#[cfg(windows)]
pub use win::{remember, restart_adapter_if_pending};

#[cfg(windows)]
mod win {
    use super::{SLOTS, next_slots};
    use std::io;
    use std::path::Path;
    use std::time::Duration;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        DICS_FLAG_CONFIGSPECIFIC, DICS_PROPCHANGE, DIF_PROPERTYCHANGE, DIGCF_PRESENT,
        GUID_DEVCLASS_DISPLAY, SP_DEVINFO_DATA, SP_PROPCHANGE_PARAMS, SPDRP_HARDWAREID,
        SetupDiCallClassInstaller, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
        SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, SetupDiSetClassInstallParamsW,
    };
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
        REG_OPTION_NON_VOLATILE, RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY, RegCloseKey,
        RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW,
    };
    use windows::core::{PCWSTR, w};

    const HARDWARE_ID: &str = "Root\\Parsec\\VDA";
    const RESTART_SETTLE: Duration = Duration::from_secs(2);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn slot_key(i: usize) -> Vec<u16> {
        wide(&format!("SOFTWARE\\Parsec\\vdd\\{i}"))
    }

    fn read_dword(key: &[u16], name: PCWSTR) -> Option<u32> {
        let mut v = 0u32;
        let mut bytes = 4u32;
        // SAFETY: `key` is NUL-terminated; `v` is a valid 4-byte out buffer for a REG_DWORD.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                name,
                RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
                None,
                Some((&mut v as *mut u32).cast()),
                Some(&mut bytes),
            )
        };
        (r == ERROR_SUCCESS).then_some(v)
    }

    fn read_slots() -> Vec<(u32, u32)> {
        (0..SLOTS)
            .filter_map(|i| {
                let key = slot_key(i);
                let (w, h) = (
                    read_dword(&key, w!("width"))?,
                    read_dword(&key, w!("height"))?,
                );
                (w > 0 && h > 0).then_some((w, h))
            })
            .collect()
    }

    fn err(code: u32) -> io::Error {
        io::Error::from_raw_os_error(code as i32)
    }

    fn set_dword(key: HKEY, name: PCWSTR, v: u32) -> io::Result<()> {
        // SAFETY: `key` is an open key with KEY_SET_VALUE; the data slice is the 4-byte value.
        let r = unsafe { RegSetValueExW(key, name, None, REG_DWORD, Some(&v.to_le_bytes())) };
        if r == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(err(r.0))
        }
    }

    fn write_slot(i: usize, size: (u32, u32), hz: u32) -> io::Result<()> {
        let sub = slot_key(i);
        let mut key = HKEY(std::ptr::null_mut());
        // SAFETY: `sub` is NUL-terminated; `key` receives an open handle, closed below.
        let r = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sub.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WOW64_64KEY | KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if r != ERROR_SUCCESS {
            return Err(err(r.0));
        }
        let res = set_dword(key, w!("width"), size.0)
            .and_then(|_| set_dword(key, w!("height"), size.1))
            .and_then(|_| set_dword(key, w!("hz"), hz));
        // SAFETY: `key` was opened above and is closed once.
        let _ = unsafe { RegCloseKey(key) };
        res
    }

    fn write_slots(slots: &[(u32, u32)], hz: u32) -> io::Result<()> {
        for (i, s) in slots.iter().enumerate() {
            write_slot(i, *s, hz)?;
        }
        for i in slots.len()..SLOTS {
            let sub = slot_key(i);
            // SAFETY: `sub` is NUL-terminated. A missing key is fine, so the result is ignored.
            let _ = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr())) };
        }
        Ok(())
    }

    /// Store `size` as a Parsec custom mode when it is new; true when stored (applies at the
    /// next adapter restart, which `pending` triggers).
    pub fn remember(size: (u32, u32), hz: u32, pending: &Path) -> bool {
        let Some(slots) = next_slots(&read_slots(), size) else {
            return false;
        };
        if let Err(e) = write_slots(&slots, hz) {
            tracing::warn!(
                "parsec custom mode {}x{}: cannot save ({e})",
                size.0,
                size.1
            );
            return false;
        }
        if let Err(e) = std::fs::write(pending, b"1") {
            tracing::warn!("parsec custom mode: cannot write the pending marker ({e})");
        }
        tracing::info!(
            "parsec custom mode {}x{}@{hz} saved; applies at the next stream",
            size.0,
            size.1
        );
        true
    }

    /// True when the device's REG_MULTI_SZ hardware ids include the Parsec VDA.
    fn is_parsec(
        set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
        dev: &SP_DEVINFO_DATA,
    ) -> bool {
        let mut buf = [0u8; 2048];
        // SAFETY: `set` and `dev` are live; `buf` is the property buffer.
        let r = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                dev,
                SPDRP_HARDWAREID,
                None,
                Some(&mut buf),
                None,
            )
        };
        if r.is_err() {
            return false;
        }
        let units: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        units
            .split(|&c| c == 0)
            .any(|id| String::from_utf16_lossy(id).eq_ignore_ascii_case(HARDWARE_ID))
    }

    fn restart_adapter() -> Result<(), String> {
        // SAFETY: class GUID is a constant; the list is destroyed below.
        let set = unsafe {
            SetupDiGetClassDevsW(
                Some(&GUID_DEVCLASS_DISPLAY),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT,
            )
        }
        .map_err(|e| e.to_string())?;
        let mut result = Err("Parsec virtual display adapter not found".to_string());
        for i in 0.. {
            let mut dev = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: `set` is live and `dev.cbSize` is set.
            if unsafe { SetupDiEnumDeviceInfo(set, i, &mut dev) }.is_err() {
                break;
            }
            if !is_parsec(set, &dev) {
                continue;
            }
            let params = SP_PROPCHANGE_PARAMS {
                ClassInstallHeader: windows::Win32::Devices::DeviceAndDriverInstallation::SP_CLASSINSTALL_HEADER {
                    cbSize: std::mem::size_of::<windows::Win32::Devices::DeviceAndDriverInstallation::SP_CLASSINSTALL_HEADER>() as u32,
                    InstallFunction: DIF_PROPERTYCHANGE,
                },
                StateChange: DICS_PROPCHANGE,
                Scope: DICS_FLAG_CONFIGSPECIFIC,
                HwProfile: 0,
            };
            // SAFETY: `params` starts with the SP_CLASSINSTALL_HEADER the API requires and
            // outlives both calls.
            result = unsafe {
                SetupDiSetClassInstallParamsW(
                    set,
                    Some(&dev),
                    Some(&params.ClassInstallHeader),
                    std::mem::size_of::<SP_PROPCHANGE_PARAMS>() as u32,
                )
                .and_then(|_| SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set, Some(&dev)))
            }
            .map_err(|e| e.to_string());
            break;
        }
        // SAFETY: `set` came from SetupDiGetClassDevsW and is destroyed once.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
        result
    }

    /// If a custom mode is pending, restart the Parsec adapter so it re-reads its slots.
    /// The marker is removed whatever happens: a failed restart is logged, never retried.
    pub fn restart_adapter_if_pending(pending: &Path) {
        if !pending.exists() {
            return;
        }
        match restart_adapter() {
            Ok(()) => tracing::info!("parsec adapter restarted for new custom modes"),
            Err(e) => tracing::warn!("parsec adapter restart failed: {e}"),
        }
        let _ = std::fs::remove_file(pending);
        std::thread::sleep(RESTART_SETTLE);
    }

    #[cfg(test)]
    mod tests {
        #[test]
        #[ignore = "needs Parsec VDD and admin"]
        fn adapter_restarts() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("pending");
            std::fs::write(&marker, b"1").unwrap();
            super::restart_adapter_if_pending(&marker);
            assert!(!marker.exists());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_is_not_stored() {
        assert_eq!(next_slots(&[], (1920, 1080)), None);
    }

    #[test]
    fn present_is_not_stored_again() {
        assert_eq!(next_slots(&[(2000, 1000)], (2000, 1000)), None);
    }

    #[test]
    fn new_size_goes_first() {
        assert_eq!(
            next_slots(&[(2000, 1000)], (2100, 1100)),
            Some(vec![(2100, 1100), (2000, 1000)])
        );
    }

    #[test]
    fn sixth_evicts_the_oldest() {
        let cur: Vec<_> = (1..=5).map(|i| (2000 + i, 1000)).collect();
        let next = next_slots(&cur, (3000, 1000)).unwrap();
        assert_eq!(next.len(), SLOTS);
        assert_eq!(next[0], (3000, 1000));
        assert!(!next.contains(&(2005, 1000)));
    }

    #[test]
    fn out_of_range_is_not_stored() {
        assert_eq!(next_slots(&[], (100, 100)), None);
        assert_eq!(next_slots(&[], (9000, 1000)), None);
    }

    #[test]
    fn framerate_accepts_numbers_and_strings_clamped() {
        use serde_json::json;
        assert_eq!(framerate(&json!({"framerate": 144})), Some(144));
        assert_eq!(framerate(&json!({"framerate": "90"})), Some(90));
        assert_eq!(framerate(&json!({"framerate": 10})), Some(30));
        assert_eq!(framerate(&json!({"framerate": 999})), Some(240));
        assert_eq!(framerate(&json!({"framerate": "x"})), None);
        assert_eq!(framerate(&json!({})), None);
    }

    #[test]
    fn presets_are_the_27_parsec_modes() {
        assert_eq!(PRESETS.len(), 27);
    }
}
