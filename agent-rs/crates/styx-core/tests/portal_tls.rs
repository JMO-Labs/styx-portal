mod support;

use serde_json::{Value, json};
use std::path::PathBuf;
use styx_core::portal::PortalError;
use styx_core::portal::client::PortalClient;
use styx_core::portal::enroll::register;
use styx_core::portal::types::HeartbeatRequest;
use styx_core::testing::FakePlatform;

const HB_OK: &str =
    r#"{"state":"ok","stream_settings":{"transport":"websockets"},"heartbeat_interval_s":30}"#;

fn hb() -> HeartbeatRequest {
    HeartbeatRequest {
        status: "online".into(),
        last_error: None,
        health: json!({"agent_version":"0.1.0"}),
    }
}

fn write_pem(dir: &tempfile::TempDir, name: &str, pem: &str) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, pem).unwrap();
    p
}

#[tokio::test]
async fn pinned_cert_ignores_hostname() {
    let portal = support::start_tls().await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "server-cert.pem", &portal.cert_pem);
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    let r = c.heartbeat(&hb()).await.unwrap();
    assert_eq!(r.state, "ok");
}

#[tokio::test]
async fn other_cert_rejected() {
    let portal = support::start_tls().await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let (other, _) = support::self_signed();
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "other.pem", &other);
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Http(_))
    ));
}

#[tokio::test]
async fn no_pin_rejects_self_signed() {
    let portal = support::start_tls().await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let c = PortalClient::new(&portal.url("https"), "t", None).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Http(_))
    ));
}

#[tokio::test]
async fn heartbeat_headers() {
    let portal = support::start_plain().await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    c.heartbeat(&hb()).await.unwrap();
    let (h, body) = portal.state.requests_to("/api/agent/heartbeat").remove(0);
    assert_eq!(h["user-agent"], "styx-agent");
    assert_eq!(h["authorization"], "Bearer t");
    assert!(
        h["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let b: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(b["status"], "online");
    assert_eq!(b["last_error"], Value::Null);
    assert_eq!(b["health"]["agent_version"], "0.1.0");
}

#[tokio::test]
async fn heartbeat_bad_body_is_decode_error() {
    let portal = support::start_plain().await;
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    portal
        .state
        .set("/api/agent/heartbeat", 200, "text/plain", b"nope");
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Decode(_))
    ));
    portal
        .state
        .set_json("/api/agent/heartbeat", r#"{"foo":1}"#);
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Decode(_))
    ));
    portal
        .state
        .set_json("/api/agent/heartbeat", r#"{"state":5}"#);
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Decode(_))
    ));
}

#[tokio::test]
async fn heartbeat_status_error() {
    let portal = support::start_plain().await;
    portal
        .state
        .set("/api/agent/heartbeat", 401, "application/json", b"{}");
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Status(401))
    ));
}

#[tokio::test]
async fn heartbeat_defaults() {
    let portal = support::start_plain().await;
    portal
        .state
        .set_json("/api/agent/heartbeat", r#"{"state":"ok"}"#);
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    let r = c.heartbeat(&hb()).await.unwrap();
    assert_eq!(r.heartbeat_interval_s, 30);
    assert!(!r.disconnect_clients);
    assert_eq!(r.icon_etag, "");
    assert!(r.update.is_none());
}

#[tokio::test]
async fn get_bytes_strips_etag() {
    let portal = support::start_plain().await;
    portal
        .state
        .set_etag("/api/agent/icon", "image/png; x", "W/\"abc\"", b"PNG");
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    let (b, ct, etag) = c.get_bytes("/api/agent/icon").await.unwrap();
    assert_eq!(
        (b.as_slice(), ct.as_str(), etag.as_str()),
        (&b"PNG"[..], "image/png", "abc")
    );
}

#[tokio::test]
async fn download_over_max_is_too_large() {
    let portal = support::start_plain().await;
    portal
        .state
        .set("/f", 200, "application/octet-stream", &[7u8; 5000]);
    let c = PortalClient::new(&portal.url("http"), "t", None).unwrap();
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("f");
    assert!(matches!(
        c.download("/f", &dest, 100).await,
        Err(PortalError::TooLarge)
    ));
    c.download("/f", &dest, 5000).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap().len(), 5000);
}

#[tokio::test]
async fn register_sends_platform() {
    let portal = support::start_plain().await;
    portal.state.set(
        "/api/enroll/register",
        201,
        "application/json",
        br#"{"workstation_id":"w","agent_token":"tok","subdomain":"s","selkies_user":"styx",
        "selkies_password":"pw","port":8443,"stream_settings":{},"heartbeat_interval_s":30}"#,
    );
    let p = FakePlatform::new(None);
    let r = register(
        &portal.url("http"),
        None,
        "enroll-tok",
        Some(8443),
        &p,
        "0.1.0",
    )
    .await
    .unwrap();
    assert_eq!(r.agent_token, "tok");
    let (h, body) = portal.state.requests_to("/api/enroll/register").remove(0);
    assert!(!h.contains_key("authorization"));
    let b: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(b["platform"], "linux");
    assert_eq!(b["display_server"], "virtual");
    assert_eq!(b["agent_version"], "0.1.0");
    assert_eq!(b["token"], "enroll-tok");
    assert_eq!(b["hostname"], "fakehost");
    assert_eq!(b["port"], 8443);
}

fn params(names: &[&str]) -> rcgen::CertificateParams {
    rcgen::CertificateParams::new(names.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
}

#[tokio::test]
async fn leaf_signed_by_pinned_ca_rejected() {
    use rcgen::{BasicConstraints, IsCa, KeyPair};
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = params(&["pinned-ca"]);
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let leaf_key = KeyPair::generate().unwrap();
    let issuer = rcgen::Issuer::new(ca_params, ca_key);
    let leaf = params(&["portal.invalid"])
        .signed_by(&leaf_key, &issuer)
        .unwrap();
    let portal = support::start_tls_with(leaf.pem(), leaf_key.serialize_pem()).await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "ca.pem", &ca.pem());
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Http(_))
    ));
}

/// The portal's real LAN cert is a self-signed CA:TRUE certificate (it is its own trust root).
/// webpki refuses a CA as an end entity; the exact-leaf pin must still accept it.
#[tokio::test]
async fn pinned_self_signed_ca_cert_accepted() {
    use rcgen::{BasicConstraints, IsCa};
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = params(&["192.168.122.1"]);
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let cert = p.self_signed(&key).unwrap();
    let portal = support::start_tls_with(cert.pem(), key.serialize_pem()).await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "lan.pem", &cert.pem());
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    assert_eq!(c.heartbeat(&hb()).await.unwrap().state, "ok");
}

#[tokio::test]
async fn expired_pinned_ca_cert_rejected() {
    use rcgen::{BasicConstraints, IsCa};
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = params(&["portal.invalid"]);
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.not_before = rcgen::date_time_ymd(2000, 1, 1);
    p.not_after = rcgen::date_time_ymd(2001, 1, 1);
    let cert = p.self_signed(&key).unwrap();
    let portal = support::start_tls_with(cert.pem(), key.serialize_pem()).await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "old.pem", &cert.pem());
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Http(_))
    ));
}

#[tokio::test]
async fn expired_pinned_cert_rejected() {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut p = params(&["portal.invalid"]);
    p.not_before = rcgen::date_time_ymd(2000, 1, 1);
    p.not_after = rcgen::date_time_ymd(2001, 1, 1);
    let cert = p.self_signed(&key).unwrap();
    let portal = support::start_tls_with(cert.pem(), key.serialize_pem()).await;
    portal.state.set_json("/api/agent/heartbeat", HB_OK);
    let d = tempfile::tempdir().unwrap();
    let pem = write_pem(&d, "old.pem", &cert.pem());
    let c = PortalClient::new(&portal.url("https"), "t", Some(&pem)).unwrap();
    assert!(matches!(
        c.heartbeat(&hb()).await,
        Err(PortalError::Http(_))
    ));
}

#[tokio::test]
async fn fetch_server_cert_returns_the_presented_leaf() {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    use styx_core::portal::pin::{der_to_pem, fetch_server_cert};
    let portal = support::start_tls().await;
    let addr = portal.url("https");
    let port: u16 = addr.rsplit(':').next().unwrap().parse().unwrap();
    let der = tokio::task::spawn_blocking(move || fetch_server_cert("127.0.0.1", port))
        .await
        .unwrap()
        .unwrap();
    let want = CertificateDer::from_pem_slice(portal.cert_pem.as_bytes()).unwrap();
    assert_eq!(der, want.as_ref());
    let back = CertificateDer::from_pem_slice(der_to_pem(&der).as_bytes()).unwrap();
    assert_eq!(back.as_ref(), want.as_ref());
}
