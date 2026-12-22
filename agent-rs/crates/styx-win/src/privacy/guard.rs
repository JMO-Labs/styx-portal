//! The display guard: keeps the stream's display the only active one while privacy mode holds.
use super::{Privacy, run_helper};
use crate::vscreen::SwapError;
use std::time::{Duration, Instant};

impl Privacy {
    /// While privacy mode holds a Styx display, check every 250 ms that it is still the only
    /// active display and show it alone again if not (see
    /// [`crate::vscreen::Screen::enforce`]); the Parsec fallback is checked once a second.
    pub fn guard(me: std::sync::Arc<Self>) {
        // A failing check can block for seconds while it holds the state; backing off leaves
        // the lock to a local takeover, the portal's end and a service stop.
        std::thread::spawn(move || {
            let (mut failures, mut tick) = (0u32, 0u32);
            loop {
                tick = tick.wrapping_add(1);
                // Slept in slices so a display just shown is checked within one: Windows can
                // re-extend the desktop onto the spares moments after a switch.
                let (t, wait) = (
                    Instant::now(),
                    Duration::from_millis(250 << failures.min(7)),
                );
                while t.elapsed() < wait {
                    std::thread::sleep(crate::vscreen::SETTLE_POLL);
                    if failures == 0 && crate::vscreen::settling() {
                        break;
                    }
                }
                let mut st = me.state();
                if !st.active {
                    failures = 0;
                    continue;
                }
                let parsec = st.parsec;
                let r = match (st.screen.as_mut(), parsec) {
                    (Some(screen), _) => screen.enforce(),
                    // The Parsec fallback has no handle to poll: its helper re-applies the layout
                    // only when it drifted. ponytail: one helper process a second, a persistent
                    // helper like the Styx path's if this fallback ever matters.
                    (None, Some(op)) if tick % 4 == 0 => run_helper(op).map_err(SwapError::Kept),
                    _ => continue,
                };
                match r {
                    Ok(()) => failures = 0,
                    // Known to show the physical screens: no retries first.
                    Err(SwapError::Exposed(e)) => {
                        failures = 3;
                        Self::fail(&mut st, "keep the physical screens dark", e);
                        if let Err(l) = (me.ops.lock)() {
                            tracing::error!("privacy mode: cannot lock: {l}");
                        }
                    }
                    Err(SwapError::Kept(e)) => {
                        failures += 1;
                        Self::fail(&mut st, "keep the virtual display alone", e);
                        // The session may be on the physical screens: lock it, once.
                        if failures == 3
                            && let Err(l) = (me.ops.lock)()
                        {
                            tracing::error!("privacy mode: cannot lock: {l}");
                        }
                    }
                }
            }
        });
    }
}
