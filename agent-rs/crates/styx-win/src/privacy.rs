//! Privacy mode: while someone streams, the physical screens are dark, the local keyboard and
//! mouse are ignored, and when the stream ends the console is locked and everything is put back.
//!
//! Rule: fail to locked. The screens are only restored onto a session that is *confirmed* locked,
//! and the input hook stays until then. If the lock can't be confirmed, the virtual-only layout and
//! the hook stay in place and health reports `degraded`.
//!
//! Crash safety, two fixed files in the secured state dir:
//! * `privacy-active` (marker): written before any step, deleted only after a confirmed lock.
//! * `privacy.json`: the saved display layout, written by the console-session helper.
//!
//! [`Privacy::recover`] (before the first engine start) locks if the marker exists, then restores
//! the layout if there is one, then deletes both.
//!
//! Any other failed step is logged and reported as `degraded`; the remaining steps still run
//! (blocked input is useful even if the screen can't be blanked, and vice versa).
use crate::display::run_helper;
use crate::launch::{WinProcess, spawn_as_console_user, spawn_in_console_persistent};
use crate::session::console_locked;
use crate::vdd::Vdd;
use crate::vscreen::{DEFAULT_SIZE, Screen, SwapError, sane};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use styx_core::platform::{EngineProcess, EngineSpec};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

const MARKER: &str = "privacy-active";
const RECORD: &str = "privacy.json";
/// The size and refresh the last page asked for.
const WANT: &str = "viewport.json";
const LOCK_CONFIRM: Duration = Duration::from_secs(3);

type Step = Box<dyn Fn() -> Result<(), String> + Send + Sync>;
/// A step on the state dir.
type DirStep<T> = Box<dyn Fn(&Path) -> Result<T, String> + Send + Sync>;

/// Fixed path of the "a privacy session is (or was) active" marker. The hook watches it.
pub fn marker_path() -> PathBuf {
    crate::platform::state_dir().join(MARKER)
}

/// The two side effects whose *order* matters, as a seam so the order can be tested.
pub struct Ops {
    /// Lock the console and confirm it took effect.
    pub lock: Step,
    /// Put the saved display layout back.
    pub restore: Step,
    /// Mute the PC's speakers, saving their state in the given dir ([`crate::audio`]).
    pub mute: DirStep<usize>,
    /// Put the speakers' saved state back.
    pub unmute: DirStep<()>,
}

impl Ops {
    fn real() -> Ops {
        Ops {
            lock: Box::new(lock_confirmed),
            restore: Box::new(|| run_helper("restore")),
            mute: Box::new(crate::audio::mute_local),
            unmute: Box::new(crate::audio::restore),
        }
    }
}

#[derive(Default)]
struct State {
    active: bool,
    /// The lock could not be confirmed at stream end: hook + virtual layout stay, retried by `status`.
    end_pending: bool,
    /// First failure of the current/last session; `None` = all steps worked.
    problem: Option<String>,
    vdd: Option<Vdd>,
    /// The stream's own Styx display, preferred over Parsec where the driver is installed.
    screen: Option<Screen>,
    hook: Option<WinProcess>,
    /// Bumped by every viewer arrival and departure: a departure's grace timer ends the session
    /// only if nothing happened since ([`Privacy::left`], [`Privacy::end_if_still_gone`]).
    seen: u64,
    /// Parsec opened at least once: a later miss is an adapter re-enumerating, worth a wait.
    parsec_seen: bool,
}

pub struct Privacy {
    dir: PathBuf,
    enabled: AtomicBool,
    ops: Ops,
    st: Mutex<State>,
    /// The size and refresh the controlling page last asked for.
    want: Mutex<((u32, u32), u32)>,
}

impl Privacy {
    pub fn new(state_dir: PathBuf) -> Self {
        Self::with_ops(state_dir, Ops::real())
    }

    pub fn with_ops(state_dir: PathBuf, ops: Ops) -> Self {
        // The last page's size survives an agent restart, so its next connect is native.
        let want = std::fs::read(state_dir.join(WANT))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|&(size, hz): &((u32, u32), u32)| sane(size) && (1..=500).contains(&hz))
            .unwrap_or((DEFAULT_SIZE, 60));
        Privacy {
            dir: state_dir,
            enabled: AtomicBool::new(true),
            ops,
            st: Mutex::new(State::default()),
            want: Mutex::new(want),
        }
    }

    /// The controlling page asked for `size` at `hz`: the next privacy start makes its display at
    /// that size, and a running one follows it. A size superseded while this call waited for the
    /// state is left to the call that superseded it, so a drag-resize settles on its last size.
    /// `true` when a new display took the size.
    pub fn viewport(&self, size: (u32, u32), hz: u32) -> bool {
        if !sane(size) || !(1..=500).contains(&hz) {
            return false;
        }
        let want = (size, hz);
        *self.want.lock().unwrap_or_else(|e| e.into_inner()) = want;
        if let Ok(b) = serde_json::to_vec(&want) {
            let _ = styx_core::fsutil::write_atomic_private(&self.dir.join(WANT), &b);
        }
        let mut st = self.state();
        if *self.want.lock().unwrap_or_else(|e| e.into_inner()) != want {
            return false;
        }
        let Some(screen) = st.screen.as_mut() else {
            return false;
        };
        let (from, t) = (screen.size(), Instant::now());
        match screen.resize(size, hz) {
            Ok(replaced) => {
                if replaced {
                    tracing::info!(
                        from = ?from,
                        to = ?size,
                        ms = t.elapsed().as_millis() as u64,
                        "virtual display follows the page"
                    );
                }
                replaced
            }
            Err(SwapError::Kept(e)) => {
                tracing::warn!("virtual display cannot take {size:?}: {e}");
                false
            }
            // Fail to locked: the physical screens may show the session.
            Err(SwapError::Exposed(e)) => {
                Self::fail(&mut st, "keep the physical screens dark", &e);
                if let Err(l) = (self.ops.lock)() {
                    tracing::error!("privacy mode: cannot lock after a failed swap: {l}");
                }
                false
            }
        }
    }

    /// A second-screen page asked for `size`, or repeated it while open: the stream's screen
    /// extends onto a display of that size. Only while privacy mode streams its own display.
    pub fn second_screen(&self, size: (u32, u32), hz: u32) -> bool {
        let mut st = self.state();
        let Some(screen) = st.screen.as_mut() else {
            return false;
        };
        match screen.second_screen(size, hz) {
            Ok(made) => made,
            Err(e) => {
                tracing::warn!("second screen cannot take {size:?}: {e}");
                false
            }
        }
    }

    /// The portal's `privacy_mode` setting (absent = on).
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn marker(&self) -> PathBuf {
        self.dir.join(MARKER)
    }

    fn record(&self) -> PathBuf {
        self.dir.join(RECORD)
    }

    /// `"ok"` | `"degraded"` | `"off"` for the health payload. Also respawns a hook that died
    /// (for example because the console moved to another session) and retries an unconfirmed lock.
    pub fn status(&self) -> &'static str {
        let mut st = self.state();
        if st.end_pending {
            self.end(&mut st);
        } else if st.active {
            self.ensure_hook(&mut st);
        }
        if st.problem.is_some() {
            "degraded"
        } else if !self.enabled.load(Ordering::Relaxed) {
            "off"
        } else {
            "ok"
        }
    }

    fn fail(st: &mut State, what: &str, e: impl std::fmt::Display) {
        tracing::warn!("privacy mode: {what}: {e}");
        st.problem.get_or_insert(format!("{what}: {e}"));
    }

    fn ensure_hook(&self, st: &mut State) {
        if st
            .hook
            .as_mut()
            .is_some_and(|h| matches!(h.try_wait(), Ok(None)))
        {
            return;
        }
        st.hook = None;
        let spec = EngineSpec {
            program: std::env::current_exe().unwrap_or_default(),
            args: vec![
                "privacy-hook".into(),
                "--parent".into(),
                std::process::id().to_string(),
            ],
            ..Default::default()
        };
        let log = self.dir.join("logs").join("privacy-hook.log");
        let _ = std::fs::create_dir_all(self.dir.join("logs"));
        match spawn_in_console_persistent(&spec, &log) {
            Ok(p) => st.hook = Some(p),
            Err(e) => Self::fail(st, "input block", e),
        }
    }

    /// Gateway callback: a viewer connected (`true`) or the last one left (`false`). Idempotent.
    /// While privacy mode holds a Styx display, check every 250 ms that it is still the only
    /// active display and show it alone again if not (see [`Screen::enforce`]).
    pub fn guard(me: std::sync::Arc<Self>) {
        // A failing check can block for seconds while it holds the state; backing off leaves
        // the lock to a local takeover, the portal's end and a service stop.
        std::thread::spawn(move || {
            let mut failures = 0u32;
            loop {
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
                let Some(screen) = st.screen.as_mut() else {
                    continue;
                };
                match screen.enforce() {
                    Ok(()) => failures = 0,
                    Err(e) => {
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

    pub fn on_stream(&self, active: bool) {
        let mut st = self.state();
        tracing::info!(active, was = st.active, "stream activity");
        st.seen += 1;
        if active {
            st.end_pending = false; // a viewer is back: the session simply continues
            if !st.active && self.enabled.load(Ordering::Relaxed) {
                self.begin(&mut st);
            }
        } else if st.active {
            self.end(&mut st);
        }
    }

    fn begin(&self, st: &mut State) {
        tracing::info!("privacy mode: starting");
        st.problem = None;
        // Active before any step: whatever fails below, the end of the stream still takes the
        // confirmed-lock path and undoes whatever was applied.
        st.active = true;
        // Marker first: from here on a crash is recovered with a lock. Without it nothing is
        // blanked (no recovery record), but the stream end still locks.
        if let Err(e) = styx_core::fsutil::write_atomic_private(&self.marker(), b"1") {
            return Self::fail(st, "write recovery marker", e);
        }
        let t = std::time::Instant::now();
        self.blank_displays(st);
        self.ensure_hook(st);
        // After the screens and input: sound is the lesser leak, and it must not delay them.
        match (self.ops.mute)(&self.dir) {
            Ok(n) => tracing::info!(speakers = n, "privacy mode: local speakers muted"),
            Err(e) => Self::fail(st, "mute the local speakers", e),
        }
        tracing::info!(ms = t.elapsed().as_millis() as u64, "privacy mode: on");
    }

    fn blank_displays(&self, st: &mut State) {
        // The Styx display at the page's exact size is preferred; then Parsec (we plug it in);
        // then an existing virtual display (MttVDD); without any the helper fails and privacy
        // reports degraded. Each saves the layout before anything changes: no record, no changes.
        let (size, hz) = *self.want.lock().unwrap_or_else(|e| e.into_inner());
        match Screen::start(size, hz) {
            Ok(screen) => {
                tracing::info!(?size, hz, "privacy mode: Styx virtual display");
                st.screen = Some(screen);
                return;
            }
            Err(e) => tracing::info!("no Styx virtual display ({e}); trying Parsec"),
        }
        if let Err(e) = run_helper("snapshot") {
            return Self::fail(st, "save display layout", e);
        }
        crate::parsec_modes::restart_adapter_if_pending(
            &self.dir.join(crate::parsec_modes::PENDING_FILE),
        );
        // An adapter restarting (new custom modes, or a session that just ended) re-enumerates
        // for a moment, and a missing device then would put the stream on the fallback display.
        let mut vdd = Vdd::open();
        for _ in 0..6 {
            if vdd.is_ok() || !st.parsec_seen {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            vdd = Vdd::open();
        }
        st.parsec_seen |= vdd.is_ok();
        let vdd = vdd.and_then(|v| v.add().map(|_| v));
        if let Err(e) = &vdd {
            tracing::info!("no Parsec virtual display ({e}); looking for an installed one");
        }
        let op = if vdd.is_ok() {
            "virtual-only"
        } else {
            "virtual-existing"
        };
        match run_helper(op) {
            Ok(()) => st.vdd = vdd.ok(),
            Err(e) => {
                Self::fail(st, "virtual display", e);
                self.undo_displays(st);
            }
        }
    }

    /// Restore the layout and drop the virtual display. The record is deleted only if the
    /// restore worked, so a failed restore is retried at the next start.
    fn undo_displays(&self, st: &mut State) {
        if self.record().exists() {
            match (self.ops.restore)() {
                Ok(()) => {
                    let _ = std::fs::remove_file(self.record());
                }
                Err(e) => Self::fail(st, "restore displays", e),
            }
        }
        st.vdd = None; // Drop removes the display
        st.screen = None;
    }

    /// Lock first, while the screens are still dark and input is still blocked; only a
    /// confirmed lock lets the screens come back.
    fn end(&self, st: &mut State) {
        tracing::info!("privacy mode: ending");
        if let Err(e) = (self.ops.lock)() {
            tracing::error!("privacy mode: cannot confirm the lock ({e}); screens stay private");
            st.end_pending = true;
            st.problem.get_or_insert(format!("lock workstation: {e}"));
            return;
        }
        st.end_pending = false;
        st.active = false;
        if let Some(mut h) = st.hook.take() {
            let _ = h.kill(); // the hook is not job-bound: it outlives a crashed agent on purpose
        }
        self.undo_displays(st);
        if let Err(e) = (self.ops.unmute)(&self.dir) {
            Self::fail(st, "unmute the local speakers", e);
        }
        let _ = std::fs::remove_file(self.marker());
    }

    /// The last viewer left: keep the session (screens dark, input blocked, desktop unlocked) and
    /// return the ticket [`Privacy::end_if_still_gone`] ends it with once its grace has passed, so
    /// a phone switching apps for a moment comes back to its desktop rather than a lock screen.
    /// The grace never outlives the agent unlocked: a clean exit ends the session ([`Privacy::stop`])
    /// and a crash leaves the marker, which [`Privacy::recover`] locks on before anything else.
    pub fn left(&self) -> u64 {
        let mut st = self.state();
        tracing::info!(
            was = st.active,
            "stream activity: last viewer left; held for a return"
        );
        st.seen += 1;
        st.seen
    }

    /// End the session if no viewer arrived or left since `ticket` was handed out.
    pub fn end_if_still_gone(&self, ticket: u64) {
        let mut st = self.state();
        if st.seen == ticket && st.active {
            self.end(&mut st);
        }
    }

    /// End the session now, whatever the stream does (the console was taken back locally).
    pub fn end_now(&self) {
        let mut st = self.state();
        if st.active || st.end_pending {
            self.end(&mut st);
        }
    }

    /// Before the first engine start: undo a session a crash left behind. Lock first.
    pub fn recover(&self) {
        let (marker, record) = (self.marker().exists(), self.record().exists());
        if !marker && !record {
            return;
        }
        tracing::warn!("a privacy session was interrupted; locking and restoring displays");
        let mut st = self.state();
        if let Err(e) = (self.ops.lock)() {
            tracing::error!("privacy mode: cannot confirm the lock ({e}); leaving state for retry");
            st.problem.get_or_insert(format!("lock workstation: {e}"));
            return;
        }
        self.undo_displays(&mut st);
        if let Err(e) = (self.ops.unmute)(&self.dir) {
            Self::fail(&mut st, "unmute the local speakers", e);
        }
        let _ = std::fs::remove_file(self.marker());
    }

    /// Agent shutdown.
    pub fn stop(&self) {
        let mut st = self.state();
        if st.active {
            self.end(&mut st);
        }
    }
}

pub(crate) fn system_dir() -> Result<PathBuf, String> {
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a valid writable buffer; the call returns the length written.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("cannot find the system directory".into());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// `LockWorkStation` only locks the *calling process's* session, so it runs as the console user.
fn lock_once() -> Result<(), String> {
    if console_locked() == Some(true) {
        return Ok(());
    }
    let rundll = system_dir()?.join("rundll32.exe");
    match spawn_as_console_user(
        &rundll,
        &["user32.dll,LockWorkStation".to_string()],
        Duration::from_secs(5),
    ) {
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }
    let end = Instant::now() + LOCK_CONFIRM;
    while Instant::now() < end {
        if console_locked() == Some(true) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the session did not report locked".into())
}

/// Lock and confirm, retrying once.
fn lock_confirmed() -> Result<(), String> {
    lock_once().or_else(|first| {
        tracing::warn!("lock not confirmed ({first}); retrying");
        lock_once()
    })
}

#[cfg(test)]
mod tests;
