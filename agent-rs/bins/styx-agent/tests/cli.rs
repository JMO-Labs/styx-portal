use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_styx-agent"))
}

#[test]
fn version_flag() {
    let o = bin().arg("--version").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("styx-agent {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn unknown_command_exits_2() {
    let o = bin().arg("bogus").output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains(
            "Unknown command: bogus (expected run|status|doctor|update|enroll|deregister|service)"
        ) || String::from_utf8_lossy(&o.stdout).contains(
            "Unknown command: bogus (expected run|status|doctor|update|enroll|deregister|service)"
        )
    );
}

#[test]
fn run_missing_config_exits_1() {
    let o = bin()
        .args(["run", "--config", "/nonexistent-dir/x.json"])
        .env("STYX_ENGINE", "/bin/sleep")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr)
            .contains("Config missing at /nonexistent-dir/x.json — re-run enrollment.")
    );
}

#[test]
fn status_reports_last_heartbeat() {
    let d = std::env::temp_dir().join(format!("styx-cli-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let cfg = d.join("config.json");
    std::fs::write(
        &cfg,
        format!(
            r#"{{"server":"https://p","agent_token":"t","install_dir":{:?}}}"#,
            d
        ),
    )
    .unwrap();
    let st = |ok: bool| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        std::fs::write(
            d.join("state.json"),
            if ok {
                format!(r#"{{"ts":{now},"ok":true,"state":"ok"}}"#)
            } else {
                format!(r#"{{"ts":{now},"ok":false,"error":"boom"}}"#)
            },
        )
        .unwrap();
        bin()
            .args(["status", "--config"])
            .arg(&cfg)
            .output()
            .unwrap()
    };
    let o = st(true);
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("— ok"));
    let o = st(false);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stdout).contains("FAILED: boom"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn update_requires_target() {
    let o = bin()
        .args(["update", "--config", "/nonexistent/x.json"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn update_missing_config_exits_1() {
    let o = bin()
        .args([
            "update",
            "--config",
            "/nonexistent/x.json",
            "--target",
            "0.2.0",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn enroll_requires_server_and_token() {
    let o = bin().arg("enroll").output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("E00: --token and --server are required."));
}

#[test]
fn deregister_without_config_is_ok() {
    let d = std::env::temp_dir().join(format!("styx-dereg-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let o = bin()
        .args(["deregister", "--config"])
        .arg(d.join("none.json"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&d);
}
