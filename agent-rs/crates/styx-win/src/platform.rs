//! `WinPlatform`: the `styx_core::platform::Platform` implementation for Windows.
use crate::privacy::Privacy;
use crate::{files, fmt, host, launch};
use serde_json::{Map, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use styx_core::platform::{EngineProcess, EngineSpec, HostInfo, Platform};

pub struct WinPlatform {
    updater: Mutex<Option<std::process::Child>>,
    privacy: Privacy,
}

impl Default for WinPlatform {
    fn default() -> Self {
        WinPlatform {
            updater: Mutex::default(),
            privacy: Privacy::new(state_dir()),
        }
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
    fn health_extra(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("seat_shell".into(), "console".into());
        m.insert("privacy".into(), self.privacy.status().into());
        m
    }
    fn stream_active(&self, active: bool) {
        self.privacy.on_stream(active);
    }
    fn start(&self) {
        self.privacy.recover();
    }
    fn stop(&self) {
        self.privacy.stop();
    }
    fn apply_settings(&self, settings: &Value) {
        let on = settings.get("privacy_mode").and_then(Value::as_bool);
        self.privacy.set_enabled(on.unwrap_or(true));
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
    fn launch_updater(&self, _config: &Path, _target: &str) -> io::Result<()> {
        Err(io::Error::other("windows updater not implemented yet"))
    }
    fn updater_running(&self) -> bool {
        self.updater
            .lock()
            .unwrap()
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}
