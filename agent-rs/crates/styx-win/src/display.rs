//! Display-topology work has to run *inside the console session*: from the service's session 0
//! `QueryDisplayConfig` fails with access denied. So the service runs each step as a short-lived
//! `styx-agent display <op>` helper started as SYSTEM in the console session ([`run_helper`]),
//! and the helper does the work ([`helper_main`]).
//!
//! The helper takes no paths or other data from its caller: the record is always
//! `<state dir>\privacy.json`, a fixed path inside the secured state directory.
use crate::launch::spawn_in_console;
use crate::platform::state_dir;
use crate::topology::{self, Topology};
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

pub const OPS: [&str; 5] = [
    "snapshot",
    "virtual-only",
    "virtual-existing",
    "restore",
    "dump",
];

/// The saved-layout record.
pub fn record_path() -> PathBuf {
    state_dir().join("privacy.json")
}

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

/// Join the desktop that currently receives input. On the lock screen / UAC prompt that is
/// Winlogon, and display-config calls from the user's (inactive) desktop fail with access
/// denied. Best effort: on failure the ops run on the default desktop as before.
fn join_input_desktop() {
    use windows::Win32::System::StationsAndDesktops::{
        DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop, SetThreadDesktop,
    };
    // SAFETY: GENERIC_ALL (0x10000000) as a plain access mask; the handle lives for the process.
    if let Ok(desk) = unsafe {
        OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(0x1000_0000),
        )
    } {
        // SAFETY: `desk` is a live desktop handle and this thread owns no windows or hooks.
        let _ = unsafe { SetThreadDesktop(desk) };
    }
}

/// Body of `styx-agent display <op>`.
pub fn helper_main(op: &str) -> Result<(), String> {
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
                let r = topology::virtual_only(PARSEC_MONITOR);
                match r {
                    Ok(()) => return Ok(()),
                    Err(e) if Instant::now() >= end => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(250)),
                }
            }
        }
        "virtual-existing" => topology::virtual_only(MTT_MONITOR),
        "restore" => {
            let t: Topology =
                serde_json::from_slice(&std::fs::read(&record).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("saved layout unreadable: {e}"))?;
            topology::restore(&t)
        }
        // Diagnostics: the active layout, one line per display.
        "dump" => topology::describe().map(|l| l.iter().for_each(|x| println!("{x}"))),
        other => Err(format!("unknown display op {other:?}")),
    }
}
