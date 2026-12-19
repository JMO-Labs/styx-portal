//! Wire types for the agent/enroll endpoints.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn thirty() -> u64 {
    30
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

#[derive(Debug, Clone, Serialize)]
pub struct HeartbeatRequest {
    pub status: String,
    pub last_error: Option<String>,
    pub health: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateTarget {
    pub version: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HeartbeatResponse {
    pub state: String,
    #[serde(default = "empty_object")]
    pub stream_settings: Value,
    #[serde(default = "thirty")]
    pub heartbeat_interval_s: u64,
    #[serde(default)]
    pub disconnect_clients: bool,
    #[serde(default)]
    pub disconnect_reason: Option<String>,
    #[serde(default)]
    pub icon_etag: String,
    #[serde(default)]
    pub update: Option<UpdateTarget>,
    /// One-shot: `"release"` hands the console to the person at the machine, `"resume"` ends that.
    #[serde(default)]
    pub hold: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterRequest {
    pub token: String,
    pub hostname: String,
    pub lan_ip: String,
    pub platform: String,
    pub display_server: String,
    pub gpu_info: Value,
    pub os_info: Value,
    pub agent_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisterResponse {
    pub workstation_id: String,
    pub agent_token: String,
    #[serde(default)]
    pub subdomain: String,
    pub selkies_user: String,
    pub selkies_password: String,
    pub port: u16,
    #[serde(default = "empty_object")]
    pub stream_settings: Value,
    #[serde(default = "thirty")]
    pub heartbeat_interval_s: u64,
}
