//! Run as SYSTEM in session 0, like the service:
//! `PsExec64 -s <this test exe> --ignored --nocapture`.
#![cfg(windows)]
use std::time::{Duration, Instant};
use styx_core::platform::{EngineProcess, EngineSpec};
use styx_win::launch::spawn_in_console;
use styx_win::session::{console_session, process_session};

#[test]
#[ignore = "needs SYSTEM and a console session; run via PsExec64 -s"]
fn engine_starts_in_console_session_with_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("e.log");
    let spec = EngineSpec {
        program: r"C:\Windows\System32\cmd.exe".into(),
        args: [
            "/c",
            "echo",
            "hi",
            "&",
            "ping",
            "-n",
            "6",
            "127.0.0.1",
            ">nul",
        ]
        .map(String::from)
        .to_vec(),
        env: [("STYX_PROBE".to_string(), "1".to_string())].into(),
    };
    let mut p = spawn_in_console(&spec, &log).unwrap();
    let console = console_session().expect("a console session");
    assert_eq!(p.session_id(), Some(console));
    let pid = p.id().unwrap();
    assert_eq!(
        process_session(pid),
        Some(console),
        "child must live in the console session"
    );
    let end = Instant::now() + Duration::from_secs(15);
    while p.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "child did not exit");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(std::fs::read_to_string(&log).unwrap().contains("hi"));
}
