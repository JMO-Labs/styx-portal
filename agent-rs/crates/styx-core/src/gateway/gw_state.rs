//! `gw_state.json` (gateway → agent) and its sibling files (contract §5.9, §5.10).
use crate::fsutil::{write_atomic, write_atomic_unsynced};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize)]
pub struct GwState {
    pub turn_bytes_total: u64,
    pub transport: String,
    pub active_connections: u64,
    pub last_input_ts: f64,
    pub stream_starving: bool,
    pub starving_since: f64,
    pub ts: f64,
}

impl GwState {
    /// Atomic; I/O errors are ignored (the agent copes with a stale file). Written under the lock
    /// video and input share, so it never waits for the disk.
    pub fn write(&self, path: &Path) {
        if let Ok(data) = serde_json::to_vec(self) {
            let _ = write_atomic_unsynced(path, &data);
        }
    }
}

/// `<state>.kill`: the gateway asks the agent to restart the engine.
pub fn kill_path(state: &Path) -> PathBuf {
    let mut s = state.as_os_str().to_os_string();
    s.push(".kill");
    PathBuf::from(s)
}

/// Remember the viewer's transport pick next to the state file.
pub fn write_stream_mode(state: &Path, mode: &str) {
    let _ = write_atomic(&state.with_file_name("stream-mode"), mode.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_roundtrip_matches_python_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gw_state.json");
        let s = GwState {
            turn_bytes_total: 5,
            transport: "webrtc".into(),
            active_connections: 2,
            last_input_ts: 12.5,
            stream_starving: true,
            starving_since: 3.0,
            ts: 99.0,
        };
        s.write(&p);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        for k in [
            "turn_bytes_total",
            "transport",
            "active_connections",
            "last_input_ts",
            "stream_starving",
            "starving_since",
            "ts",
        ] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["active_connections"], 2);
        assert!(!d.path().join("gw_state.json.tmp").exists());
    }
    #[test]
    fn write_to_missing_dir_is_ignored() {
        GwState::default().write(std::path::Path::new("/nonexistent-dir/x/gw_state.json"));
    }
    #[test]
    fn kill_path_appends_suffix() {
        assert_eq!(
            kill_path(std::path::Path::new("/s/gw_state.json")),
            std::path::PathBuf::from("/s/gw_state.json.kill")
        );
    }
    #[test]
    fn stream_mode_beside_state() {
        let d = tempfile::tempdir().unwrap();
        write_stream_mode(&d.path().join("gw_state.json"), "webrtc");
        assert_eq!(
            std::fs::read_to_string(d.path().join("stream-mode")).unwrap(),
            "webrtc"
        );
    }
}
