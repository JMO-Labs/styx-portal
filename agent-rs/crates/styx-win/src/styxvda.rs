//! StyxVDA control (`drivers/styxvda`, protocol in `Common/Include/sudovda-ioctl.h`).
//!
//! Each streaming client gets a display at its exact size. A display belongs to the handle that
//! added it: dropping [`StyxVda`] closes the handle and the driver removes every display it
//! added, so a crashed agent leaves none behind. The driver also removes all displays when no
//! IOCTL arrives for its watchdog period (3 s), so a keepalive thread pings every second.
//!
//! A display offers its own size scaled and rotated a quarter turn, each at its rate and twice
//! it; those switch in place with a mode change. Any other size takes a new display, because
//! Windows reads a monitor's modes once, at arrival.
use crate::devio::Dev;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::LUID;
use windows::core::GUID;

/// Interface `{fcdf1874-76af-4060-8c38-be0adcf6ae09}`.
pub(crate) const INTERFACE: GUID = GUID::from_u128(0xfcdf1874_76af_4060_8c38_be0adcf6ae09);
const fn ctl(function: u32) -> u32 {
    (0x22 << 16) | (function << 2)
}
const IOCTL_ADD: u32 = ctl(0x800);
const IOCTL_REMOVE: u32 = ctl(0x801);
const IOCTL_LIST: u32 = ctl(0x805);
const IOCTL_SET_MODE: u32 = ctl(0x806);
const IOCTL_PING: u32 = ctl(0x888);
const IOCTL_VERSION: u32 = ctl(0x8FF);
const ADD_LEN: usize = 12 + 16 + 14 + 14;
const ADD_OUT_LEN: usize = 12;
const INFO_LEN: usize = 44;
/// The most displays one adapter holds (connector slots in the driver).
const MAX_DISPLAYS: usize = 16;
const KEEPALIVE: Duration = Duration::from_secs(1);
/// The protocol this agent speaks; a driver with another major, or a minor below 5, is refused.
/// 0.6 adds [`StyxVda::set_mode`].
pub const PROTOCOL: (u8, u8) = (0, 6);

/// One virtual display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub guid: GUID,
    pub width: u32,
    pub height: u32,
    /// Refresh in mHz (59940 = 59.94 Hz).
    pub refresh_mhz: u32,
    pub adapter: LUID,
    pub target_id: u32,
    /// Added through this handle.
    pub owned: bool,
}

fn guid_bytes(g: &GUID) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..].copy_from_slice(&g.data4);
    b
}

fn guid_from(b: &[u8]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    )
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// `VIRTUAL_DISPLAY_ADD_PARAMS`: size, refresh (mHz), GUID, then two 14-byte ASCII fields the
/// driver copies and terminates itself.
fn add_params(width: u32, height: u32, refresh_mhz: u32, guid: &GUID, name: &str) -> [u8; ADD_LEN] {
    let mut b = [0u8; ADD_LEN];
    b[0..4].copy_from_slice(&width.to_le_bytes());
    b[4..8].copy_from_slice(&height.to_le_bytes());
    b[8..12].copy_from_slice(&refresh_mhz.to_le_bytes());
    b[12..28].copy_from_slice(&guid_bytes(guid));
    let ascii = |s: &str, out: &mut [u8]| {
        for (o, c) in out.iter_mut().zip(s.bytes().filter(u8::is_ascii_graphic)) {
            *o = c;
        }
    };
    ascii(name, &mut b[28..42]);
    ascii(&format!("{:08X}", guid.data1), &mut b[42..56]);
    b
}

/// `VIRTUAL_DISPLAY_INFO` entries, 44 bytes each.
fn parse_list(b: &[u8]) -> Vec<Display> {
    b.as_chunks::<INFO_LEN>()
        .0
        .iter()
        .map(|e| Display {
            guid: guid_from(&e[0..16]),
            width: u32_at(e, 16),
            height: u32_at(e, 20),
            refresh_mhz: u32_at(e, 24),
            adapter: LUID {
                LowPart: u32_at(e, 28),
                HighPart: u32_at(e, 32) as i32,
            },
            target_id: u32_at(e, 36),
            owned: u32_at(e, 40) != 0,
        })
        .collect()
}

/// A handle to the driver and its keepalive thread.
pub struct StyxVda {
    dev: Arc<Dev>,
    stop: Arc<AtomicBool>,
    keep: Option<JoinHandle<()>>,
}

impl StyxVda {
    /// Open the driver and check it speaks [`PROTOCOL`].
    pub fn open() -> Result<StyxVda, String> {
        let dev = Arc::new(
            Dev::open(&INTERFACE)
                .ok_or("Styx virtual display driver not found (is it installed?)")?,
        );
        let mut v = [0u8; 4];
        dev.call(IOCTL_VERSION, &[], &mut v)?;
        if v[0] != PROTOCOL.0 || v[1] < 5 {
            return Err(format!(
                "Styx virtual display driver speaks {}.{}.{}, the agent {}.{}",
                v[0], v[1], v[2], PROTOCOL.0, PROTOCOL.1
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let keep = {
            let (dev, stop) = (dev.clone(), stop.clone());
            std::thread::Builder::new()
                .name("styxvda-keepalive".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let _ = dev.call(IOCTL_PING, &[], &mut []);
                        std::thread::sleep(KEEPALIVE);
                    }
                })
                .map_err(|e| e.to_string())?
        };
        Ok(StyxVda {
            dev,
            stop,
            keep: Some(keep),
        })
    }

    /// Add a display at exactly `width`x`height` and `refresh_mhz`, named `name` (13 ASCII
    /// characters are kept).
    pub fn add(
        &self,
        width: u32,
        height: u32,
        refresh_mhz: u32,
        name: &str,
    ) -> Result<Display, String> {
        let mut out = [0u8; ADD_OUT_LEN];
        let mut add = |guid: GUID| {
            self.dev
                .call(
                    IOCTL_ADD,
                    &add_params(width, height, refresh_mhz, &guid, name),
                    &mut out,
                )
                .map(|_| guid)
        };
        // The driver refuses an identity that is in use: by another display of this size, or by
        // the agent before this one, whose displays are on their way out.
        let guid = add(identity(width, height, 0))
            .or_else(|_| add(identity(width, height, 1)))
            .or_else(|_| add(GUID::new().map_err(|e| e.to_string())?))?;
        Ok(Display {
            guid,
            width,
            height,
            refresh_mhz,
            adapter: LUID {
                LowPart: u32_at(&out, 0),
                HighPart: u32_at(&out, 4) as i32,
            },
            target_id: u32_at(&out, 8),
            owned: true,
        })
    }

    /// Re-mode an owned display in place: its target modes become those of a display added at
    /// `width`x`height` (protocol 0.6). Windows may still refuse to set the mode; the caller checks.
    pub fn set_mode(&self, d: &Display, width: u32, height: u32) -> Result<(), String> {
        let mut b = [0u8; 28];
        b[..16].copy_from_slice(&guid_bytes(&d.guid));
        b[16..20].copy_from_slice(&width.to_le_bytes());
        b[20..24].copy_from_slice(&height.to_le_bytes());
        b[24..28].copy_from_slice(&d.refresh_mhz.to_le_bytes());
        self.dev.call(IOCTL_SET_MODE, &b, &mut []).map(|_| ())
    }

    pub fn remove(&self, guid: &GUID) -> Result<(), String> {
        self.dev
            .call(IOCTL_REMOVE, &guid_bytes(guid), &mut [])
            .map(|_| ())
    }

    /// Every display the driver holds, whichever handle added it.
    pub fn list(&self) -> Result<Vec<Display>, String> {
        let mut out = [0u8; INFO_LEN * MAX_DISPLAYS];
        let n = self.dev.call(IOCTL_LIST, &[], &mut out)? as usize;
        Ok(parse_list(&out[..n.min(out.len())]))
    }
}

impl Drop for StyxVda {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.keep.take() {
            let _ = h.join();
        }
    }
}

/// The identity of the `nth` display of a size, the same in every session. Windows keeps a layout
/// for each monitor it ever saw, for good, so a new identity per display left one behind with
/// every stream; it also shows a monitor it knows sooner. The EDID serial is the first 32 bits.
fn identity(width: u32, height: u32, nth: u32) -> GUID {
    let serial = (nth << 30) | ((width & 0x7fff) << 15) | (height & 0x7fff);
    GUID::from_u128((u128::from(serial) << 96) | 0x5379_4f0e_9c51_7d2e_88a4_1b00)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_has_the_same_identities_every_time_and_no_other_size_has_them() {
        let all = [
            identity(1920, 1080, 0),
            identity(1920, 1080, 1),
            identity(1080, 1920, 0),
            identity(8192, 8192, 1),
            identity(1, 1, 0),
        ];
        assert_eq!(all[0], identity(1920, 1080, 0));
        let serials: std::collections::HashSet<u32> = all.iter().map(|g| g.data1).collect();
        assert_eq!(serials.len(), all.len());
        assert!(!serials.contains(&0));
    }

    #[test]
    fn ioctl_codes_match_the_driver_header() {
        assert_eq!(IOCTL_ADD, 0x0022_2000);
        assert_eq!(IOCTL_LIST, 0x0022_2014);
        assert_eq!(IOCTL_VERSION, 0x0022_23FC);
    }

    #[test]
    fn guid_bytes_round_trip_in_windows_layout() {
        let g = GUID::from_u128(0x01020304_0506_0708_090a_0b0c0d0e0f10);
        let b = guid_bytes(&g);
        assert_eq!(&b[..8], &[4, 3, 2, 1, 6, 5, 8, 7]);
        assert_eq!(guid_from(&b), g);
    }

    #[test]
    fn add_params_lay_out_the_driver_struct() {
        let g = GUID::from_u128(0xdeadbeef_0000_0000_0000_000000000000);
        let b = add_params(2532, 1170, 120_000, &g, "Styx phone display");
        assert_eq!(u32_at(&b, 0), 2532);
        assert_eq!(u32_at(&b, 8), 120_000);
        assert_eq!(&b[28..42], b"Styxphonedispl");
        assert_eq!(&b[42..50], b"DEADBEEF");
    }

    #[test]
    fn list_entries_parse_and_ignore_a_partial_tail() {
        let mut b = vec![0u8; INFO_LEN * 2 + 7];
        b[16..20].copy_from_slice(&1920u32.to_le_bytes());
        b[40..44].copy_from_slice(&1u32.to_le_bytes());
        let l = parse_list(&b);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].width, 1920);
        assert!(l[0].owned && !l[1].owned);
    }

    /// Needs the StyxVDA driver and an elevated session: `cargo test -p styx-win -- --ignored`.
    #[test]
    #[ignore]
    fn adds_lists_and_removes_a_display_at_an_exact_size() {
        let vda = StyxVda::open().expect("open");
        let d = vda.add(2532, 1170, 120_000, "StyxTest").expect("add");
        assert!(
            vda.add(0, 0, 60_000, "bad").is_err(),
            "out-of-range size must be refused"
        );
        let listed = vda.list().expect("list");
        let mine = listed.iter().find(|x| x.guid == d.guid).expect("listed");
        assert_eq!(
            (mine.width, mine.height, mine.refresh_mhz, mine.owned),
            (2532, 1170, 120_000, true)
        );
        std::thread::sleep(Duration::from_secs(4));
        assert!(
            vda.list().unwrap().iter().any(|x| x.guid == d.guid),
            "keepalive must hold the display"
        );
        vda.remove(&d.guid).expect("remove");
        assert!(!vda.list().unwrap().iter().any(|x| x.guid == d.guid));
        let again = vda.add(1920, 1080, 60_000, "StyxTest").expect("add again");
        drop(vda);
        let other = StyxVda::open().expect("reopen");
        assert!(
            !other.list().unwrap().iter().any(|x| x.guid == again.guid),
            "closing the handle removes its displays"
        );
    }
}
