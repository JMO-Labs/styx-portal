//! Health payload, gateway-state readers and `state.json` (contract §3.2, §10, §11.15).
use crate::config::Config;
use crate::fsutil::{now_unix, write_atomic};
use crate::platform::Platform;
use serde_json::{Map, Value, json};
use std::path::Path;

/// `gw_state.json` as a JSON object, or `None` when missing, unparsable or not an object.
pub fn read_gw_state(path: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.is_object().then_some(v)
}

fn count(v: Option<&Value>) -> Option<u64> {
    v.and_then(Value::as_u64)
}

/// Live stream sockets; a dead gateway means no viewers whatever the file says.
pub fn active_connections(gw: Option<&Value>, gateway_alive: bool) -> u64 {
    if !gateway_alive {
        return 0;
    }
    count(gw.and_then(|g| g.get("active_connections"))).unwrap_or(0)
}

/// True when the state file reports at least one connection (no liveness check).
pub fn viewers_connected(gw: Option<&Value>) -> bool {
    count(gw.and_then(|g| g.get("active_connections"))).unwrap_or(0) > 0
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

pub fn idle_seconds(gw: Option<&Value>, gateway_alive: bool, now: f64) -> Option<f64> {
    if !gateway_alive {
        return None;
    }
    let ts = number(gw?.get("last_input_ts"))?;
    Some((now - ts).max(0.0))
}

pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Seconds a connected viewer has waited for video frames.
pub fn stream_starving_seconds(gw: Option<&Value>, gateway_alive: bool, now: f64) -> Option<f64> {
    if !gateway_alive {
        return None;
    }
    let g = gw?;
    if !truthy(g.get("stream_starving")?) {
        return None;
    }
    let since = number(g.get("starving_since"))?;
    Some((now - since).max(0.0))
}

/// Turns the gateway's running TURN total into per-heartbeat deltas.
#[derive(Debug, Default)]
pub struct TurnCounter {
    pub last_seen: u64,
}

impl TurnCounter {
    pub fn delta(&mut self, gw: Option<&Value>, gateway_alive: bool) -> u64 {
        if !gateway_alive {
            return 0;
        }
        let Some(total) = count(gw.and_then(|g| g.get("turn_bytes_total"))) else {
            return 0;
        };
        let last = std::mem::replace(&mut self.last_seen, total);
        if total >= last { total - last } else { total }
    }
}

/// The transport the running gateway was launched with (state file), else the portal's setting.
pub fn transport(gw: Option<&Value>, settings: &Value) -> &'static str {
    let t = gw
        .and_then(|g| g.get("transport"))
        .filter(|t| truthy(t))
        .or_else(|| settings.get("transport"));
    if t.and_then(Value::as_str) == Some("webrtc") {
        "webrtc"
    } else {
        "websockets"
    }
}

pub struct HealthInput<'a> {
    pub cfg: &'a Config,
    pub agent_version: &'a str,
    pub engine_alive: bool,
    pub gateway_alive: bool,
    pub gw: Option<&'a Value>,
    pub turn_bytes: u64,
    pub update: Option<Value>,
    pub now: f64,
}

pub fn health_payload(i: &HealthInput, p: &dyn Platform) -> Value {
    let gw = i.gw.filter(|_| i.gateway_alive);
    let mut m = Map::new();
    let mut put = |k: &str, v: Value| {
        m.insert(k.into(), v);
    };
    put("mode", json!(i.cfg.mode));
    put("engine", json!(p.engine_id()));
    put("agent_version", json!(i.agent_version));
    put("dri_node", json!(""));
    put("selkies_alive", json!(i.engine_alive));
    put("gateway_alive", json!(i.gateway_alive));
    put(
        "active_connections",
        json!(active_connections(gw, i.gateway_alive)),
    );
    put(
        "idle_seconds",
        json!(idle_seconds(gw, i.gateway_alive, i.now)),
    );
    put("turn_bytes", json!(i.turn_bytes));
    put("transport", json!(transport(gw, &i.cfg.stream_settings)));
    put("seat_shell", json!(i.cfg.mode));
    put("seat_restarts", json!(0));
    put("degraded", json!(false));
    put("seat_x11", json!(""));
    put("update", i.update.clone().unwrap_or(Value::Null));
    m.extend(p.health_extra());
    Value::Object(m)
}

const STATE_FILE: &str = "state.json";

pub fn write_state_ok(dir: &Path, state: &str) {
    let v = json!({"ts": now_unix(), "ok": true, "state": state});
    let _ = write_atomic(&dir.join(STATE_FILE), v.to_string().as_bytes());
}

pub fn write_state_err(dir: &Path, err: &str) {
    let v = json!({"ts": now_unix(), "ok": false, "error": err});
    let _ = write_atomic(&dir.join(STATE_FILE), v.to_string().as_bytes());
}

/// The last heartbeat's record and time.
fn last_heartbeat(dir: &Path) -> Option<(Value, f64)> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join(STATE_FILE)).ok()?).ok()?;
    let ts = number(v.get("ts"))?;
    Some((v, ts))
}

/// Seconds since the last heartbeat was tried.
pub fn heartbeat_age(dir: &Path, now: f64) -> Option<f64> {
    last_heartbeat(dir).map(|(_, ts)| now - ts)
}

/// `status` command text and exit code.
pub fn status_line(dir: &Path, now: f64) -> (String, i32) {
    let Some((v, ts)) = last_heartbeat(dir) else {
        return (
            "no heartbeat recorded yet — is the service running? (styx-agent status)".into(),
            1,
        );
    };
    let age = (now - ts) as i64;
    if v["ok"] == true {
        (format!("last heartbeat {age}s ago — ok"), 0)
    } else {
        let e = v.get("error").and_then(Value::as_str).unwrap_or("?");
        (format!("last heartbeat {age}s ago — FAILED: {e}"), 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakePlatform;
    use serde_json::json;

    const NOW: f64 = 1_760_000_000.0;

    #[test]
    fn v11_15_active_values() {
        assert_eq!(
            active_connections(Some(&json!({"active_connections":2})), true),
            2
        );
        assert_eq!(
            active_connections(Some(&json!({"active_connections":2})), false),
            0
        );
        assert_eq!(active_connections(None, true), 0);
        assert_eq!(
            active_connections(Some(&json!({"active_connections":-3})), true),
            0
        );
    }
    #[test]
    fn v11_15_active_bool_rejected() {
        assert_eq!(
            active_connections(Some(&json!({"active_connections":true})), true),
            0
        );
    }
    #[test]
    fn v11_15_not_json_is_none() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("gw_state.json");
        assert!(read_gw_state(&p).is_none());
        std::fs::write(&p, "not json").unwrap();
        assert!(read_gw_state(&p).is_none());
        std::fs::write(&p, r#"{"active_connections":2}"#).unwrap();
        assert_eq!(read_gw_state(&p).unwrap()["active_connections"], 2);
    }
    #[test]
    fn viewers_connected_rules() {
        assert!(viewers_connected(Some(&json!({"active_connections":1}))));
        assert!(!viewers_connected(Some(&json!({"active_connections":0}))));
        assert!(!viewers_connected(Some(
            &json!({"active_connections":true})
        )));
        assert!(!viewers_connected(None));
    }
    #[test]
    fn v11_15_starving() {
        let g = json!({"stream_starving":true,"starving_since":NOW-20.0});
        let s = stream_starving_seconds(Some(&g), true, NOW).unwrap();
        assert!((18.0..=25.0).contains(&s));
        assert_eq!(
            stream_starving_seconds(Some(&json!({"stream_starving":false})), true, NOW),
            None
        );
        assert_eq!(stream_starving_seconds(Some(&g), false, NOW), None);
        assert_eq!(stream_starving_seconds(None, true, NOW), None);
        assert_eq!(
            stream_starving_seconds(Some(&json!({"stream_starving":true})), true, NOW),
            None
        );
    }
    #[test]
    fn v11_15_idle_cases() {
        assert_eq!(idle_seconds(Some(&json!({})), true, NOW), None);
        assert_eq!(
            idle_seconds(Some(&json!({"last_input_ts":"x"})), true, NOW),
            None
        );
        assert_eq!(
            idle_seconds(Some(&json!({"last_input_ts":NOW-5.0})), false, NOW),
            None
        );
        assert_eq!(idle_seconds(None, true, NOW), None);
        assert_eq!(
            idle_seconds(Some(&json!({"last_input_ts":NOW-5.0})), true, NOW),
            Some(5.0)
        );
    }
    #[test]
    fn v11_15_idle_future_clamps() {
        assert_eq!(
            idle_seconds(Some(&json!({"last_input_ts": NOW + 50.0})), true, NOW),
            Some(0.0)
        );
    }
    #[test]
    fn v11_15_turn_sequence() {
        let mut t = TurnCounter::default();
        let g = |n: i64| json!({"turn_bytes_total": n});
        assert_eq!(t.delta(Some(&g(500)), true), 500);
        assert_eq!(t.delta(Some(&g(500)), true), 0);
        assert_eq!(t.delta(Some(&g(800)), true), 300);
        assert_eq!(t.delta(Some(&g(100)), true), 100);
        for bad in [g(-1), json!({"turn_bytes_total": true}), json!({})] {
            assert_eq!(t.delta(Some(&bad), true), 0);
        }
        assert_eq!(t.delta(Some(&g(100)), false), 0);
        assert_eq!(
            t.delta(Some(&g(150)), true),
            50,
            "last unchanged by invalid readings"
        );
    }
    #[test]
    fn transport_rules() {
        let s = json!({"transport":"webrtc"});
        assert_eq!(transport(None, &s), "webrtc");
        assert_eq!(
            transport(Some(&json!({"transport":"websockets"})), &s),
            "websockets"
        );
        assert_eq!(transport(Some(&json!({"transport":""})), &s), "webrtc");
        assert_eq!(transport(None, &json!({})), "websockets");
        assert_eq!(
            transport(Some(&json!({"transport":"junk"})), &json!({})),
            "websockets"
        );
    }

    fn cfg() -> Config {
        serde_json::from_value(
            json!({"server":"https://p","agent_token":"t","mode":"mirror","install_dir":"/x"}),
        )
        .unwrap()
    }

    #[test]
    fn payload_has_all_keys() {
        let c = cfg();
        let gw = json!({"active_connections":2,"last_input_ts":NOW-3.0,"turn_bytes_total":9,"transport":"webrtc"});
        let i = HealthInput {
            cfg: &c,
            agent_version: "0.1.0",
            engine_alive: true,
            gateway_alive: true,
            gw: Some(&gw),
            turn_bytes: 9,
            update: Some(json!({"state":"ok"})),
            now: NOW,
        };
        let h = health_payload(&i, &FakePlatform::new(None));
        assert_eq!(h["mode"], "mirror");
        assert_eq!(h["engine"], "fake-engine");
        assert_eq!(h["agent_version"], "0.1.0");
        assert_eq!(h["dri_node"], "");
        assert_eq!(h["selkies_alive"], true);
        assert_eq!(h["gateway_alive"], true);
        assert_eq!(h["active_connections"], 2);
        assert_eq!(h["idle_seconds"], 3.0);
        assert_eq!(h["turn_bytes"], 9);
        assert_eq!(h["transport"], "webrtc");
        assert_eq!(h["seat_shell"], "mirror");
        assert_eq!(h["seat_restarts"], 0);
        assert_eq!(h["degraded"], false);
        assert_eq!(h["seat_x11"], "");
        assert_eq!(h["update"]["state"], "ok");
    }
    #[test]
    fn payload_dead_gateway_and_no_update() {
        let c = cfg();
        let gw = json!({"active_connections":2,"last_input_ts":NOW});
        let i = HealthInput {
            cfg: &c,
            agent_version: "0.1.0",
            engine_alive: false,
            gateway_alive: false,
            gw: Some(&gw),
            turn_bytes: 0,
            update: None,
            now: NOW,
        };
        let h = health_payload(&i, &FakePlatform::new(None));
        assert_eq!(h["active_connections"], 0);
        assert_eq!(h["idle_seconds"], Value::Null);
        assert_eq!(h["update"], Value::Null);
        assert_eq!(h["selkies_alive"], false);
    }
    #[test]
    fn health_extra_overrides() {
        let c = cfg();
        let p = FakePlatform::new(None);
        p.set_health_extra(
            json!({"seat_shell":"console","privacy":"ok"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let i = HealthInput {
            cfg: &c,
            agent_version: "0.1.0",
            engine_alive: true,
            gateway_alive: true,
            gw: None,
            turn_bytes: 0,
            update: None,
            now: NOW,
        };
        let h = health_payload(&i, &p);
        assert_eq!(h["seat_shell"], "console");
        assert_eq!(h["privacy"], "ok");
    }
    #[test]
    fn state_files_and_status_line() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            status_line(d.path(), NOW),
            (
                "no heartbeat recorded yet — is the service running? (styx-agent status)".into(),
                1
            )
        );
        write_state_ok(d.path(), "ok");
        let st: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join("state.json")).unwrap())
                .unwrap();
        assert_eq!(
            (st["ok"].clone(), st["state"].clone()),
            (json!(true), json!("ok"))
        );
        let (line, code) = status_line(d.path(), crate::fsutil::now_unix() + 12.4);
        assert_eq!(code, 0);
        assert!(
            line.starts_with("last heartbeat 12s ago — ok")
                || line.starts_with("last heartbeat 11s ago — ok"),
            "{line}"
        );
        write_state_err(d.path(), "boom");
        let (line, code) = status_line(d.path(), crate::fsutil::now_unix());
        assert!(line.ends_with("— FAILED: boom"), "{line}");
        assert_eq!(code, 1);
        assert!(!d.path().join("state.json.tmp").exists());
    }
    #[test]
    fn status_line_failed_without_error_text() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("state.json"), r#"{"ts":100.0,"ok":false}"#).unwrap();
        assert_eq!(
            status_line(d.path(), 130.0),
            ("last heartbeat 30s ago — FAILED: ?".into(), 1)
        );
    }
}
