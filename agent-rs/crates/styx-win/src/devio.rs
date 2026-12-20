//! Device-interface I/O shared by the virtual display drivers: open the first present interface
//! of a class GUID, and issue an overlapped IOCTL bounded by a timeout so a wedged driver can
//! never hang the caller.
use crate::session::Owned;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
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

const IO_TIMEOUT_MS: u32 = 5000;

/// An open device interface.
pub(crate) struct Dev(Owned);
// SAFETY: a kernel device handle; each call uses its own OVERLAPPED and buffers.
unsafe impl Sync for Dev {}

impl Dev {
    /// The first present interface of `class`, opened for overlapped I/O.
    pub(crate) fn open(class: &GUID) -> Option<Dev> {
        // SAFETY: valid GUID pointer; the set is destroyed on every path below.
        let set = unsafe {
            SetupDiGetClassDevsW(
                Some(class),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        }
        .ok()?;
        let found = (0..).find_map(|i| {
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            // SAFETY: `set` is live and `data.cbSize` is set.
            if unsafe { SetupDiEnumDeviceInterfaces(set, None, class, i, &mut data) }.is_err() {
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
        found.flatten().map(|h| Dev(Owned(h)))
    }

    /// One IOCTL with a 5 s timeout. Returns the bytes the driver wrote into `output`.
    pub(crate) fn call(&self, code: u32, input: &[u8], output: &mut [u8]) -> Result<u32, String> {
        // SAFETY: unnamed manual-reset event, closed on drop.
        let ev = Owned(
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map_err(|e| e.to_string())?,
        );
        let mut ov = OVERLAPPED {
            hEvent: ev.0,
            ..Default::default()
        };
        let mut n = 0u32;
        // SAFETY: `input`, `output` and `ov` outlive the call and, on the pending path, the wait
        // or cancel below.
        let r = unsafe {
            DeviceIoControl(
                self.0.0,
                code,
                (!input.is_empty()).then_some(input.as_ptr().cast()),
                input.len() as u32,
                (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
                output.len() as u32,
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
                    let _ = GetOverlappedResult(self.0.0, &ov, &mut n, true);
                }
                return Err("virtual display driver timed out".into());
            }
        }
        // SAFETY: the request on this handle has completed.
        unsafe { GetOverlappedResult(self.0.0, &ov, &mut n, false) }.map_err(|e| e.to_string())?;
        Ok(n)
    }
}

fn device_path(set: HDEVINFO, data: &SP_DEVICE_INTERFACE_DATA) -> Option<Vec<u16>> {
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
