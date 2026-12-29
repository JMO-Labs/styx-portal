//! `doctor`: what an operator checks first when a workstation does not stream.
use crate::config::Config;
use crate::health::{heartbeat_age, status_line};
use crate::platform::{EngineSpec, Platform};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// The portal sets the heartbeat's interval (10 s by default); one older than this has stopped.
const HEARTBEAT_STALE_S: f64 = 120.0;

/// The report and whether every check that matters passed. Reads and connects locally only: the last
/// heartbeat already shows whether the portal, its certificate and the token are good.
pub fn doctor(cfg: &Config, p: &dyn Platform, now: f64) -> (String, bool) {
    let mut out = String::new();
    let mut ok = true;
    let mut check = |label: &str, good: bool, required: bool, detail: &str| {
        let mark = match (good, required) {
            (true, _) => "ok",
            (false, true) => "FAIL",
            (false, false) => "note",
        };
        out += &format!("  [{mark}] {label}: {detail}\n");
        ok &= good || !required;
    };

    let mut spec = EngineSpec::default();
    p.decorate_engine(&mut spec);
    let engine = spec.program.display().to_string();
    check("engine installed", spec.program.is_file(), true, &engine);

    let hw = p.hw_encoders();
    let found = if hw.is_empty() {
        "none, the CPU encodes".to_string()
    } else {
        hw.join(", ")
    };
    check("hardware encoders", !hw.is_empty(), false, &found);

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, cfg.port));
    let up = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok();
    check("gateway listening", up, true, &format!("port {}", cfg.port));

    let (line, code) = status_line(cfg.state_dir(), now);
    let fresh = heartbeat_age(cfg.state_dir(), now).is_some_and(|age| age < HEARTBEAT_STALE_S);
    check("portal heartbeat", code == 0 && fresh, true, &line);

    let logs = cfg.state_dir().join("logs");
    out += &match ok {
        true => "All checks passed.".to_string(),
        false => format!("Some checks failed. Logs: {}", logs.display()),
    };
    (out, ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::now_unix;
    use crate::health::{write_state_err, write_state_ok};
    use crate::testing::FakePlatform;

    fn config(dir: &std::path::Path, port: u16) -> Config {
        serde_json::from_value(serde_json::json!({
            "server": "https://portal", "agent_token": "SECRET", "selkies_password": "SECRET",
            "port": port, "install_dir": dir,
        }))
        .unwrap()
    }

    #[test]
    fn a_healthy_workstation_passes_and_a_stopped_one_does_not() {
        let d = tempfile::tempdir().unwrap();
        let engine = d.path().join("selkies");
        std::fs::write(&engine, "").unwrap();
        let p = FakePlatform::new(None);
        p.set_program(&engine);
        let gw = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = config(d.path(), gw.local_addr().unwrap().port());
        write_state_ok(d.path(), "online");
        let (text, ok) = doctor(&cfg, &p, now_unix());
        assert!(ok, "{text}");
        assert!(!text.contains("SECRET"));

        let (text, ok) = doctor(&cfg, &p, now_unix() + 600.0);
        assert!(!ok && text.contains("[FAIL] portal heartbeat"), "{text}");

        write_state_err(d.path(), "401 unauthorized");
        drop(gw);
        std::fs::remove_file(&engine).unwrap();
        let (text, ok) = doctor(&cfg, &p, now_unix());
        assert!(!ok);
        for want in [
            "[FAIL] engine installed",
            "[FAIL] gateway listening",
            "401 unauthorized",
        ] {
            assert!(text.contains(want), "{want} missing in:\n{text}");
        }
    }
}
