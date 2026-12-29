//! Test doubles (feature `test-util`).
use crate::platform::{EngineProcess, EngineSpec, HostInfo, Platform};
use serde_json::{Map, Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct FakeProcessHandle {
    pub alive: Arc<AtomicBool>,
}

pub struct FakeProcess {
    alive: Arc<AtomicBool>,
}

impl EngineProcess for FakeProcess {
    fn id(&self) -> Option<u32> {
        Some(4242)
    }
    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        Ok((!self.alive.load(Ordering::SeqCst)).then_some(0))
    }
    fn request_stop(&mut self) -> io::Result<()> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }
    fn kill(&mut self) -> io::Result<()> {
        self.alive.store(false, Ordering::SeqCst);
        Ok(())
    }
}

pub struct FakePlatform {
    files_dir: Option<PathBuf>,
    staged_uploads: Mutex<Option<PathBuf>>,
    uploads_pending: AtomicBool,
    spawns: AtomicUsize,
    fail_spawn: AtomicBool,
    program: Mutex<PathBuf>,
    deny_files: AtomicBool,
    last: Mutex<Option<FakeProcessHandle>>,
    stream_events: Mutex<Vec<bool>>,
    closed_events: AtomicU64,
    start_ms: AtomicU64,
    updater_targets: Mutex<Vec<String>>,
    extra: Mutex<Map<String, Value>>,
    game_modes: Mutex<Vec<(bool, (u32, u32))>>,
    viewports: Mutex<Vec<(u32, u32)>>,
    hold: Mutex<Option<&'static str>>,
}

impl FakePlatform {
    /// The engine `decorate_engine` names.
    pub fn set_program(&self, program: &Path) {
        *self.program.lock().unwrap() = program.to_path_buf();
    }

    pub fn new(files_dir: Option<PathBuf>) -> Self {
        Self {
            files_dir,
            staged_uploads: Mutex::new(None),
            uploads_pending: AtomicBool::new(false),
            spawns: AtomicUsize::new(0),
            fail_spawn: AtomicBool::new(false),
            program: Mutex::default(),
            deny_files: AtomicBool::new(false),
            last: Mutex::new(None),
            stream_events: Mutex::new(vec![]),
            closed_events: AtomicU64::new(0),
            start_ms: AtomicU64::new(0),
            updater_targets: Mutex::new(vec![]),
            extra: Mutex::new(Map::new()),
            game_modes: Mutex::new(vec![]),
            viewports: Mutex::new(vec![]),
            hold: Mutex::new(None),
        }
    }
    pub fn last_engine(&self) -> Option<FakeProcessHandle> {
        self.last.lock().unwrap().clone()
    }
    /// Make the platform take `ms` to have its screens ready for a stream.
    pub fn start_takes(&self, ms: u64) {
        self.start_ms.store(ms, Ordering::SeqCst);
    }
    pub fn stream_events(&self) -> Vec<bool> {
        self.stream_events.lock().unwrap().clone()
    }
    /// How many of the ended streams were closed for good.
    pub fn closed_events(&self) -> u64 {
        self.closed_events.load(Ordering::SeqCst)
    }
    pub fn game_modes(&self) -> Vec<(bool, (u32, u32))> {
        self.game_modes.lock().unwrap().clone()
    }
    pub fn viewports(&self) -> Vec<(u32, u32)> {
        self.viewports.lock().unwrap().clone()
    }
    pub fn updater_targets(&self) -> Vec<String> {
        self.updater_targets.lock().unwrap().clone()
    }
    pub fn spawns(&self) -> usize {
        self.spawns.load(Ordering::SeqCst)
    }
    /// Stage uploads in `dir`, apart from the files dir (as Windows does).
    pub fn stage_uploads(&self, dir: PathBuf) {
        *self.staged_uploads.lock().unwrap() = Some(dir);
    }
    /// What `uploads_pending` answers.
    pub fn set_uploads_pending(&self, pending: bool) {
        self.uploads_pending.store(pending, Ordering::SeqCst);
    }
    /// Make `file_access_ok` refuse everything.
    pub fn deny_files(&self, deny: bool) {
        self.deny_files.store(deny, Ordering::SeqCst);
    }
    pub fn fail_spawn(&self, fail: bool) {
        self.fail_spawn.store(fail, Ordering::SeqCst);
    }
    /// What `hold` answers; `set_hold` from the portal records `"released"` or clears it.
    pub fn hold_with(&self, why: Option<&'static str>) {
        *self.hold.lock().unwrap() = why;
    }
    pub fn set_health_extra(&self, extra: Map<String, Value>) {
        *self.extra.lock().unwrap() = extra;
    }
}

impl Platform for FakePlatform {
    fn platform(&self) -> &'static str {
        "linux"
    }
    fn display_server(&self) -> &'static str {
        "virtual"
    }
    fn host_info(&self) -> HostInfo {
        HostInfo {
            hostname: "fakehost".into(),
            os_info: json!({"pretty_name": "Fake OS"}),
            gpu_info: json!({}),
        }
    }
    fn default_config_path(&self) -> PathBuf {
        PathBuf::from("/nonexistent/config.json")
    }
    fn hw_encoders(&self) -> Vec<String> {
        vec![]
    }
    fn engine_id(&self) -> String {
        "fake-engine".into()
    }
    fn decorate_engine(&self, spec: &mut EngineSpec) {
        spec.program = self.program.lock().unwrap().clone();
    }
    fn spawn_engine(&self, _spec: &EngineSpec, _log: &Path) -> io::Result<Box<dyn EngineProcess>> {
        if self.fail_spawn.load(Ordering::SeqCst) {
            return Err(io::Error::other("spawn refused"));
        }
        self.spawns.fetch_add(1, Ordering::SeqCst);
        let alive = Arc::new(AtomicBool::new(true));
        *self.last.lock().unwrap() = Some(FakeProcessHandle {
            alive: alive.clone(),
        });
        Ok(Box::new(FakeProcess { alive }))
    }
    fn files_dir(&self) -> Option<PathBuf> {
        self.files_dir.clone()
    }
    fn uploads_pending(&self) -> bool {
        self.uploads_pending.load(Ordering::SeqCst)
    }
    fn upload_dir(&self) -> Option<PathBuf> {
        self.staged_uploads
            .lock()
            .unwrap()
            .clone()
            .or_else(|| self.files_dir.clone())
    }
    fn file_access_ok(&self, _path: &Path, _write: bool) -> bool {
        !self.deny_files.load(Ordering::SeqCst)
    }
    fn health_extra(&self) -> Map<String, Value> {
        self.extra.lock().unwrap().clone()
    }
    fn stream_active(&self, active: bool) {
        if active {
            std::thread::sleep(std::time::Duration::from_millis(
                self.start_ms.load(Ordering::SeqCst),
            ));
        }
        self.stream_events.lock().unwrap().push(active);
    }
    fn stream_closed(&self) {
        self.closed_events.fetch_add(1, Ordering::SeqCst);
        self.stream_active(false);
    }
    fn hold(&self) -> Option<&'static str> {
        *self.hold.lock().unwrap()
    }
    fn set_hold(&self, release: bool) {
        self.hold_with(release.then_some("released"));
    }
    fn game_mode(&self, active: bool, size: (u32, u32)) {
        self.game_modes.lock().unwrap().push((active, size));
    }
    fn viewport(&self, size: (u32, u32)) -> bool {
        self.viewports.lock().unwrap().push(size);
        false
    }
    fn second_screen(&self, size: (u32, u32)) -> bool {
        self.viewports
            .lock()
            .unwrap()
            .push((size.0 + 100_000, size.1));
        false
    }
    /// Logged as `(1, 1)` among the sizes.
    fn stream_opening(&self) {
        self.viewports.lock().unwrap().push((1, 1));
    }
    /// Logged as `(0, 0)` among the sizes.
    fn second_screen_closed(&self) {
        self.viewports.lock().unwrap().push((0, 0));
    }
    fn launch_updater(&self, _config: &Path, target: &str) -> io::Result<()> {
        self.updater_targets.lock().unwrap().push(target.into());
        Ok(())
    }
    fn updater_running(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_spawn_and_kill() {
        let p = FakePlatform::new(None);
        let mut proc = p
            .spawn_engine(&EngineSpec::default(), Path::new("x"))
            .unwrap();
        assert_eq!(p.spawns(), 1);
        assert_eq!(proc.try_wait().unwrap(), None);
        p.last_engine()
            .unwrap()
            .alive
            .store(false, Ordering::SeqCst);
        assert_eq!(proc.try_wait().unwrap(), Some(0));
    }
}
