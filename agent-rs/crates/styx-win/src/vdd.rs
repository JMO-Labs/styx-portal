//! Parsec Virtual Display Driver control (protocol: nomi-san/parsec-vdd `core/parsec-vdd.h`).
//!
//! The driver exposes a device interface; displays are plugged with an IOCTL and vanish unless
//! an UPDATE ping arrives regularly, so a keepalive thread pings every 100 ms while any display
//! is plugged. Dropping [`Vdd`] unplugs everything it added.
use crate::session::Owned;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{
    ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, PCWSTR};

/// Adapter interface GUID `{00b41627-04c4-429e-a26e-0265cf50c8fa}`.
const ADAPTER: GUID = GUID::from_u128(0x00b41627_04c4_429e_a26e_0265cf50c8fa);
const IOCTL_ADD: u32 = 0x0022_e004;
const IOCTL_REMOVE: u32 = 0x0022_a008;
const IOCTL_UPDATE: u32 = 0x0022_a00c;
const IOCTL_VERSION: u32 = 0x0022_e010;
/// The driver takes a fixed 32-byte input and returns one DWORD.
const IN_LEN: usize = 32;
const FAILED: u32 = 0xFFFF_FFFF;
const IO_TIMEOUT_MS: u32 = 5000;
const KEEPALIVE: Duration = Duration::from_millis(100);

/// REMOVE takes the display index as a big-endian u16.
fn remove_input(idx: u32) -> [u8; 2] {
    (idx as u16).to_be_bytes()
}

struct Dev(Owned);
// SAFETY: a kernel device handle; the driver serialises IOCTLs and each call uses its own OVERLAPPED.
unsafe impl Sync for Dev {}

impl Dev {
    /// One IOCTL with a 5 s timeout, as the reference header does. Returns the output DWORD.
    fn ioctl(&self, code: u32, input: &[u8]) -> Result<u32, String> {
        let mut inb = [0u8; IN_LEN];
        let n = input.len().min(IN_LEN);
        inb[..n].copy_from_slice(&input[..n]);
        let mut out = 0u32;
        // SAFETY: unnamed manual-reset event, closed below.
        let ev = Owned(
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map_err(|e| e.to_string())?,
        );
        let mut ov = OVERLAPPED {
            hEvent: ev.0,
            ..Default::default()
        };
        // SAFETY: `inb`, `out` and `ov` outlive the call and, on the pending path, the wait or cancel below.
        let r = unsafe {
            DeviceIoControl(
                self.0.0,
                code,
                Some(inb.as_ptr().cast()),
                IN_LEN as u32,
                Some((&mut out as *mut u32).cast()),
                4,
                None,
                Some(&mut ov),
            )
        };
        if let Err(e) = r {
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(e.to_string());
            }
            // SAFETY: live event handle.
            if unsafe { WaitForSingleObject(ev.0, IO_TIMEOUT_MS) } != WAIT_OBJECT_0 {
                // SAFETY: cancel our own pending request, then wait for it to settle so the
                // buffers are no longer referenced when this frame returns.
                unsafe {
                    let _ = CancelIoEx(self.0.0, Some(&ov));
                    let mut n = 0u32;
                    let _ = GetOverlappedResult(self.0.0, &ov, &mut n, true);
                }
                return Err("virtual display driver timed out".into());
            }
            let mut n = 0u32;
            // SAFETY: completed request on this handle.
            unsafe { GetOverlappedResult(self.0.0, &ov, &mut n, false) }
                .map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

/// Open the first present device interface of the Parsec VDD adapter.
fn open_device() -> Result<Dev, String> {
    // SAFETY: valid GUID pointer; the set is destroyed on every path below.
    let set = unsafe {
        SetupDiGetClassDevsW(
            Some(&ADAPTER),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }
    .map_err(|e| e.to_string())?;
    let found = (0..).find_map(|i| {
        let mut data = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: `set` is live and `data.cbSize` is set.
        if unsafe { SetupDiEnumDeviceInterfaces(set, None, &ADAPTER, i, &mut data) }.is_err() {
            return Some(None); // end of the list
        }
        device_path(set, &data)
            .and_then(|p| open_path(&p))
            .map(Some)
    });
    // SAFETY: `set` came from SetupDiGetClassDevsW and is destroyed once.
    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    found
        .flatten()
        .map(|h| Dev(Owned(h)))
        .ok_or_else(|| "Parsec virtual display driver not found (is it installed?)".into())
}

fn device_path(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    data: &SP_DEVICE_INTERFACE_DATA,
) -> Option<Vec<u16>> {
    let mut need = 0u32;
    // SAFETY: size probe; the expected error is ERROR_INSUFFICIENT_BUFFER.
    let _ = unsafe { SetupDiGetDeviceInterfaceDetailW(set, data, None, 0, Some(&mut need), None) };
    if need == 0 {
        return None;
    }
    // u32 elements give the 4-byte alignment the detail struct needs.
    let mut buf = vec![0u32; (need as usize).div_ceil(4)];
    let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
    // SAFETY: `buf` holds `need` bytes; cbSize is the fixed header size the API requires.
    unsafe {
        (*detail).cbSize = if cfg!(target_pointer_width = "64") {
            8
        } else {
            6
        };
        SetupDiGetDeviceInterfaceDetailW(set, data, Some(detail), need, None, None).ok()?;
        // SAFETY: the API wrote a NUL-terminated wide string at DevicePath, inside `buf`.
        let first = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
        let max = (need as usize).saturating_sub(4) / 2;
        let s = std::slice::from_raw_parts(first, max);
        let len = s.iter().position(|&c| c == 0)?;
        let mut v = s[..len].to_vec();
        v.push(0);
        Some(v)
    }
}

fn open_path(path: &[u16]) -> Option<HANDLE> {
    // SAFETY: `path` is NUL-terminated.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .ok()
}

/// A connection to the driver plus the keepalive thread. Displays added through it are removed on drop.
pub struct Vdd {
    dev: Arc<Dev>,
    displays: Arc<Mutex<Vec<u32>>>,
    stop: Arc<AtomicBool>,
    keep: Option<JoinHandle<()>>,
}

impl Vdd {
    pub fn open() -> Result<Vdd, String> {
        let dev = Arc::new(open_device()?);
        let displays = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let keep = {
            let (dev, displays, stop) = (dev.clone(), displays.clone(), stop.clone());
            std::thread::Builder::new()
                .name("vdd-keepalive".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        // Hold the lock across the ping so add/remove never interleave with it.
                        let g = displays.lock().unwrap();
                        if !g.is_empty() {
                            let _ = dev.ioctl(IOCTL_UPDATE, &[]);
                        }
                        drop(g);
                        std::thread::sleep(KEEPALIVE);
                    }
                })
                .map_err(|e| e.to_string())?
        };
        Ok(Vdd {
            dev,
            displays,
            stop,
            keep: Some(keep),
        })
    }

    /// Driver minor version.
    pub fn version(&self) -> Result<u32, String> {
        self.dev.ioctl(IOCTL_VERSION, &[])
    }

    /// Plug in a virtual display; returns its driver index.
    pub fn add(&self) -> Result<u32, String> {
        let mut g = self.displays.lock().unwrap();
        let idx = self.dev.ioctl(IOCTL_ADD, &[])?;
        if idx == FAILED {
            return Err("driver refused to add a display".into());
        }
        g.push(idx);
        let _ = self.dev.ioctl(IOCTL_UPDATE, &[]);
        Ok(idx)
    }

    pub fn remove(&self, idx: u32) -> Result<(), String> {
        let mut g = self.displays.lock().unwrap();
        g.retain(|&i| i != idx);
        self.dev.ioctl(IOCTL_REMOVE, &remove_input(idx))?;
        let _ = self.dev.ioctl(IOCTL_UPDATE, &[]);
        Ok(())
    }

    /// Indexes added through this handle and not yet removed.
    pub fn displays(&self) -> Vec<u32> {
        self.displays.lock().unwrap().clone()
    }
}

impl Drop for Vdd {
    fn drop(&mut self) {
        for i in self.displays() {
            let _ = self.remove(i);
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.keep.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};

    #[test]
    fn remove_index_is_big_endian() {
        assert_eq!(remove_input(1), [0, 1]);
        assert_eq!(remove_input(0x0102), [1, 2]);
    }

    /// Parsec displays attached to the desktop.
    fn parsec_displays() -> usize {
        let mut n = 0;
        for i in 0.. {
            let mut d = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: `d.cb` is set; null device name enumerates adapters.
            if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() {
                break;
            }
            let s = String::from_utf16_lossy(&d.DeviceString);
            // The adapter lists 16 fixed source slots; only plugged displays are attached.
            if s.contains("Parsec") && d.StateFlags.0 & 1 != 0 {
                n += 1;
            }
        }
        n
    }

    /// Needs the Parsec VDD driver and an interactive/SYSTEM session: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn add_and_remove_display() {
        let vdd = Vdd::open().expect("open");
        println!("driver version {:?}", vdd.version());
        let before = parsec_displays();
        let idx = vdd.add().expect("add");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while parsec_displays() <= before && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(parsec_displays() > before, "Parsec display did not appear");
        vdd.remove(idx).expect("remove");
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(parsec_displays(), before);
    }
}
