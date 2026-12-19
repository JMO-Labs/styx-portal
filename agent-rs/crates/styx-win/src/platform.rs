//! `WinPlatform`: the `styx_core::platform::Platform` implementation for Windows.
use crate::{fmt, host};
use serde_json::{Map, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use styx_core::platform::{EngineProcess, EngineSpec, HostInfo, Platform};

#[derive(Default)]
pub struct WinPlatform {
    updater: Mutex<Option<std::process::Child>>,
}

/// `%ProgramData%\Styx`: config, state, logs.
pub fn state_dir() -> PathBuf {
    host::program_data().join("Styx")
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
            .unwrap_or_default();
    }
    fn spawn_engine(&self, spec: &EngineSpec, log: &Path) -> io::Result<Box<dyn EngineProcess>> {
        // placeholder until the console-session launcher lands
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)?;
        let child = std::process::Command::new(&spec.program)
            .args(&spec.args)
            .envs(&spec.env)
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()?;
        Ok(Box::new(child))
    }
    fn files_dir(&self) -> Option<PathBuf> {
        None
    }
    fn health_extra(&self) -> Map<String, Value> {
        Map::new()
    }
    fn state_dir(&self) -> Option<PathBuf> {
        Some(state_dir())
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
