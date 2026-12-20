//! The stream's screen on the Styx virtual display driver: one display at the controlling
//! page's exact size, shown alone while privacy mode holds the physical screens dark.
//!
//! A display offers its own size scaled and turned a quarter (and the driver's stock sizes); the
//! engine switches among those in place. Any other size gets a new display, made before the old
//! one is removed so the desktop never falls back to a physical screen: add, show it alone,
//! then remove the old. Dropping the screen closes the driver handle, and the driver removes
//! the display.
use crate::display::{Helper, target_path};
use crate::styxvda::{Display, StyxVda};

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
/// place.
pub fn offers(made: (u32, u32), size: (u32, u32)) -> bool {
    let (w, h) = made;
    size == (h, w)
        || STOCK.contains(&size)
        || SCALES.iter().any(|f| size == (w * f / 100, h * f / 100))
}

pub struct Screen {
    vda: StyxVda,
    helper: Helper,
    shown: Display,
}

impl Screen {
    /// Open the driver, save the layout (privacy mode's record), add a display at `size` and
    /// `hz`, and show it alone.
    pub fn start(size: (u32, u32), hz: u32) -> Result<Screen, String> {
        let vda = StyxVda::open()?;
        let mut helper = Helper::start()?;
        helper.run("snapshot")?;
        let shown = add_and_show(&vda, &mut helper, size, hz)?;
        Ok(Screen { vda, helper, shown })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.shown.width, self.shown.height)
    }

    /// Give the stream `size`: nothing when the display offers it (the engine sets it in place),
    /// else a new display, shown before the old one is removed (`true`).
    pub fn resize(&mut self, size: (u32, u32), hz: u32) -> Result<bool, SwapError> {
        if !sane(size) {
            return Err(SwapError::Kept(format!("{size:?} is out of range")));
        }
        if offers(self.size(), size) {
            return Ok(false);
        }
        let t = std::time::Instant::now();
        let next = self
            .vda
            .add(size.0, size.1, hz * 1000, "Styx")
            .map_err(SwapError::Kept)?;
        let added = t.elapsed().as_millis() as u64;
        if let Err(e) = show(&mut self.helper, &next) {
            let _ = self.vda.remove(&next.guid);
            return Err(SwapError::Kept(e));
        }
        let shown = t.elapsed().as_millis() as u64;
        let old = std::mem::replace(&mut self.shown, next);
        // The new display is shown alone: a failed remove leaves the old one dark, not exposed.
        self.vda.remove(&old.guid).map_err(SwapError::Kept)?;
        let removed = t.elapsed().as_millis() as u64;
        // A display leaving makes Windows apply the layout it keeps for the displays that
        // remain, which extends onto the physical screens: show the new one alone again,
        // through a fresh helper if this one is gone.
        let r = show(&mut self.helper, &self.shown)
            .or_else(|first| {
                tracing::warn!("re-show failed ({first}); restarting the helper");
                self.helper = Helper::start()?;
                show(&mut self.helper, &self.shown)
            })
            .map_err(SwapError::Exposed);
        tracing::info!(
            added,
            shown,
            removed,
            reshown = t.elapsed().as_millis() as u64,
            "display swap"
        );
        r.map(|()| true)
    }
}

impl Screen {
    /// Show the display alone again if Windows has brought other displays back: it re-applies
    /// its saved layout for the displays present some time after a display arrives or leaves,
    /// which can land after a swap's own re-show (seen on NVIDIA). Applies nothing when the
    /// layout is right. The target file still names `shown`: every show writes it first.
    pub fn enforce(&mut self) -> Result<(), String> {
        self.helper.run("virtual-target").or_else(|first| {
            tracing::warn!("display guard: {first}; restarting the helper");
            self.helper = Helper::start()?;
            self.helper.run("virtual-target")
        })
    }
}

fn add_and_show(
    vda: &StyxVda,
    helper: &mut Helper,
    (w, h): (u32, u32),
    hz: u32,
) -> Result<Display, String> {
    let d = vda.add(w, h, hz * 1000, "Styx")?;
    match show(helper, &d) {
        Ok(()) => Ok(d),
        Err(e) => {
            let _ = vda.remove(&d.guid);
            Err(e)
        }
    }
}

/// Make `d` the only active display.
fn show(helper: &mut Helper, d: &Display) -> Result<(), String> {
    let target = (d.adapter.LowPart, d.adapter.HighPart, d.target_id);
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
        assert!(offers(made, (1170, 2532)), "rotated");
        assert!(offers(made, (1266, 585)), "50%");
        assert!(offers(made, (1899, 877)), "75%, integer division");
        assert!(offers(made, (1920, 1080)), "stock");
        assert!(!offers(made, (2466, 1278)));
        assert!(!offers(made, (1170, 2531)));
    }
}
