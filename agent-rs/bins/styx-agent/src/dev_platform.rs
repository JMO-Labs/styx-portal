//! Linux development `Platform`: just enough to run the core against a local engine.
//! Never reads or writes the Python agent's config or state.
use serde_json::{Map, Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use styx_core::platform::{EngineProcess, EngineSpec, HostInfo, Platform};

pub struct DevPlatform;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
}

fn pretty_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_string())
        })
        .unwrap_or_default()
}

impl Platform for DevPlatform {
    fn platform(&self) -> &'static str {
        "linux"
    }
    fn display_server(&self) -> &'static str {
        "virtual"
    }
    fn host_info(&self) -> HostInfo {
        HostInfo {
            hostname: std::fs::read_to_string("/proc/sys/kernel/hostname")
                .unwrap_or_default()
                .trim()
                .to_string(),
            os_info: json!({"pretty_name": pretty_name()}),
            gpu_info: json!({}),
        }
    }
    fn default_config_path(&self) -> PathBuf {
        home().join(".config/styx-agent-rs/config.json")
    }
    fn hw_encoders(&self) -> Vec<String> {
        vec![]
    }
    fn engine_id(&self) -> String {
        "selkies-rs 2.3.0".into()
    }
    fn decorate_engine(&self, spec: &mut EngineSpec) {
        spec.program = std::env::var_os("STYX_ENGINE")
            .map(PathBuf::from)
            .unwrap_or_else(|| "selkies".into());
        if let Some(p) = std::env::var_os("PATH") {
            spec.env
                .insert("PATH".into(), p.to_string_lossy().into_owned());
        }
    }
    fn spawn_engine(&self, spec: &EngineSpec, log: &Path) -> io::Result<Box<dyn EngineProcess>> {
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)?;
        let child = Command::new(&spec.program)
            .args(&spec.args)
            .env_clear()
            .envs(&spec.env)
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()?;
        Ok(Box::new(child))
    }
    fn files_dir(&self) -> Option<PathBuf> {
        Some(home().join("Downloads"))
    }
    fn health_extra(&self) -> Map<String, Value> {
        Map::new()
    }
    fn launch_updater(&self, config: &Path, target: &str) -> io::Result<()> {
        use std::os::unix::process::CommandExt;
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/tmp".into());
        let copy = dir.join("styx-agent-updater");
        std::fs::copy(std::env::current_exe()?, &copy)?;
        Command::new(&copy)
            .arg("update")
            .arg("--config")
            .arg(config)
            .arg("--target")
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0) // outside our own process group
            .spawn()?;
        Ok(())
    }
    fn updater_running(&self) -> bool {
        false
    }
}
