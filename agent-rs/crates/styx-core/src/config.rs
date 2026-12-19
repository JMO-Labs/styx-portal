//! Agent config file (`config.json`), contract §1.
use crate::fsutil::write_atomic_private;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("Config missing at {} — re-run enrollment.", .0.display())]
    Missing(PathBuf),
    #[error("cannot read config: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed config: {0}")]
    Parse(#[from] serde_json::Error),
}

fn default_mode() -> String {
    "mirror".into()
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub server: String,
    pub agent_token: String,
    #[serde(default)]
    pub workstation_id: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub selkies_user: String,
    #[serde(default)]
    pub selkies_password: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "empty_object")]
    pub stream_settings: Value,
    #[serde(default)]
    pub install_dir: PathBuf,
    #[serde(default)]
    pub ca_pin: String,
    #[serde(default)]
    pub server_cert: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ConfigError::Missing(path.to_path_buf()));
            }
            Err(e) => return Err(e.into()),
        };
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        write_atomic_private(path, &data)
    }

    pub fn state_dir(&self) -> &Path {
        &self.install_dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(extra: bool) -> String {
        let mut v = json!({"server":"https://p","agent_token":"t","workstation_id":"w","port":8443,
            "selkies_user":"styx","selkies_password":"pw","install_dir":"/tmp/x"});
        if extra {
            v["seat_socket_index"] = json!(3);
        }
        v.to_string()
    }

    #[test]
    fn config_roundtrip_keeps_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        std::fs::write(&p, sample(true)).unwrap();
        let c = Config::load(&p).unwrap();
        c.save(&p).unwrap();
        let c2 = Config::load(&p).unwrap();
        assert_eq!(c2.extra["seat_socket_index"], json!(3));
        assert_eq!(c2.mode, "mirror");
        assert!(!dir.path().join("config.json.tmp").exists());
    }

    #[test]
    fn config_missing_message() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("nope.json");
        let e = Config::load(&p).unwrap_err();
        assert_eq!(
            e.to_string(),
            format!("Config missing at {} — re-run enrollment.", p.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn config_save_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        std::fs::write(&p, sample(false)).unwrap();
        Config::load(&p).unwrap().save(&p).unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
