//! Parsec Virtual Display Driver control (protocol: nomi-san/parsec-vdd `core/parsec-vdd.h`).
//!
//! The driver exposes a device interface; displays are plugged with an IOCTL and vanish unless
//! an UPDATE ping arrives regularly, so a keepalive thread pings every 100 ms while any display
//! is plugged. Dropping [`Vdd`] unplugs everything it added.
use crate::devio::Dev;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::GUID;

/// Adapter interface GUID `{00b41627-04c4-429e-a26e-0265cf50c8fa}`.
const ADAPTER: GUID = GUID::from_u128(0x00b41627_04c4_429e_a26e_0265cf50c8fa);
const IOCTL_ADD: u32 = 0x0022_e004;
const IOCTL_REMOVE: u32 = 0x0022_a008;
const IOCTL_UPDATE: u32 = 0x0022_a00c;
const IOCTL_VERSION: u32 = 0x0022_e010;
/// The driver takes a fixed 32-byte input and returns one DWORD.
const IN_LEN: usize = 32;
const FAILED: u32 = 0xFFFF_FFFF;
const KEEPALIVE: Duration = Duration::from_millis(100);

/// REMOVE takes the display index as a big-endian u16.
fn remove_input(idx: u32) -> [u8; 2] {
    (idx as u16).to_be_bytes()
}

/// One Parsec IOCTL: the driver takes a fixed 32-byte input and returns one DWORD.
fn ioctl(dev: &Dev, code: u32, input: &[u8]) -> Result<u32, String> {
    let mut inb = [0u8; IN_LEN];
    let n = input.len().min(IN_LEN);
    inb[..n].copy_from_slice(&input[..n]);
    let mut out = [0u8; 4];
    dev.call(code, &inb, &mut out)?;
    Ok(u32::from_le_bytes(out))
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
        let dev = Arc::new(
            Dev::open(&ADAPTER)
                .ok_or("Parsec virtual display driver not found (is it installed?)")?,
        );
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
                            let _ = ioctl(&dev, IOCTL_UPDATE, &[]);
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
        ioctl(&self.dev, IOCTL_VERSION, &[])
    }

    /// Plug in a virtual display; returns its driver index.
    pub fn add(&self) -> Result<u32, String> {
        let mut g = self.displays.lock().unwrap();
        let idx = ioctl(&self.dev, IOCTL_ADD, &[])?;
        if idx == FAILED {
            return Err("driver refused to add a display".into());
        }
        g.push(idx);
        let _ = ioctl(&self.dev, IOCTL_UPDATE, &[]);
        Ok(idx)
    }

    pub fn remove(&self, idx: u32) -> Result<(), String> {
        let mut g = self.displays.lock().unwrap();
        g.retain(|&i| i != idx);
        ioctl(&self.dev, IOCTL_REMOVE, &remove_input(idx))?;
        let _ = ioctl(&self.dev, IOCTL_UPDATE, &[]);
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
    use windows::core::PCWSTR;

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
