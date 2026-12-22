//! Gateway launch configuration derived from the agent config (contract §4.1).
use crate::config::Config;
use crate::health::truthy;
use serde_json::Value;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    WebSockets,
    WebRtc,
}

#[derive(Debug, Clone)]
pub struct Timing {
    pub busy_hold: Duration,
    pub connect_quiet: Duration,
    pub ws_heartbeat: Duration,
    pub grace: Duration,
    pub stall_rearm: Duration,
    /// How long a viewer waits for a frame before the engine is asked for one.
    pub starve_probe: Duration,
    pub state_flush: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            busy_hold: Duration::from_secs(300),
            connect_quiet: Duration::from_secs(5),
            ws_heartbeat: Duration::from_secs(6),
            grace: Duration::from_secs(60),
            stall_rearm: Duration::from_secs(2),
            starve_probe: Duration::from_secs(5),
            state_flush: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub listen: SocketAddr,
    pub upstream_port: u16,
    pub user: String,
    pub password: String,
    pub state_path: PathBuf,
    pub icon_dir: PathBuf,
    pub hostname: String,
    pub idle_timeout_s: u64,
    pub idle_warn_s: u64,
    pub idle_enabled: bool,
    pub transport: Transport,
    pub max_session_s: u64,
    pub webrtc_off: bool,
    pub timing: Timing,
}

/// Non-negative whole seconds from a JSON number or numeric string; anything else
/// (null, negative, garbage) is the default.
fn secs(v: Option<&Value>, default: u64) -> u64 {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match n {
        Some(f) if f.is_finite() && f >= 0.0 => f as u64,
        _ => default,
    }
}

impl GatewayConfig {
    pub fn from_settings(cfg: &Config, upstream_port: u16, hostname: &str) -> GatewayConfig {
        let ss = &cfg.stream_settings;
        let dir = cfg.state_dir();
        GatewayConfig {
            listen: SocketAddr::from(([0, 0, 0, 0], cfg.port)),
            upstream_port,
            user: cfg.selkies_user.clone(),
            password: cfg.selkies_password.clone(),
            state_path: dir.join("gw_state.json"),
            icon_dir: dir.to_path_buf(),
            hostname: hostname.to_string(),
            idle_timeout_s: secs(ss.get("idle_timeout_s"), 0),
            idle_warn_s: secs(ss.get("idle_warn_lead_s"), 60),
            idle_enabled: ss.get("idle_timeout_enabled").is_some_and(truthy),
            transport: if ss.get("transport").and_then(Value::as_str) == Some("webrtc") {
                Transport::WebRtc
            } else {
                Transport::WebSockets
            },
            max_session_s: secs(ss.get("max_session_s"), 0),
            webrtc_off: ss.get("turn_budget_paused").is_some_and(truthy),
            timing: Timing::default(),
        }
    }

    pub fn idle_active(&self) -> bool {
        self.idle_enabled && self.idle_timeout_s > 0
    }

    /// How long another tab's input keeps the seat: the idle timeout, else the busy hold.
    pub fn hold(&self) -> Duration {
        if self.idle_active() {
            Duration::from_secs(self.idle_timeout_s)
        } else {
            self.timing.busy_hold
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn from(ss: serde_json::Value) -> GatewayConfig {
        let cfg: Config = serde_json::from_value(json!({
            "server":"https://p","agent_token":"t","port":8443,"selkies_user":"styx",
            "selkies_password":"pw","install_dir":"/state","stream_settings":ss}))
        .unwrap();
        GatewayConfig::from_settings(&cfg, 9000, "host1")
    }

    #[test]
    fn gateway_config_null_idle_disables() {
        let g = from(
            json!({"idle_timeout_s":null,"idle_warn_lead_s":null,"idle_timeout_enabled":true}),
        );
        assert_eq!(
            (g.idle_timeout_s, g.idle_warn_s, g.idle_active()),
            (0, 60, false)
        );
    }
    #[test]
    fn gateway_config_max_session_null_is_zero() {
        assert_eq!(from(json!({"max_session_s":null})).max_session_s, 0);
        assert_eq!(from(json!({"max_session_s":7200})).max_session_s, 7200);
    }
    #[test]
    fn gateway_config_negative_and_garbage_are_defaults() {
        let g = from(json!({"idle_timeout_s":-5,"idle_warn_lead_s":"x","max_session_s":-1}));
        assert_eq!(
            (g.idle_timeout_s, g.idle_warn_s, g.max_session_s),
            (0, 60, 0)
        );
    }
    #[test]
    fn gateway_config_mapping() {
        let g = from(
            json!({"idle_timeout_s":900,"idle_warn_lead_s":30,"idle_timeout_enabled":true,
            "transport":"webrtc","turn_budget_paused":true}),
        );
        assert_eq!(g.listen.to_string(), "0.0.0.0:8443");
        assert_eq!(g.upstream_port, 9000);
        assert_eq!(
            (g.user.as_str(), g.password.as_str(), g.hostname.as_str()),
            ("styx", "pw", "host1")
        );
        assert_eq!(
            g.state_path,
            std::path::PathBuf::from("/state/gw_state.json")
        );
        assert_eq!(g.icon_dir, std::path::PathBuf::from("/state"));
        assert_eq!((g.idle_timeout_s, g.idle_warn_s), (900, 30));
        assert!(g.idle_active() && g.webrtc_off);
        assert_eq!(g.transport, Transport::WebRtc);
        assert_eq!(g.hold(), Duration::from_secs(900));
    }
    #[test]
    fn idle_disabled_uses_busy_hold() {
        let g = from(json!({"idle_timeout_s":900}));
        assert!(!g.idle_active());
        assert_eq!(g.hold(), Duration::from_secs(300));
        assert_eq!(g.transport, Transport::WebSockets);
        assert!(!g.webrtc_off);
    }
    #[test]
    fn timing_defaults() {
        let t = Timing::default();
        assert_eq!(
            (
                t.busy_hold,
                t.connect_quiet,
                t.ws_heartbeat,
                t.grace,
                t.stall_rearm,
                t.starve_probe,
                t.state_flush
            ),
            (
                Duration::from_secs(300),
                Duration::from_secs(5),
                Duration::from_secs(6),
                Duration::from_secs(60),
                Duration::from_secs(2),
                Duration::from_secs(5),
                Duration::from_secs(5)
            )
        );
    }
}
