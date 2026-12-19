#![cfg(feature = "test-util")]
mod support;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use styx_core::portal::PortalClient;
use styx_core::update::dirswap::DirSwapInstaller;
use styx_core::update::runner::{GateTiming, run_update};
use styx_core::update::state;

const OLD: &[u8] = b"old-binary";
const NEW: &[u8] = b"new-binary-bytes";

struct Env {
    portal: support::FakePortal,
    client: PortalClient,
    state: tempfile::TempDir,
    install: tempfile::TempDir,
    restarts: Arc<AtomicUsize>,
}

fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

async fn env() -> Env {
    let portal = support::start_plain().await;
    let client = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    let install = tempfile::tempdir().unwrap();
    std::fs::write(install.path().join("agent.bin"), OLD).unwrap();
    Env {
        portal,
        client,
        state: tempfile::tempdir().unwrap(),
        install,
        restarts: Arc::new(AtomicUsize::new(0)),
    }
}

impl Env {
    fn manifest(&self, version: &str, files: Value, deps: Value) {
        self.portal.state.set_json(
            "/api/agent/update-manifest",
            &json!({"version":version,"files":files,"deps":deps}).to_string(),
        );
    }
    fn file(&self, remote: &str, local: &str, body: &[u8]) -> Value {
        self.portal.state.set(
            &format!("/api/enroll/{remote}"),
            200,
            "application/octet-stream",
            body,
        );
        json!({"remote":remote,"local":local,"sha256":sha(body),"size":body.len()})
    }
    /// Installer whose restart counts and, when `confirm`, plays the new agent confirming.
    fn installer(&self, confirm: bool) -> DirSwapInstaller {
        let (n, dir) = (self.restarts.clone(), self.state.path().to_path_buf());
        DirSwapInstaller::new(
            self.install.path().to_path_buf(),
            "0.1.0",
            Box::new(move || {
                if n.fetch_add(1, Ordering::SeqCst) == 0 && confirm {
                    state::confirm(&dir, "0.2.0");
                }
                Ok(())
            }),
        )
    }
    async fn run(&self, confirm: bool, gate: GateTiming) -> Result<(), String> {
        run_update(
            &self.client,
            self.state.path(),
            "0.1.0",
            "0.2.0",
            &self.installer(confirm),
            gate,
        )
        .await
    }
    fn st(&self) -> state::UpdateState {
        state::read(self.state.path()).unwrap()
    }
    fn installed(&self) -> Vec<u8> {
        std::fs::read(self.install.path().join("agent.bin")).unwrap()
    }
}

fn fast() -> GateTiming {
    GateTiming {
        timeout: Duration::from_millis(300),
        poll: Duration::from_millis(50),
    }
}

fn exists(p: &Path) -> bool {
    p.exists()
}

#[tokio::test]
async fn v11_17_happy_path() {
    let e = env().await;
    let f = e.file("agent.bin", "agent.bin", NEW);
    e.manifest("0.2.0", json!([f]), json!({}));
    e.run(true, GateTiming::default()).await.unwrap();
    assert_eq!(e.installed(), NEW);
    assert_eq!(e.st().state, state::UpdateStatus::Ok);
    assert_eq!(e.restarts.load(Ordering::SeqCst), 1);
    assert!(!exists(&e.state.path().join(".update-staging")));
    let backups: Vec<_> = std::fs::read_dir(e.install.path().join("backups"))
        .unwrap()
        .map(|d| d.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1);
    assert!(backups[0].to_string_lossy().ends_with("-0.1.0"));
    assert_eq!(std::fs::read(backups[0].join("agent.bin")).unwrap(), OLD);
}

#[tokio::test]
async fn v11_17_sha_mismatch() {
    let e = env().await;
    let mut f = e.file("agent.bin", "agent.bin", NEW);
    f["sha256"] = json!(sha(b"something else"));
    e.manifest("0.2.0", json!([f]), json!({}));
    let err = e.run(true, fast()).await.unwrap_err();
    assert!(err.contains("sha256"), "{err}");
    assert_eq!(e.installed(), OLD);
    assert_eq!(e.st().state, state::UpdateStatus::Failed);
    assert!(e.st().error.unwrap().contains("sha256"));
    assert_eq!(e.restarts.load(Ordering::SeqCst), 0);
    assert!(!exists(&e.state.path().join(".update-staging")));
}

#[tokio::test]
async fn v11_17_version_mismatch() {
    let e = env().await;
    e.manifest("0.3.0", json!([]), json!({}));
    let err = e.run(true, fast()).await.unwrap_err();
    assert_eq!(err, "manifest version 0.3.0 != 0.2.0");
    assert_eq!(e.st().state, state::UpdateStatus::Failed);
}

#[tokio::test]
async fn v11_17_gate_timeout_rolls_back() {
    let e = env().await;
    let f = e.file("agent.bin", "agent.bin", NEW);
    e.manifest("0.2.0", json!([f]), json!({}));
    let err = e.run(false, fast()).await.unwrap_err();
    assert!(err.starts_with("new agent not healthy in 180 s: "), "{err}");
    assert!(err.len() <= 500);
    assert_eq!(e.installed(), OLD);
    let s = e.st();
    assert_eq!(s.state, state::UpdateStatus::RolledBack);
    assert!(
        s.error
            .unwrap()
            .starts_with("new agent not healthy in 180 s: ")
    );
    assert_eq!(e.restarts.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn manifest_url_preferred() {
    let e = env().await;
    e.portal.state.set(
        "/api/enroll/artifacts/styx-agent-0.2.0-x64.msi",
        200,
        "application/octet-stream",
        NEW,
    );
    let mut f = e.file("styx-agent-0.2.0-x64.msi", "agent.bin", NEW);
    f["url"] = json!("/api/enroll/artifacts/styx-agent-0.2.0-x64.msi");
    e.manifest("0.2.0", json!([f]), json!({}));
    e.run(true, GateTiming::default()).await.unwrap();
    let paths = e.portal.state.paths();
    assert!(paths.contains(&"/api/enroll/artifacts/styx-agent-0.2.0-x64.msi".to_string()));
    assert!(!paths.contains(&"/api/enroll/styx-agent-0.2.0-x64.msi".to_string()));
}

#[tokio::test]
async fn manifest_local_path_traversal_rejected() {
    for bad in ["../evil", "a/b", "a\\b", ""] {
        let e = env().await;
        let f = e.file("agent.bin", bad, NEW);
        e.manifest("0.2.0", json!([f]), json!({}));
        assert!(e.run(true, fast()).await.is_err(), "{bad:?}");
        assert_eq!(e.st().state, state::UpdateStatus::Failed);
        assert_eq!(e.installed(), OLD);
        assert!(!exists(&e.state.path().parent().unwrap().join("evil")));
        assert!(!exists(&e.install.path().join("backups")));
        assert_eq!(e.restarts.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn download_over_size_aborts() {
    let e = env().await;
    let mut f = e.file("agent.bin", "agent.bin", NEW);
    f["size"] = json!(4);
    e.manifest("0.2.0", json!([f]), json!({}));
    assert!(e.run(true, fast()).await.is_err());
    assert_eq!(e.st().state, state::UpdateStatus::Failed);
    assert!(!exists(&e.state.path().join(".update-staging")));
    assert_eq!(e.installed(), OLD);
}

#[tokio::test]
async fn deps_rejected() {
    let e = env().await;
    e.manifest("0.2.0", json!([]), json!({"x":"1"}));
    let err = e.run(true, fast()).await.unwrap_err();
    assert_eq!(err, "manifest deps not supported: x");
    assert_eq!(
        e.st().error.as_deref(),
        Some("manifest deps not supported: x")
    );
}

#[tokio::test]
async fn manifest_fetch_failure_is_failed() {
    let e = env().await; // no manifest route: 404
    assert!(e.run(true, fast()).await.is_err());
    assert_eq!(e.st().state, state::UpdateStatus::Failed);
}
