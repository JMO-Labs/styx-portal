//! Mouse movement as the viewer's hand made it.
//!
//! In game mode the browser sends raw mouse deltas, and Windows applies the user's pointer speed
//! and "Enhance pointer precision" to the ones the engine injects: a fast move lands up to four
//! times too far, more so as the page sums the deltas it sends. The input hook therefore holds
//! the live curve flat for as long as a private session lasts. Only the live curve changes, never
//! the user's saved one, and a position the browser sends outside game mode takes no curve.
//!
//! The user's values wait in `pointer.json` until [`restore`].
use crate::platform::state_dir;
use std::ffi::c_void;
use std::path::PathBuf;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETMOUSE, SPI_GETMOUSESPEED, SPI_SETMOUSE, SPI_SETMOUSESPEED,
    SYSTEM_PARAMETERS_INFO_ACTION, SystemParametersInfoW,
};

/// One count moves the pointer one pixel at this speed.
const NATIVE_SPEED: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Curve {
    /// Two thresholds and the acceleration level; level 0 is none.
    accel: [i32; 3],
    /// 1 (slowest) to 20.
    speed: i32,
}

const FLAT: Curve = Curve {
    accel: [0; 3],
    speed: NATIVE_SPEED,
};

impl Curve {
    fn read() -> Result<Curve, String> {
        let mut c = FLAT;
        spi(SPI_GETMOUSE, 0, c.accel.as_mut_ptr().cast())?;
        spi(SPI_GETMOUSESPEED, 0, (&raw mut c.speed).cast())?;
        Ok(c)
    }

    fn apply(mut self) -> Result<(), String> {
        spi(SPI_SETMOUSE, 0, self.accel.as_mut_ptr().cast())?;
        // This one takes the value itself in the pointer argument.
        spi(SPI_SETMOUSESPEED, 0, self.speed as usize as *mut c_void)
    }

    fn is_flat(&self) -> bool {
        self.accel[2] == 0 && self.speed == NATIVE_SPEED
    }

    /// The user's values after `self` was found live: a part that is flat is one held flat
    /// earlier, so `saved` still has the user's.
    fn merged(self, saved: Option<Curve>) -> Curve {
        let Some(saved) = saved else { return self };
        Curve {
            accel: if self.accel[2] == 0 {
                saved.accel
            } else {
                self.accel
            },
            speed: if self.speed == NATIVE_SPEED {
                saved.speed
            } else {
                self.speed
            },
        }
    }
}

fn spi(action: SYSTEM_PARAMETERS_INFO_ACTION, n: u32, value: *mut c_void) -> Result<(), String> {
    // SAFETY: every caller passes what `action` documents: three i32, one i32, or a plain value.
    // No update flag: the user's saved settings are left alone.
    unsafe { SystemParametersInfoW(action, n, Some(value), Default::default()) }
        .map_err(|e| format!("pointer curve: {e}"))
}

/// The user's curve, in the state dir while a session holds it flat.
pub const RECORD: &str = "pointer.json";

fn record_path() -> PathBuf {
    state_dir().join(RECORD)
}

fn saved() -> Option<Curve> {
    let (accel, speed) = serde_json::from_slice(&std::fs::read(record_path()).ok()?).ok()?;
    Some(Curve { accel, speed })
}

/// Make the live curve flat, saving the user's first. Cheap when it is flat already: called
/// again and again, as a sign-in loads the user's curve anew.
pub fn hold_flat() -> Result<(), String> {
    let live = Curve::read()?;
    if live.is_flat() {
        return Ok(());
    }
    let user = live.merged(saved());
    let bytes = serde_json::to_vec(&(user.accel, user.speed)).map_err(|e| e.to_string())?;
    styx_core::fsutil::write_atomic_private(&record_path(), &bytes).map_err(|e| e.to_string())?;
    FLAT.apply()
}

/// Put the user's curve back.
pub fn restore() -> Result<(), String> {
    if let Some(c) = saved() {
        c.apply()?;
    }
    std::fs::remove_file(record_path()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: Curve = Curve {
        accel: [6, 10, 1],
        speed: 14,
    };

    #[test]
    fn a_curve_changed_mid_session_keeps_the_parts_held_flat() {
        assert_eq!(USER.merged(None), USER);
        let precision_back_on = Curve { speed: 10, ..USER };
        assert_eq!(precision_back_on.merged(Some(USER)), USER);
        let slower = Curve { speed: 4, ..FLAT };
        assert_eq!(slower.merged(Some(USER)), Curve { speed: 4, ..USER });
    }

    #[test]
    fn only_no_acceleration_at_native_speed_is_flat() {
        assert!(FLAT.is_flat());
        assert!(!USER.is_flat());
        assert!(!Curve { speed: 11, ..FLAT }.is_flat());
        let thresholds_alone = Curve {
            accel: [6, 10, 0],
            ..FLAT
        };
        assert!(thresholds_alone.is_flat());
    }
}
