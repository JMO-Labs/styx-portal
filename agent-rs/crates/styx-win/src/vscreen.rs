//! The stream's screen on the Styx virtual display driver: one display at the controlling
//! page's exact size, shown alone while privacy mode holds the physical screens dark.
//!
//! A display offers its own size scaled and turned a quarter (and the driver's stock sizes); the
//! engine switches among those in place. Any other size gets a new display, made before the old
//! one is removed so the desktop never falls back to a physical screen: add, show it alone,
//! then remove the old. Dropping the screen closes the driver handle, and the driver removes
//! the display.
use crate::display::{Helper, size_path, target_path};
use crate::styxvda::{Display, StyxVda};
use std::time::{Duration, Instant};

/// Largest side a page may ask for; the driver's widest stock mode fits.
pub const MAX_SIDE: u32 = 8192;

/// A size the driver can make: both sides in `1..=MAX_SIDE`.
pub fn sane((w, h): (u32, u32)) -> bool {
    (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)
}

/// A swap that failed. `Exposed`: the old display is gone and the new one could not be shown
/// alone, so Windows may have extended the desktop onto the physical screens.
#[derive(Debug)]
pub enum SwapError {
    Kept(String),
    Exposed(String),
}

/// Dark displays kept for a return to their size; past this the oldest is removed. Removing one
/// mid-stream makes Windows re-extend onto every connected screen for a moment (the physical
/// ones too), so the cap sits high: the driver allows 10, leaving room for a shown display and
/// a second screen. All spares go when the stream ends.
const SPARES: usize = 7;

/// Used before any page has reported its size.
pub const DEFAULT_SIZE: (u32, u32) = (1920, 1080);
/// Scale factors the driver offers each display at (`mode_scale_factors` in the driver).
const SCALES: [u32; 5] = [100, 50, 75, 125, 150];
/// Sizes the driver offers every display (`s_DefaultModes`).
const STOCK: [(u32, u32); 10] = [
    (800, 600),
    (1280, 720),
    (1366, 768),
    (1920, 1080),
    (2560, 1440),
    (2880, 1600),
    (3664, 1920),
    (3840, 2160),
    (4128, 2208),
    (7320, 3142),
];

/// Whether a display made at `made` offers `size` as a mode, so the engine can switch to it in
/// place. A turned size is not offered: Windows reaches it only by rotating the output, which a
/// plain mode set does not do, so a turned page gets (or reuses) a display made portrait.
pub fn offers(made: (u32, u32), size: (u32, u32)) -> bool {
    let (w, h) = made;
    STOCK.contains(&size) || SCALES.iter().any(|f| size == (w * f / 100, h * f / 100))
}

pub struct Screen {
    /// None while a restarted driver is not back: the dead handle is closed so Windows can
    /// restart the device, which it does not do while a handle is open.
    vda: Option<StyxVda>,
    helper: Helper,
    shown: Display,
    /// Displays made for earlier sizes, connected but dark, oldest first.
    spare: Vec<Display>,
    /// The second screen a `#display2` page streams, extended beside `shown`, and when that
    /// page last reported its size.
    second: Option<(Display, Instant)>,
    /// When the driver's device was last restarted for not opening.
    revived: Option<Instant>,
}

/// A second screen whose page has not reported its size for this long is closed (its page
/// reports every 10 s while open).
const SECOND_GONE: Duration = Duration::from_secs(30);
/// The device is restarted at most this often: a driver that keeps crashing is not hammered.
const REVIVE_EVERY: Duration = Duration::from_secs(60);

impl Screen {
    /// Open the driver, save the layout (privacy mode's record), add a display at `size` and
    /// `hz`, and show it alone.
    pub fn start(size: (u32, u32), hz: u32) -> Result<Screen, String> {
        let vda = StyxVda::open()?;
        let mut helper = Helper::start()?;
        helper.run("snapshot")?;
        // A dark standby for a second screen, added now while the switch is under way: a display
        // that arrives mid-stream makes Windows extend the desktop onto every screen, physical
        // ones too, before the guard can put it right; a standby is only shown and resized.
        let standby = vda.add(DEFAULT_SIZE.0, DEFAULT_SIZE.1, hz * 1000, "Styx");
        if let Err(e) = &standby {
            tracing::warn!("no standby display for a second screen: {e}");
        }
        let shown = add_and_show(&vda, &mut helper, size, hz)?;
        Ok(Screen {
            vda: Some(vda),
            helper,
            shown,
            spare: standby.into_iter().collect(),
            second: None,
            revived: None,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.shown.width, self.shown.height)
    }

    /// Give the stream `size`: nothing when the shown display offers it (the engine sets it in
    /// place); else show a display that does (`true`): a spare kept from an earlier size, or a
    /// new one. The display it replaces stays connected but dark: removing a display makes
    /// Windows re-extend onto the physical screens for a moment, which the engine follows and
    /// the stream drops. Spares go when the screen is dropped (privacy end), or past [`SPARES`].
    pub fn resize(&mut self, size: (u32, u32), hz: u32) -> Result<bool, SwapError> {
        if !sane(size) {
            return Err(SwapError::Kept(format!("{size:?} is out of range")));
        }
        if offers(self.size(), size) {
            return Ok(false);
        }
        let t = std::time::Instant::now();
        // In place first: the driver offers the size on the shown display and Windows is held
        // to it, so nothing is switched and the engine finds the mode already set. The mode-list
        // update makes Windows re-commit its saved layout, which `show` saved as this display
        // alone (`topology`), so the physical screens stay dark.
        match self.remode(size, false) {
            Ok(()) => {
                tracing::info!(
                    ms = t.elapsed().as_millis() as u64,
                    "display resized in place"
                );
                return Ok(false);
            }
            Err(e) => tracing::info!("in-place resize refused ({e}); switching displays"),
        }
        let next = match self
            .spare
            .iter()
            .position(|d| offers((d.width, d.height), size))
        {
            Some(i) => self.spare.remove(i),
            None => self
                .vda()
                .map_err(SwapError::Kept)?
                .add(size.0, size.1, hz * 1000, "Styx")
                .map_err(SwapError::Kept)?,
        };
        if let Err(e) = show(
            &mut self.helper,
            &next,
            self.second.as_ref().map(|(d, _)| d),
        ) {
            // Back to the display that was shown; `next` waits as a spare.
            self.spare.push(next);
            let _ = show(
                &mut self.helper,
                &self.shown,
                self.second.as_ref().map(|(d, _)| d),
            );
            self.evict()?;
            return Err(SwapError::Kept(e));
        }
        let old = std::mem::replace(&mut self.shown, next);
        self.spare.push(old);
        let r = self.evict();
        tracing::info!(
            ms = t.elapsed().as_millis() as u64,
            spares = self.spare.len(),
            "display switch"
        );
        r.map(|()| true)
    }
}

impl Screen {
    /// Resize the shown display in place: the driver re-modes it (protocol 0.6) and the console
    /// helper sets and holds the size. On failure the display goes back to its old mode.
    /// Resize the stream's display, or the second screen, in place (same display, same id).
    fn remode(&mut self, size: (u32, u32), second: bool) -> Result<(), String> {
        let d = match (second, &self.second) {
            (false, _) => self.shown,
            (true, Some((d, _))) => *d,
            (true, None) => return Err("no second screen".into()),
        };
        let old = (d.width, d.height);
        self.vda()?.set_mode(&d, size.0, size.1)?;
        let rec = (
            d.adapter.LowPart,
            d.adapter.HighPart,
            d.target_id,
            size.0,
            size.1,
        );
        let bytes = serde_json::to_vec(&rec).map_err(|e| e.to_string())?;
        styx_core::fsutil::write_atomic_private(&size_path(), &bytes).map_err(|e| e.to_string())?;
        if let Err(e) = self.helper.run("virtual-size") {
            if let Ok(v) = self.vda() {
                let _ = v.set_mode(&d, old.0, old.1);
            }
            return Err(e);
        }
        match self.second.as_mut() {
            Some((s, seen)) if second => ((s.width, s.height), *seen) = (size, Instant::now()),
            _ => (self.shown.width, self.shown.height) = size,
        }
        Ok(())
    }

    /// Every path that keeps a spare ends here: past [`SPARES`] the oldest go (rare), and
    /// Windows' re-extend after a removal is undone at once.
    fn evict(&mut self) -> Result<(), SwapError> {
        if self.spare.len() <= SPARES {
            return Ok(());
        }
        while self.spare.len() > SPARES {
            let gone = self.spare.remove(0);
            if let Ok(v) = self.vda() {
                let _ = v.remove(&gone.guid);
            }
        }
        let second = self.second.as_ref().map(|(d, _)| d);
        show(&mut self.helper, &self.shown, second)
            .or_else(|first| {
                tracing::warn!("re-show failed ({first}); restarting the helper");
                self.helper = Helper::start()?;
                show(&mut self.helper, &self.shown, second)
            })
            .map_err(SwapError::Exposed)
    }

    /// Show the display alone again if Windows has brought other displays back: it re-applies
    /// its saved layout for the displays present some time after a display arrives or leaves,
    /// which can land after a swap's own re-show (seen on NVIDIA). Applies nothing when the
    /// layout is right. The target file still names `shown`: every show writes it first.
    ///
    /// A display the driver no longer holds means the driver restarted (a crash ends every
    /// display it had and voids the handle): open it again and show a fresh display at the
    /// shown size.
    /// `Exposed` only where a closing second screen left the stream's display not shown alone;
    /// every other failure is `Kept`, retried by the guard before it fails to locked.
    pub fn enforce(&mut self) -> Result<(), SwapError> {
        if !self.driver_holds_shown() {
            return self.rebuild().map_err(SwapError::Kept);
        }
        if self
            .second
            .as_ref()
            .is_some_and(|(_, seen)| seen.elapsed() > SECOND_GONE)
        {
            return self.close_second();
        }
        self.helper
            .run("virtual-target")
            .or_else(|first| {
                tracing::warn!("display guard: {first}; restarting the helper");
                self.helper = Helper::start()?;
                self.helper.run("virtual-target")
            })
            .map_err(SwapError::Kept)
    }

    fn driver_holds_shown(&self) -> bool {
        self.vda.as_ref().is_some_and(|v| {
            v.list()
                .is_ok_and(|all| all.iter().any(|d| d.guid == self.shown.guid))
        })
    }

    fn vda(&self) -> Result<&StyxVda, String> {
        self.vda
            .as_ref()
            .ok_or_else(|| "the display driver is restarting".to_string())
    }

    /// Reopen the driver after it restarted and show a new display at the shown size. The
    /// spares went with the old driver instance.
    fn rebuild(&mut self) -> Result<(), String> {
        let t = std::time::Instant::now();
        let (size, hz) = (self.size(), self.shown.refresh_mhz / 1000);
        self.vda = None;
        let vda = StyxVda::open().or_else(|e| self.revive(e))?;
        let shown = add_and_show(&vda, &mut self.helper, size, hz)?;
        (self.vda, self.shown) = (Some(vda), shown);
        self.spare.clear();
        self.second = None;
        tracing::warn!(
            ms = t.elapsed().as_millis() as u64,
            "display driver restarted; the stream's display was made again"
        );
        Ok(())
    }
}

impl Screen {
    /// The driver will not open: Windows gives up on a host that crashed a few times in a row.
    /// Restart the device, at most once a minute, and open it again.
    fn revive(&mut self, why: String) -> Result<StyxVda, String> {
        if self.revived.is_some_and(|t| t.elapsed() < REVIVE_EVERY) {
            return Err(why);
        }
        self.revived = Some(Instant::now());
        tracing::warn!("display driver will not open ({why}); restarting its device");
        crate::driver::restart()?;
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match StyxVda::open() {
                Ok(v) => return Ok(v),
                Err(e) if Instant::now() > until => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }

    /// The `#display2` page asked for `size` (its periodic report included): extend the
    /// desktop onto a display of that size beside the stream's, kept dark when the page goes.
    /// Nothing changes when the second screen already offers the size (the engine sets it in
    /// place, or the driver resizes it); `true` when a display was made or switched for it.
    pub fn second_screen(&mut self, size: (u32, u32), hz: u32) -> Result<bool, String> {
        if !sane(size) {
            return Err(format!("{size:?} is out of range"));
        }
        if let Some((d, seen)) = self.second.as_mut()
            && offers((d.width, d.height), size)
        {
            *seen = Instant::now();
            return Ok(false);
        }
        // In place first, as for the stream's display: the second screen keeps its id, so
        // Windows recalls the layout saved for this set of displays (physical screens dark).
        if self.second.is_some() {
            match self.remode(size, true) {
                Ok(()) => {
                    tracing::info!(?size, "second screen resized in place");
                    return Ok(false);
                }
                Err(e) => tracing::info!("second screen in-place resize refused ({e})"),
            }
        }
        // A spare at the size, else the newest spare resized in place once shown (no display
        // arrives mid-stream, see `start`), else a new display.
        let (next, resize) = match self
            .spare
            .iter()
            .position(|d| offers((d.width, d.height), size))
        {
            Some(i) => (self.spare.remove(i), false),
            None => match self.spare.pop() {
                Some(d) => (d, true),
                None => (self.vda()?.add(size.0, size.1, hz * 1000, "Styx")?, false),
            },
        };
        if let Err(e) = show(&mut self.helper, &self.shown, Some(&next)) {
            self.spare.push(next);
            let _ = show(
                &mut self.helper,
                &self.shown,
                self.second.as_ref().map(|(d, _)| d),
            );
            return Err(e);
        }
        if let Some((old, _)) = self.second.replace((next, Instant::now())) {
            self.spare.push(old);
        }
        if resize && let Err(e) = self.remode(size, true) {
            tracing::warn!("second screen shown at {}x{}: {e}", next.width, next.height);
        }
        self.evict().map_err(|e| format!("{e:?}"))?;
        tracing::info!(?size, "second screen shown");
        Ok(true)
    }

    /// The second screen's page is gone: its display goes dark and waits as a spare.
    /// `Exposed` when the stream's display could not be shown alone again, so the layout
    /// Windows falls back to may light the physical screens.
    pub fn close_second(&mut self) -> Result<(), SwapError> {
        let Some((d, _)) = self.second.take() else {
            return Ok(());
        };
        self.spare.push(d);
        tracing::info!("second screen closed");
        show(&mut self.helper, &self.shown, None)
            .or_else(|first| {
                tracing::warn!("show alone failed ({first}); restarting the helper");
                self.helper = Helper::start()?;
                show(&mut self.helper, &self.shown, None)
            })
            .map_err(SwapError::Exposed)?;
        // Its windows would stay where no display is (`gather`).
        if let Err(e) = self.helper.run("gather") {
            tracing::warn!("windows of the second screen: {e}");
        }
        self.evict()
    }
}

fn add_and_show(
    vda: &StyxVda,
    helper: &mut Helper,
    (w, h): (u32, u32),
    hz: u32,
) -> Result<Display, String> {
    let d = vda.add(w, h, hz * 1000, "Styx")?;
    match show(helper, &d, None) {
        Ok(()) => Ok(d),
        Err(e) => {
            let _ = vda.remove(&d.guid);
            Err(e)
        }
    }
}

/// When a display was last shown: Windows may re-apply its saved layout, extending the desktop
/// back onto the spares, some time after a display arrives, so the guard watches closely then.
static SHOWN_AT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// How long after a show the guard checks at [`SETTLE_POLL`] rather than once a second.
const SETTLE: Duration = Duration::from_secs(2);
pub const SETTLE_POLL: Duration = Duration::from_millis(100);

/// Whether a display was shown within [`SETTLE`]: a stray layout then is put right at once,
/// before the engine reads the desktop at a size nobody asked for.
pub fn settling() -> bool {
    SHOWN_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|t| t.elapsed() < SETTLE)
}

/// Make `d`, and `second` beside it, the only active displays.
fn show(helper: &mut Helper, d: &Display, second: Option<&Display>) -> Result<(), String> {
    *SHOWN_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    let ids: Vec<u32> = std::iter::once(d.target_id)
        .chain(second.map(|s| s.target_id))
        .collect();
    let target = (d.adapter.LowPart, d.adapter.HighPart, ids);
    let bytes = serde_json::to_vec(&target).map_err(|e| e.to_string())?;
    styx_core::fsutil::write_atomic_private(&target_path(), &bytes).map_err(|e| e.to_string())?;
    helper.run("virtual-target")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_offers_its_scaled_and_turned_sizes_and_the_stock_ones() {
        let made = (2532, 1170);
        assert!(offers(made, (2532, 1170)));
        assert!(
            !offers(made, (1170, 2532)),
            "turned: a display made portrait"
        );
        assert!(offers(made, (1266, 585)), "50%");
        assert!(offers(made, (1899, 877)), "75%, integer division");
        assert!(offers(made, (1920, 1080)), "stock");
        assert!(!offers(made, (2466, 1278)));
        assert!(!offers(made, (1170, 2531)));
    }
}
