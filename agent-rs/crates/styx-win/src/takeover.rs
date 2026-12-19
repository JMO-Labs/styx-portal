//! Local takeover: the console handed back to the person at the machine.
//!
//! While a privacy session runs, the person at the machine sees dark screens and their input is
//! dropped. Ctrl+Alt+Del is theirs to take the machine back: Windows never lets a hook swallow
//! it, and the privacy hook sees the physical Ctrl and Alt (and usually Del) go down before the
//! secure desktop takes the keyboard. A viewer's keys are injected and never count. The hook
//! writes [`signal_path`]; the platform consumes it on its next [`Hold`] check (about once a
//! second while a stream is live), cuts every stream, ends the privacy session (confirmed lock,
//! displays restored), and refuses new streams.
//!
//! An administrator can do the same from the portal ("release to the workstation"). Either hold
//! lasts until the console has been unlocked and locked again (the person signed in, then left)
//! or the portal lets remote streams back in. The hold lives in memory: an agent restart drops it
//! (the restart's own recovery locks the console first).
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Who took the console back.
pub const LOCAL: u8 = 1;
pub const ADMIN: u8 = 2;

/// Written by the privacy hook when it sees a physical Ctrl+Alt+Del.
pub fn signal_path() -> PathBuf {
    crate::platform::state_dir().join("privacy-takeover")
}

/// Consume a pending takeover signal.
pub fn signaled() -> bool {
    std::fs::remove_file(signal_path()).is_ok()
}

/// Whether streams are refused, and why. Cheap to read from async code and under locks.
#[derive(Clone, Default)]
pub struct Hold(Arc<AtomicU8>);

impl Hold {
    /// The close reason a refused viewer is shown.
    pub fn reason(&self) -> Option<&'static str> {
        match self.0.load(Ordering::Relaxed) {
            LOCAL => Some("taken over at the workstation"),
            ADMIN => Some("released to the workstation by an administrator"),
            _ => None,
        }
    }

    /// `"local"` | `"admin"` for the health payload.
    pub fn label(&self) -> Option<&'static str> {
        match self.0.load(Ordering::Relaxed) {
            LOCAL => Some("local"),
            ADMIN => Some("admin"),
            _ => None,
        }
    }

    /// Start holding for `by`; `false` when a hold was already in place.
    pub fn start(&self, by: u8) -> bool {
        self.0
            .compare_exchange(0, by, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    /// Let streams in again; `false` when nothing was held.
    pub fn clear(&self) -> bool {
        self.0.swap(0, Ordering::AcqRel) != 0
    }

    /// On a thread of its own: clear the hold once `locked` has read unlocked and then locked
    /// (the person signed in and left again). Ends early when the hold is cleared elsewhere.
    pub fn release_after_lock_cycle(
        &self,
        locked: impl Fn() -> Option<bool> + Send + 'static,
        poll: Duration,
    ) {
        let hold = self.clone();
        std::thread::spawn(move || {
            let mut seen_unlocked = false;
            while hold.reason().is_some() {
                std::thread::sleep(poll);
                match locked() {
                    Some(false) => seen_unlocked = true,
                    Some(true) if seen_unlocked => {
                        if hold.clear() {
                            tracing::info!("console locked again: remote streams allowed");
                        }
                        return;
                    }
                    _ => {}
                }
            }
        });
    }
}

/// Physical Ctrl and Alt as the privacy hook last saw them.
pub struct Keys {
    ctrl: bool,
    alt: bool,
    /// Tick (ms) at which Ctrl and Alt were both down; `None` once either goes up.
    both_since: Option<u64>,
}

const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_DELETE: u32 = 0x2E;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

/// How long a held Ctrl+Alt counts when the secure desktop then takes the keyboard. Its key-ups
/// go to that desktop, so the hook never sees them.
pub const COMBO_WINDOW_MS: u64 = 5000;

impl Default for Keys {
    fn default() -> Self {
        Self::new()
    }
}

impl Keys {
    pub const fn new() -> Keys {
        Keys {
            ctrl: false,
            alt: false,
            both_since: None,
        }
    }

    /// Track one physical key event at tick `now`; `true` for Del pressed under Ctrl+Alt.
    pub fn key(&mut self, vk: u32, down: bool, now: u64) -> bool {
        match vk {
            VK_CONTROL | VK_LCONTROL | VK_RCONTROL => self.ctrl = down,
            VK_MENU | VK_LMENU | VK_RMENU => self.alt = down,
            VK_DELETE => return down && self.ctrl && self.alt,
            _ => {}
        }
        self.both_since = match (self.ctrl && self.alt, self.both_since) {
            (true, Some(t)) => Some(t),
            (true, None) => Some(now),
            (false, _) => None,
        };
        false
    }

    /// Ctrl and Alt are both down and went down less than [`COMBO_WINDOW_MS`] before `now`.
    pub fn combo_recent(&self, now: u64) -> bool {
        self.both_since
            .is_some_and(|t| now.saturating_sub(t) < COMBO_WINDOW_MS)
    }
}

/// Whether the desktop receiving input is the user's `Default` one. `false` while the secure
/// desktop (Ctrl+Alt+Del, lock, UAC) has it, including when it cannot even be opened.
pub fn input_on_default_desktop() -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
        OpenInputDesktop, UOI_NAME,
    };
    // SAFETY: read-only open of the input desktop; closed below.
    let Ok(desk) =
        (unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) })
    else {
        return false;
    };
    let mut buf = [0u16; 64];
    let mut needed = 0u32;
    // SAFETY: `buf` is valid for its byte length; the name is NUL-terminated within it.
    let ok = unsafe {
        GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            Some(&mut needed),
        )
    }
    .is_ok();
    // SAFETY: `desk` came from OpenInputDesktop and is closed once.
    let _ = unsafe { CloseDesktop(desk) };
    let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
    ok && String::from_utf16_lossy(&buf[..len]).eq_ignore_ascii_case("Default")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn del_under_ctrl_alt_is_a_takeover_and_alone_is_not() {
        let mut k = Keys::new();
        assert!(!k.key(VK_DELETE, true, 0));
        k.key(VK_LCONTROL, true, 0);
        assert!(!k.key(VK_DELETE, true, 1), "Ctrl+Del is not Ctrl+Alt+Del");
        k.key(VK_RMENU, true, 2);
        assert!(k.key(VK_DELETE, true, 3));
        assert!(
            !k.key(VK_DELETE, false, 4),
            "the key-up does not count again"
        );
    }

    #[test]
    fn a_held_ctrl_alt_counts_only_for_a_short_window() {
        let mut k = Keys::new();
        k.key(VK_CONTROL, true, 100);
        assert!(!k.combo_recent(200));
        k.key(VK_MENU, true, 300);
        assert!(k.combo_recent(300 + COMBO_WINDOW_MS - 1));
        assert!(!k.combo_recent(300 + COMBO_WINDOW_MS));
        k.key(VK_MENU, false, 400);
        assert!(!k.combo_recent(450));
    }

    #[test]
    fn a_hold_is_taken_once_and_cleared_once() {
        let h = Hold::default();
        assert_eq!(h.reason(), None);
        assert!(h.start(LOCAL));
        assert!(!h.start(ADMIN), "the first taker keeps it");
        assert_eq!(h.label(), Some("local"));
        assert!(h.clear());
        assert!(!h.clear());
    }

    #[test]
    fn the_hold_ends_after_the_console_is_unlocked_and_locked_again() {
        let h = Hold::default();
        h.start(ADMIN);
        let reads = Arc::new(std::sync::Mutex::new(vec![
            Some(true),
            Some(false),
            Some(false),
            Some(true),
        ]));
        let r = reads.clone();
        h.release_after_lock_cycle(
            move || {
                let mut v = r.lock().unwrap();
                if v.is_empty() {
                    Some(true)
                } else {
                    v.remove(0)
                }
            },
            Duration::from_millis(5),
        );
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while h.reason().is_some() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(h.reason(), None);
        assert!(
            reads.lock().unwrap().is_empty(),
            "locked-only reads did not end it early"
        );
    }
}
