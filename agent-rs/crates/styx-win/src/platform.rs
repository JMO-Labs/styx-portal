//! `WinPlatform`: the `styx_core::platform::Platform` implementation for Windows.
use crate::gpu::GpuUse;
use crate::privacy::Privacy;
use crate::takeover::{self, Hold};
use crate::{files, fmt, host, launch, parsec_modes};
use serde_json::{Map, Value};
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use styx_core::platform::{EngineProcess, EngineSpec, HostInfo, Platform};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
};

pub struct WinPlatform {
    updater: Mutex<Option<std::process::Child>>,
    privacy: Arc<Privacy>,
    hold: Hold,
    framerate: AtomicU32,
    /// Seconds privacy mode outlives the last viewer (portal `privacy_grace_s`).
    grace_s: AtomicU64,
    /// The system's times at the last heartbeat (`host::cpu_times`).
    cpu: Mutex<Option<(u64, u64)>>,
    /// The graphics card's counters, opened by the first heartbeat; `Some(None)` where it has none.
    gpu: Mutex<Option<Option<GpuUse>>>,
}

impl Default for WinPlatform {
    fn default() -> Self {
        let privacy = Arc::new(Privacy::new(state_dir()));
        // ponytail: an idle sleeper in CLI runs too; spawn it from the service if that matters.
        Privacy::guard(privacy.clone());
        WinPlatform {
            updater: Mutex::default(),
            privacy,
            hold: Hold::default(),
            framerate: AtomicU32::new(60),
            grace_s: AtomicU64::new(DEFAULT_GRACE_S),
            cpu: Mutex::new(host::cpu_times()),
            gpu: Mutex::default(),
        }
    }
}

/// How long privacy mode outlives the last viewer before it locks the console, unless the
/// portal says otherwise: a phone that switches apps comes back to its unlocked desktop.
const DEFAULT_GRACE_S: u64 = 120;
/// The same where the stream was closed for good: long enough for a reloading page to say it is
/// opening ([`Platform::stream_opening`]), which keeps the session.
const CLOSED_GRACE_S: u64 = 5;
/// How long a session started for a page that is loading waits for its stream. Longer than the
/// page takes to give up on WebRTC and fall back.
const OPENING: std::time::Duration = std::time::Duration::from_secs(20);

impl WinPlatform {
    /// End privacy mode `grace_s` from now unless a viewer is back or a page opens by then.
    fn end_after(&self, grace_s: u64) {
        let (privacy, ticket) = (self.privacy.clone(), self.privacy.left());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(grace_s));
            privacy.end_if_still_gone(ticket);
        });
    }

    /// Hand the console to the person at the machine: refuse streams (the gateway cuts live ones
    /// within a second), then end privacy mode off the caller's thread (it locks and runs the
    /// display helper), and keep refusing until the console has been unlocked and locked again.
    fn take_over(&self, by: u8) {
        if !self.hold.start(by) {
            return;
        }
        tracing::warn!(
            by = self.hold.label(),
            "console handed back to the workstation; streams refused"
        );
        let (privacy, hold) = (self.privacy.clone(), self.hold.clone());
        std::thread::spawn(move || {
            privacy.end_now();
            hold.release_after_lock_cycle(
                crate::session::console_locked,
                std::time::Duration::from_secs(1),
            );
        });
    }
}

/// `%ProgramData%\Styx`: config, state, logs.
pub fn state_dir() -> PathBuf {
    host::program_data().join("Styx")
}

/// Directory of the running exe (`%ProgramFiles%\Styx\Agent`); the engine lives in `engine\`.
fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default()
}

/// Windows ships gamepads (ViGEmBus) and the microphone (into the VB-Audio Virtual Cable,
/// installed by enroll): the shared spec locks both off for Linux, where they are not wired yet.
/// Gamepads are on; the microphone stays the viewer's toggle, off until they turn it on.
fn unlock_devices(args: &mut [String]) {
    for a in args {
        match a.as_str() {
            "--microphone-enabled=false|locked" => *a = "--microphone-enabled=false".into(),
            "--gamepad-enabled=false|locked" => *a = "--gamepad-enabled=true".into(),
            _ => {}
        }
    }
}

impl Platform for WinPlatform {
    fn platform(&self) -> &'static str {
        "windows"
    }
    fn display_server(&self) -> &'static str {
        "console"
    }
    fn host_info(&self) -> HostInfo {
        host::host_info()
    }
    fn default_config_path(&self) -> PathBuf {
        state_dir().join("config.json")
    }
    fn hw_encoders(&self) -> Vec<String> {
        fmt::encoders_for(&host::gpus())
    }
    fn engine_id(&self) -> String {
        "rs".into()
    }
    fn decorate_engine(&self, spec: &mut EngineSpec) {
        spec.program = std::env::var_os("STYX_ENGINE")
            .map(PathBuf::from)
            .unwrap_or_else(|| install_dir().join("engine").join("selkies.exe"));
        spec.env.insert("SELKIES_WIN_CAPTURE".into(), "auto".into());
        // Whoever connects signs in at the lock screen, so the engine may show it and the prompts
        // for administrator rights; without this it keeps to the user's own desktop.
        spec.env
            .insert("PIXELFLUX_SECURE_DESKTOP".into(), "true".into());
        unlock_devices(&mut spec.args);
        // The installer brings ViGEmBus; the engine uses it only where it is named.
        spec.args.push("--gamepad-driver=vigembus".into());
    }
    fn spawn_engine(&self, spec: &EngineSpec, log: &Path) -> io::Result<Box<dyn EngineProcess>> {
        Ok(Box::new(launch::spawn_in_console(spec, log)?))
    }
    fn file_access_ok(&self, path: &Path, write: bool) -> bool {
        files::access_ok(path, write)
    }
    fn files_dir(&self) -> Option<PathBuf> {
        files::user_downloads()
    }
    fn upload_dir(&self) -> Option<PathBuf> {
        files::user_downloads().map(|_| crate::transfer::staging_dir())
    }
    fn uploads_pending(&self) -> bool {
        crate::transfer::pending(&crate::transfer::staging_dir())
    }
    fn health_extra(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("seat_shell".into(), "console".into());
        m.insert("privacy".into(), self.privacy.status().into());
        m.insert("local_hold".into(), self.hold.label().into());
        let now = host::cpu_times();
        let last = std::mem::replace(&mut *self.cpu.lock().unwrap(), now);
        let cpu = last
            .zip(now)
            .and_then(|(last, now)| fmt::cpu_pct(last, now));
        m.insert("cpu_pct".into(), cpu.into());
        m.insert("mem_used_pct".into(), host::mem_used_pct().into());
        let mut gpu = self.gpu.lock().unwrap();
        let used = gpu.get_or_insert_with(GpuUse::open).as_mut();
        m.insert("gpu_pct".into(), used.and_then(GpuUse::pct).into());
        m
    }
    fn stream_active(&self, active: bool) {
        if active && self.hold.reason().is_some() {
            return; // refused at the gateway; never blank the screens of the person now using them
        }
        if active {
            self.privacy.on_stream(true);
            return;
        }
        self.end_after(self.grace_s.load(Ordering::Relaxed));
    }
    fn stream_closed(&self) {
        self.end_after(self.grace_s.load(Ordering::Relaxed).min(CLOSED_GRACE_S));
    }
    fn stream_opening(&self) {
        if self.hold().is_some() {
            return;
        }
        if let Some(ticket) = self.privacy.open_early() {
            let privacy = self.privacy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(OPENING);
                privacy.end_if_still_gone(ticket);
            });
        }
    }
    fn hold(&self) -> Option<&'static str> {
        if takeover::signaled() {
            self.take_over(takeover::LOCAL);
        }
        self.hold.reason()
    }
    fn set_hold(&self, release: bool) {
        if release {
            self.take_over(takeover::ADMIN);
        } else if self.hold.clear() {
            tracing::info!("the portal let remote streams back in");
        }
    }
    fn start(&self) {
        crate::transfer::spawn();
        // Every frame and mouse message passes through here, beside a game that fills the CPU.
        // SAFETY: the pseudo handle of this process.
        if let Err(e) =
            unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) }
        {
            tracing::warn!("cannot raise the agent's priority: {e}");
        }
        let _ = takeover::signaled(); // a Ctrl+Alt+Del from before this start is not a request now
        self.privacy.recover();
    }
    fn stop(&self) {
        self.privacy.stop();
    }
    fn apply_settings(&self, settings: &Value) {
        let on = settings.get("privacy_mode").and_then(Value::as_bool);
        self.privacy.set_enabled(on.unwrap_or(true));
        let grace = settings.get("privacy_grace_s").and_then(Value::as_u64);
        self.grace_s.store(
            grace.unwrap_or(DEFAULT_GRACE_S).min(3600),
            Ordering::Relaxed,
        );
        if let Some(fps) = parsec_modes::framerate(settings) {
            self.framerate.store(fps, Ordering::Relaxed);
        }
    }
    /// The stream size the page asked for (game mode or not) is kept as a Parsec custom mode, so
    /// the next privacy start (adapter restart) streams it natively instead of a scaled preset.
    /// Game mode's own `screen * dpr` report is not kept: it rounds differently from the request.
    /// The stream's Styx display follows it too (`true` when a new display took the size).
    fn viewport(&self, size: (u32, u32)) -> bool {
        let hz = self.framerate.load(Ordering::Relaxed).max(60);
        let marker = state_dir().join(parsec_modes::PENDING_FILE);
        parsec_modes::remember(size, hz, &marker);
        self.privacy.viewport(size, hz)
    }
    fn second_screen(&self, size: (u32, u32)) -> bool {
        let hz = self.framerate.load(Ordering::Relaxed).max(60);
        self.privacy.second_screen(size, hz)
    }
    fn second_screen_closed(&self) {
        self.privacy.second_screen_closed();
    }
    fn state_dir(&self) -> Option<PathBuf> {
        Some(state_dir())
    }
    fn validate_state_dir(&self, dir: &Path) -> Result<(), String> {
        let want = state_dir().to_string_lossy().to_lowercase();
        let got = dir.to_string_lossy().to_lowercase();
        if got.trim_end_matches('\\') == want || got.starts_with(&format!("{want}\\")) {
            Ok(())
        } else {
            Err(format!(
                "state dir {} must be under {}",
                dir.display(),
                state_dir().display()
            ))
        }
    }
    fn secure_state_dir(&self, dir: &Path) -> io::Result<()> {
        crate::acl::secure_state_dir(dir)
    }
    fn launch_updater(&self, config: &Path, target: &str) -> io::Result<()> {
        // The version string comes from the portal: allow only what a version can contain.
        if target.is_empty()
            || !target
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
        {
            return Err(io::Error::other("refusing a malformed update target"));
        }
        // A private copy in the protected state dir: the MSI replaces and deletes the installed
        // exe (and stops the service), but the updater has to outlive both.
        let dir = state_dir().join("updater");
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join("styx-agent.exe");
        std::fs::copy(std::env::current_exe()?, &copy)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(state_dir().join("logs").join("updater.log"))?;
        let spawn = |flags: u32| {
            std::process::Command::new(&copy)
                .args(["update", "--config"])
                .arg(config)
                .args(["--target", target])
                .stdin(std::process::Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log.try_clone()?)
                .creation_flags(flags)
                .spawn()
        };
        const DETACHED_PROCESS: u32 = 0x8;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // Breakaway is refused when the job doesn't allow it; then plain detached still works.
        let child = spawn(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
            .or_else(|_| spawn(DETACHED_PROCESS))?;
        *self.updater.lock().unwrap() = Some(child);
        Ok(())
    }
    fn updater_running(&self) -> bool {
        self.updater
            .lock()
            .unwrap()
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn microphone_and_gamepad_are_unlocked_and_the_rest_stay_locked() {
        let mut args: Vec<String> = [
            "--microphone-enabled=false|locked",
            "--gamepad-enabled=false|locked",
            "--webcam-enabled=false|locked",
        ]
        .map(String::from)
        .into();
        super::unlock_devices(&mut args);
        assert_eq!(
            args,
            [
                "--microphone-enabled=false",
                "--gamepad-enabled=true",
                "--webcam-enabled=false|locked"
            ]
        );
    }
}
