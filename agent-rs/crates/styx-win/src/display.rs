//! Display-topology work has to run *inside the console session*: from the service's session 0
//! `QueryDisplayConfig` fails with access denied. So the service runs each step as a short-lived
//! `styx-agent display <op>` helper started as SYSTEM in the console session ([`run_helper`]),
//! and the helper does the work ([`helper_main`]).
//!
//! The helper takes no paths or other data from its caller: the record is always
//! `<state dir>\privacy.json`, a fixed path inside the secured state directory.
use crate::launch::{WinProcess, spawn_in_console, spawn_in_console_piped};
use crate::platform::state_dir;
use crate::topology::{self, Topology};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use styx_core::platform::{EngineProcess, EngineSpec};

/// Hardware id fragment of the Parsec virtual monitor (the one we plug in ourselves).
const PARSEC_MONITOR: &str = "PSCCDD0";
/// An already-installed MttVDD (VirtualDrivers) display, used when Parsec VDD is unavailable.
const MTT_MONITOR: &str = "MTT1337";
const HELPER_TIMEOUT: Duration = Duration::from_secs(20);
/// How long `virtual-only` waits for a freshly added monitor to appear in the display config.
const APPEAR_TIMEOUT: Duration = Duration::from_secs(8);

pub const OPS: [&str; 10] = [
    "serve",
    "snapshot",
    "virtual-only",
    "virtual-target",
    "virtual-size",
    "virtual-existing",
    "restore",
    "gather",
    "pointer",
    "dump",
];

/// The Styx displays to show, alone on the desktop: `[adapter LowPart, adapter HighPart, [[target
/// id, width, height]]]`, the stream's display first and then its second screen, written by the
/// service before `virtual-target` and `virtual-size`.
pub fn target_path() -> PathBuf {
    state_dir().join("virtual-target.json")
}

/// The saved-layout record.
pub fn record_path() -> PathBuf {
    state_dir().join("privacy.json")
}

/// How long `virtual-size` tries for the size.
const SIZE_TIMEOUT: Duration = Duration::from_secs(4);

fn log_path() -> PathBuf {
    state_dir().join("logs").join("privacy-display.log")
}

/// Run one helper op in the console session and wait for it.
pub fn run_helper(op: &str) -> Result<(), String> {
    debug_assert!(OPS.contains(&op));
    let log = log_path();
    let _ = std::fs::create_dir_all(state_dir().join("logs"));
    let spec = EngineSpec {
        program: std::env::current_exe().map_err(|e| e.to_string())?,
        args: vec!["display".into(), op.into()],
        ..Default::default()
    };
    let start_len = std::fs::metadata(&log).map_or(0, |m| m.len());
    let mut child =
        spawn_in_console(&spec, &log).map_err(|e| format!("cannot start helper: {e}"))?;
    let end = Instant::now() + HELPER_TIMEOUT;
    let code = loop {
        match child.try_wait() {
            Ok(Some(c)) => break c,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                return Err(format!("display helper `{op}` timed out"));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    if code == 0 {
        return Ok(());
    }
    // What this run appended to the log is the reason.
    let text = std::fs::read(&log).unwrap_or_default();
    let tail = String::from_utf8_lossy(text.get(start_len as usize..).unwrap_or_default());
    let reason = tail.lines().last().unwrap_or("no details");
    Err(format!("display helper `{op}` exited {code}: {reason}"))
}

/// A helper kept for a stream session, so each display step costs its work and not a process
/// start: `serve` takes one op per line on stdin and answers each with one line on stdout,
/// `ok` or `err <reason>`.
pub struct Helper {
    _process: WinProcess,
    to: std::fs::File,
    from: BufReader<std::fs::File>,
}

impl Helper {
    pub fn start() -> Result<Helper, String> {
        let _ = std::fs::create_dir_all(state_dir().join("logs"));
        let spec = EngineSpec {
            program: std::env::current_exe().map_err(|e| e.to_string())?,
            args: vec!["display".into(), "serve".into()],
            ..Default::default()
        };
        let (process, to, from) = spawn_in_console_piped(&spec, &log_path())
            .map_err(|e| format!("cannot start helper: {e}"))?;
        Ok(Helper {
            _process: process,
            to,
            from: BufReader::new(from),
        })
    }

    /// Run `op`. Every op is bounded inside the helper, so its answer always comes; a helper
    /// that died answers with end of file.
    pub fn run(&mut self, op: &str) -> Result<(), String> {
        debug_assert!(OPS.contains(&op) && op != "serve");
        writeln!(self.to, "{op}").map_err(|e| format!("display helper gone: {e}"))?;
        let mut line = String::new();
        self.from
            .read_line(&mut line)
            .map_err(|e| format!("display helper gone: {e}"))?;
        match line.trim_end() {
            "ok" => Ok(()),
            "" => Err("display helper gone".into()),
            r => Err(r.strip_prefix("err ").unwrap_or(r).to_string()),
        }
    }
}

fn serve() -> Result<(), String> {
    keep_awake();
    let mut out = std::io::stdout().lock();
    for op in std::io::stdin().lock().lines() {
        let op = op.map_err(|e| e.to_string())?;
        let r = match op.as_str() {
            "serve" | "dump" => Err(format!("{op} is not served")),
            o if OPS.contains(&o) => helper_main(o),
            o => Err(format!("unknown display op {o:?}")),
        };
        let line = r.map_or_else(
            |e| format!("err {}", e.replace(['\r', '\n'], " ")),
            |()| "ok".into(),
        );
        writeln!(out, "{line}")
            .and_then(|()| out.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Keep the screen and the PC on while this process, which lives as long as the stream, does:
/// watching sends no input, and a display Windows turns off for that delivers no more pictures.
/// Windows drops the request with the thread that made it.
fn keep_awake() {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    // SAFETY: takes flags only.
    let was = unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)
    };
    if was.0 == 0 {
        eprintln!("cannot keep the display on");
    }
}

/// Join the desktop that currently receives input. On the lock screen / UAC prompt that is
/// Winlogon, and display-config calls from the user's (inactive) desktop fail with access
/// denied. Best effort: on failure the ops run on the thread's present desktop.
///
/// The helper of a stream does this several times a second, so the desktop it leaves is closed.
fn join_input_desktop() {
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, GetThreadDesktop,
        OpenInputDesktop, SetThreadDesktop,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    // SAFETY: names this thread only; GENERIC_ALL (0x10000000) is a plain access mask.
    let (before, desk) = unsafe {
        (
            GetThreadDesktop(GetCurrentThreadId()),
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(0x1000_0000),
            ),
        )
    };
    let Ok(desk) = desk else { return };
    // SAFETY: `desk` is a live desktop handle and this thread owns no windows or hooks. Windows
    // refuses to close the desktop the process started on, or one a thread is on.
    unsafe {
        let unused = match SetThreadDesktop(desk) {
            Ok(()) => before.ok(),
            Err(_) => Some(desk),
        };
        if let Some(d) = unused {
            let _ = CloseDesktop(d);
        }
    }
}

/// The displays the service wants shown: their adapter, and `(target id, width, height)` each.
type Shown = ((u32, i32), Vec<(u32, u32, u32)>);

fn read_shown() -> Result<Shown, String> {
    let (lo, hi, shown): (u32, i32, Vec<(u32, u32, u32)>) =
        serde_json::from_slice(&std::fs::read(target_path()).map_err(|e| e.to_string())?)
            .map_err(|e| format!("display target unreadable: {e}"))?;
    if !(1..=2).contains(&shown.len()) {
        return Err(format!("{} display targets", shown.len()));
    }
    Ok(((lo, hi), shown))
}

/// Give every shown display its size; nothing when all have theirs.
///
/// A switch, or a mode-list update of one display, makes Windows re-commit all of them at sizes
/// of its own choosing, often ones from before the last resize. Setting a size blocks until it
/// is committed and saves it. The guard runs this again for a while, for a late re-commit.
fn hold_sizes(adapter: (u32, i32), shown: &[(u32, u32, u32)]) -> Result<(), String> {
    let end = Instant::now() + SIZE_TIMEOUT;
    loop {
        let mut held = true;
        for &(id, w, h) in shown {
            if topology::target_size(adapter, id)? != Some((w, h)) {
                topology::set_target_size(adapter, id, (w, h))?;
                eprintln!("set {w}x{h} on target {id}");
                held = false;
            }
        }
        if held {
            return Ok(());
        }
        if Instant::now() >= end {
            return Err(format!("the sizes did not take: {shown:?}"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Body of `styx-agent display <op>`.
pub fn helper_main(op: &str) -> Result<(), String> {
    if op == "serve" {
        return serve();
    }
    join_input_desktop();
    let record = record_path();
    match op {
        "snapshot" => {
            let t = topology::snapshot()?;
            let bytes = serde_json::to_vec(&t).map_err(|e| e.to_string())?;
            styx_core::fsutil::write_atomic_private(&record, &bytes).map_err(|e| e.to_string())
        }
        "virtual-only" => {
            let end = Instant::now() + APPEAR_TIMEOUT;
            loop {
                let r = topology::virtual_only(PARSEC_MONITOR).map(|_| ());
                match r {
                    Ok(()) => return Ok(()),
                    Err(e) if Instant::now() >= end => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(250)),
                }
            }
        }
        "virtual-target" => {
            let (adapter, shown) = read_shown()?;
            let ids: Vec<u32> = shown.iter().map(|s| s.0).collect();
            let (t, end) = (Instant::now(), Instant::now() + APPEAR_TIMEOUT);
            loop {
                match topology::targets_only(adapter, &ids) {
                    Ok(applied) => {
                        if applied {
                            eprintln!("targets {ids:?} shown in {} ms", t.elapsed().as_millis());
                            // Only then: a game may set a mode of its own later. The right
                            // display at a wrong size still is a stream.
                            if let Err(e) = hold_sizes(adapter, &shown) {
                                eprintln!("sizes after the switch: {e}");
                            }
                        }
                        if let [first, second] = ids[..] {
                            topology::keep_primary(adapter, first, second)?;
                        }
                        return Ok(());
                    }
                    Err(e) if Instant::now() >= end => return Err(e),
                    // Not there yet: a display just added arrives within a moment.
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
        "virtual-size" => {
            let (adapter, shown) = read_shown()?;
            hold_sizes(adapter, &shown)
        }
        "virtual-existing" => topology::virtual_only(MTT_MONITOR).map(|_| ()),
        "restore" => {
            let t: Topology =
                serde_json::from_slice(&std::fs::read(&record).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("saved layout unreadable: {e}"))?;
            topology::restore(&t)?;
            gather();
            Ok(())
        }
        "gather" => {
            gather();
            Ok(())
        }
        "pointer" => crate::pointer::restore(),
        // Diagnostics: the active layout, one line per display.
        "dump" => topology::describe().map(|l| l.iter().for_each(|x| println!("{x}"))),
        other => Err(format!("unknown display op {other:?}")),
    }
}

/// Bring back windows left on a display that went dark ([`crate::gather`]); best effort, logged
/// to the helper's log as its other lines are.
fn gather() {
    match crate::gather::gather() {
        Ok(0) => {}
        Ok(n) => eprintln!("{n} windows brought back from a dark display"),
        Err(e) => eprintln!("cannot bring back windows: {e}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "needs the console desktop"]
    fn joining_the_desktop_again_and_again_keeps_no_handles() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let count = || {
            let mut n = 0;
            // SAFETY: valid out pointer; the pseudo handle needs no close.
            unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) }.unwrap();
            n
        };
        super::join_input_desktop();
        let before = count();
        (0..500).for_each(|_| super::join_input_desktop());
        // Other tests of this process open some of their own meanwhile.
        assert!(
            count() < before + 250,
            "{before} handles became {}",
            count()
        );
    }
}
