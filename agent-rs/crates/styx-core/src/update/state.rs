//! `update-state.json`: the updater's progress and the agent's health gate (contract §9.3, §9.6).
use crate::fsutil::{now_unix, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;
use std::path::Path;

pub const UPDATE_STATE_FILE: &str = "update-state.json";
const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    Updating,
    Ok,
    Failed,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateState {
    pub state: UpdateStatus,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub error: Option<String>,
    pub at: f64,
}

impl UpdateState {
    pub fn new(state: UpdateStatus, from: &str, to: &str, error: Option<String>) -> Self {
        Self {
            state,
            from: from.into(),
            to: to.into(),
            error,
            at: now_unix(),
        }
    }
}

pub fn read(dir: &Path) -> Option<UpdateState> {
    serde_json::from_slice(&std::fs::read(dir.join(UPDATE_STATE_FILE)).ok()?).ok()
}

pub fn write(dir: &Path, s: &UpdateState) -> io::Result<()> {
    let mut s = s.clone();
    s.error = s.error.map(|e| e.chars().take(MAX_ERROR_CHARS).collect());
    let data = serde_json::to_vec(&s).map_err(io::Error::other)?;
    write_atomic(&dir.join(UPDATE_STATE_FILE), &data)
}

/// The whole file as sent in `health.update`; `None` when absent or unparsable.
pub fn report(dir: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(dir.join(UPDATE_STATE_FILE)).ok()?).ok()
}

/// Flip `updating → ok` when the running agent is the target version.
pub fn confirm(dir: &Path, version: &str) -> bool {
    let Some(mut v) = report(dir) else {
        return false;
    };
    if v["state"] != "updating" || v["to"] != version {
        return false;
    }
    v["state"] = Value::from("ok");
    serde_json::to_vec(&v)
        .ok()
        .is_some_and(|d| write_atomic(&dir.join(UPDATE_STATE_FILE), &d).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn put(d: &Path, v: Value) {
        std::fs::write(d.join(UPDATE_STATE_FILE), v.to_string()).unwrap();
    }

    #[test]
    fn v11_17_confirm() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            json!({"state":"updating","from":"0.9.30","to":"0.9.31","error":null,"at":1.0}),
        );
        assert!(!confirm(d.path(), "0.9.30"));
        assert_eq!(read(d.path()).unwrap().state, UpdateStatus::Updating);
        assert!(confirm(d.path(), "0.9.31"));
        let s = read(d.path()).unwrap();
        assert_eq!(
            (s.state, s.from.as_str(), s.to.as_str()),
            (UpdateStatus::Ok, "0.9.30", "0.9.31")
        );
        assert!(!confirm(d.path(), "0.9.31"), "already ok: untouched");
        assert!(!d.path().join("update-state.json.tmp").exists());
    }
    #[test]
    fn v11_17_report_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(report(d.path()).is_none());
        std::fs::write(d.path().join(UPDATE_STATE_FILE), "garbage").unwrap();
        assert!(report(d.path()).is_none());
    }
    #[test]
    fn report_is_raw_file_json() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            json!({"state":"failed","from":"1","to":"2","error":"x","at":5.0,"extra":1}),
        );
        assert_eq!(report(d.path()).unwrap()["extra"], 1);
    }
    #[test]
    fn write_truncates_error_and_roundtrips() {
        let d = tempfile::tempdir().unwrap();
        let s = UpdateState {
            state: UpdateStatus::RolledBack,
            from: "1".into(),
            to: "2".into(),
            error: Some("é".repeat(900)),
            at: 7.0,
        };
        write(d.path(), &s).unwrap();
        let back = read(d.path()).unwrap();
        assert_eq!(back.state, UpdateStatus::RolledBack);
        assert_eq!(back.error.unwrap().chars().count(), 500);
        assert_eq!(report(d.path()).unwrap()["state"], "rolled_back");
    }
}
