#![cfg(feature = "test-util")]
mod support;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use styx_core::agent::{Agent, LoopTiming, PassOutcome, RunExit, RunOptions, exit_code};
use styx_core::agent_run::run;
use styx_core::settings::RestartKey;
use styx_core::testing::FakePlatform;
use support::FakePortal;
use tokio_util::sync::CancellationToken;

const HB: &str = "/api/agent/heartbeat";

struct Env {
    portal: FakePortal,
    platform: Arc<FakePlatform>,
    dir: tempfile::TempDir,
    cfg_path: PathBuf,
}

fn ok_body(settings: Value) -> String {
    json!({"state":"ok","stream_settings":settings,"heartbeat_interval_s":30}).to_string()
}

async fn env() -> Env {
    let portal = support::start_plain().await;
    portal.state.set_json(HB, &ok_body(json!({})));
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.json");
    let cfg = json!({"server": portal.url("http"), "agent_token":"t", "port":0,
        "selkies_user":"styx","selkies_password":"pw","install_dir":dir.path()});
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();
    Env {
        portal,
        platform: Arc::new(FakePlatform::new(None)),
        dir,
        cfg_path,
    }
}

impl Env {
    fn opts(&self) -> RunOptions {
        RunOptions {
            config_path: self.cfg_path.clone(),
            agent_version: "0.1.0",
            timing: LoopTiming::default(),
        }
    }
    async fn agent(&self) -> Agent {
        Agent::new(self.platform.clone(), self.opts())
            .await
            .unwrap()
    }
    fn set_hb(&self, body: &str) {
        self.portal.state.set_json(HB, body);
    }
    fn state_json(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.dir.path().join("state.json")).unwrap()).unwrap()
    }
    fn last_hb(&self) -> Value {
        let r = self.portal.state.requests_to(HB);
        serde_json::from_slice(&r.last().unwrap().1).unwrap()
    }
    fn write_gw_state(&self, conns: u64) {
        std::fs::write(
            self.dir.path().join("gw_state.json"),
            json!({"active_connections":conns,"ts":0.0}).to_string(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn first_pass_spawns_and_heartbeats() {
    let e = env().await;
    let mut a = e.agent().await;
    assert_eq!(a.pass().await, PassOutcome::Sleep(Duration::from_secs(30)));
    assert_eq!(e.platform.spawns(), 1);
    assert_eq!(e.portal.state.requests_to(HB).len(), 1);
    let hb = e.last_hb();
    assert_eq!(hb["status"], "online");
    assert_eq!(hb["health"]["agent_version"], "0.1.0");
    assert_eq!(hb["health"]["gateway_alive"], true);
    assert_eq!(e.state_json()["ok"], true);
    a.pass().await;
    assert_eq!(e.platform.spawns(), 1, "engine kept");
}

#[tokio::test]
async fn revoked_pass_returns_revoked() {
    let e = env().await;
    e.set_hb(r#"{"state":"revoked","stream_settings":{}}"#);
    let mut a = e.agent().await;
    assert!(matches!(a.pass().await, PassOutcome::Revoked));
    assert_eq!(e.state_json()["state"], "revoked");
    let r = run(e.platform.clone(), e.opts(), CancellationToken::new()).await;
    assert_eq!(exit_code(&r), 3);
}

#[test]
fn exit_code_revoked_is_3() {
    assert_eq!(exit_code(&Ok(RunExit::Revoked)), 3);
    assert_eq!(exit_code(&Ok(RunExit::Stopped)), 0);
    assert_eq!(exit_code(&Err(anyhow::anyhow!("x"))), 1);
}

#[tokio::test]
async fn malformed_heartbeat_is_failed_pass() {
    let e = env().await;
    let mut a = e.agent().await;
    for body in ["garbage", r#"{"foo":1}"#, r#"{"state":5}"#] {
        e.set_hb(body);
        assert_eq!(a.pass().await, PassOutcome::Sleep(Duration::from_secs(30)));
        let s = e.state_json();
        assert_eq!(s["ok"], false);
        assert!(
            s["error"]
                .as_str()
                .unwrap()
                .starts_with("bad heartbeat response"),
            "{s}"
        );
    }
    e.set_hb(&ok_body(json!({})));
    a.pass().await;
    assert_eq!(e.state_json()["ok"], true);
}

#[tokio::test]
async fn http_401_keeps_retrying() {
    let e = env().await;
    e.portal.state.set(HB, 401, "application/json", b"{}");
    let mut a = e.agent().await;
    assert_eq!(a.pass().await, PassOutcome::Sleep(Duration::from_secs(30)));
    assert_eq!(e.state_json()["ok"], false);
    e.set_hb(&ok_body(json!({})));
    a.pass().await;
    assert_eq!(e.state_json()["ok"], true);
}

#[tokio::test]
async fn shutdown_interrupts_sleep() {
    let e = env().await;
    let stop = CancellationToken::new();
    let h = tokio::spawn(run(e.platform.clone(), e.opts(), stop.clone()));
    while e.portal.state.requests_to(HB).is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let t0 = std::time::Instant::now();
    stop.cancel();
    let r = tokio::time::timeout(Duration::from_secs(1), h)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(r, Ok(RunExit::Stopped)));
    assert!(t0.elapsed() < Duration::from_secs(1));
    assert!(
        !e.platform
            .last_engine()
            .unwrap()
            .alive
            .load(std::sync::atomic::Ordering::SeqCst)
    );
}

#[tokio::test]
async fn settings_change_is_immediate_and_saved() {
    let e = env().await;
    let mut a = e.agent().await;
    a.pass().await;
    let addr = a.gateway_addr().unwrap();
    e.set_hb(&ok_body(json!({"framerate":30})));
    assert_eq!(a.pass().await, PassOutcome::Immediate);
    let saved: Value = serde_json::from_slice(&std::fs::read(&e.cfg_path).unwrap()).unwrap();
    assert_eq!(saved["stream_settings"]["framerate"], 30);
    assert_eq!(saved["agent_token"], "t");
    assert_eq!(a.pass().await, PassOutcome::Sleep(Duration::from_secs(30)));
    assert_eq!(e.platform.spawns(), 2, "engine restarted");
    assert_ne!(a.gateway_addr().unwrap(), addr, "gateway restarted");
    assert!(a.pending().is_none());
}

#[tokio::test]
async fn idle_key_change_restarts_gateway_only_with_viewers() {
    let e = env().await;
    let mut a = e.agent().await;
    a.pass().await;
    let addr = a.gateway_addr().unwrap();
    e.write_gw_state(1);
    e.set_hb(&ok_body(json!({"idle_timeout_s":5})));
    assert_eq!(a.pass().await, PassOutcome::Immediate);
    e.write_gw_state(1);
    a.pass().await;
    assert_ne!(a.gateway_addr().unwrap(), addr, "gateway restarted");
    assert_eq!(
        e.platform.spawns(),
        1,
        "engine untouched while a viewer is connected"
    );
    assert_eq!(a.pending().unwrap().keys, vec![RestartKey::Engine]);
}

#[tokio::test]
async fn transport_change_deletes_stream_mode() {
    let e = env().await;
    let mut a = e.agent().await;
    e.set_hb(&ok_body(json!({"transport":"websockets"})));
    a.pass().await;
    let f = e.dir.path().join("stream-mode");
    std::fs::write(&f, "websockets").unwrap();
    e.set_hb(&ok_body(json!({"transport":"webrtc"})));
    a.pass().await;
    assert!(!f.exists());
}

#[tokio::test]
async fn disconnect_clients_restarts_gateway() {
    let e = env().await;
    let mut a = e.agent().await;
    a.pass().await;
    let addr = a.gateway_addr().unwrap();
    e.set_hb(
        &json!({"state":"ok","stream_settings":{},"disconnect_clients":true,"disconnect_reason":"idle"})
            .to_string(),
    );
    a.pass().await;
    assert!(a.gateway_addr().is_none());
    e.set_hb(&ok_body(json!({})));
    a.pass().await;
    assert_ne!(a.gateway_addr().unwrap(), addr);
    assert_eq!(e.platform.spawns(), 1);
}

#[tokio::test]
async fn update_trigger_launches_updater_once() {
    let e = env().await;
    e.set_hb(&json!({"state":"ok","stream_settings":{},"update":{"version":"0.2.0"}}).to_string());
    let mut a = e.agent().await;
    a.pass().await;
    assert_eq!(e.platform.updater_targets(), vec!["0.2.0".to_string()]);
}

#[tokio::test]
async fn confirm_after_update() {
    let e = env().await;
    std::fs::write(
        e.dir.path().join("update-state.json"),
        json!({"state":"updating","from":"0.0.9","to":"0.1.0","error":null,"at":1.0}).to_string(),
    )
    .unwrap();
    let mut a = e.agent().await;
    a.pass().await;
    let s: Value =
        serde_json::from_slice(&std::fs::read(e.dir.path().join("update-state.json")).unwrap())
            .unwrap();
    assert_eq!(s["state"], "ok");
    assert_eq!(e.last_hb()["health"]["update"]["state"], "updating");
}

#[tokio::test]
async fn kill_flag_restarts_engine() {
    let e = env().await;
    let mut a = e.agent().await;
    a.pass().await;
    let flag = e.dir.path().join("gw_state.json.kill");
    std::fs::write(&flag, "idle").unwrap();
    a.cut_stream().await;
    assert!(!flag.exists());
    a.pass().await;
    assert_eq!(e.platform.spawns(), 2);
}

#[tokio::test]
async fn health_uses_platform_extra() {
    let e = env().await;
    let mut extra = serde_json::Map::new();
    extra.insert("privacy".into(), json!("ok"));
    e.platform.set_health_extra(extra);
    let mut a = e.agent().await;
    a.pass().await;
    assert_eq!(e.last_hb()["health"]["privacy"], "ok");
}

#[tokio::test]
async fn engine_down_reports_error_status() {
    let e = env().await;
    e.platform.fail_spawn(true);
    let mut a = e.agent().await;
    a.pass().await;
    let hb = e.last_hb();
    assert_eq!(hb["status"], "error");
    assert!(
        hb["last_error"]
            .as_str()
            .unwrap()
            .starts_with("engine setup failed")
    );
}

#[tokio::test]
async fn the_portal_hold_command_reaches_the_platform() {
    let e = env().await;
    let mut a = e.agent().await;
    e.set_hb(&json!({"state":"ok","stream_settings":{},"hold":"release"}).to_string());
    a.pass().await;
    assert_eq!(
        styx_core::platform::Platform::hold(&*e.platform),
        Some("released")
    );
    e.set_hb(&json!({"state":"ok","stream_settings":{},"hold":"resume"}).to_string());
    a.pass().await;
    assert_eq!(styx_core::platform::Platform::hold(&*e.platform), None);
}
