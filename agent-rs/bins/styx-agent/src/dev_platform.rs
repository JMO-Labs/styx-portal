//! Linux development `Platform`: just enough to run the core against a local engine.
//! Never reads or writes the Python agent's config or state.
use serde_json::{Map, Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use styx_core::platform::{EngineProcess, EngineSpec, HostInfo, Platform};

#[derive(Default)]
pub struct DevPlatform {
    /// The updater we started; `updater_running` checks this exact child.
    updater: Mutex<Option<Child>>,
}

/// Fresh private copy of `src` at `dest`: any existing entry (a planted symlink included)
/// is removed first, then created exclusively, without following links, mode 0700.
pub fn copy_private(src: &Path, dest: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::remove_file(dest) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dest)?;
    io::copy(&mut std::fs::File::open(src)?, &mut out)?;
    Ok(())
}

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
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        use std::os::unix::process::CommandExt;
        // never a shared directory: the copy lives in the agent's own state dir
        let state_dir = styx_core::config::Config::load(config)
            .map_err(io::Error::other)?
            .install_dir;
        let dir = state_dir.join("updater");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        let copy = dir.join("styx-agent-updater");
        copy_private(&std::env::current_exe()?, &copy)?;
        let child = Command::new(&copy)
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
        *self.updater.lock().unwrap() = Some(child);
        Ok(())
    }
    fn updater_running(&self) -> bool {
        let mut g = self.updater.lock().unwrap();
        match g.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => true,
            Some(_) => {
                *g = None;
                false
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn planted_symlink_is_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::write(&src, "binary").unwrap();
        let victim = d.path().join("victim");
        std::fs::write(&victim, "precious").unwrap();
        let dest = d.path().join("updater");
        symlink(&victim, &dest).unwrap();
        copy_private(&src, &dest).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");
        assert!(
            !std::fs::symlink_metadata(&dest)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "binary");
        assert_eq!(std::fs::metadata(&dest).unwrap().mode() & 0o777, 0o700);
    }

    #[test]
    fn existing_file_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::write(&src, "new").unwrap();
        let dest = d.path().join("u");
        std::fs::write(&dest, "attacker").unwrap();
        copy_private(&src, &dest).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "new");
    }

    #[test]
    fn no_updater_is_not_running() {
        assert!(!DevPlatform::default().updater_running());
    }
}
