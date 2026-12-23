//! Fake selkies engine + gateway launcher for the gateway integration tests.
#![allow(dead_code)]
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{RawQuery, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use styx_core::gateway::config::{GatewayConfig, Timing, Transport};
use styx_core::gateway::{GatewayHandle, spawn_gateway};
use styx_core::testing::FakePlatform;

#[derive(Default)]
pub struct EngineState {
    pub switch_status: AtomicU16,
    pub ws_queries: Mutex<Vec<String>>,
    pub signaling_connects: AtomicUsize,
}

pub struct FakeEngine {
    pub addr: SocketAddr,
    pub state: Arc<EngineState>,
}

async fn ws_echo(mut s: WebSocket) {
    while let Some(Ok(m)) = s.recv().await {
        match m {
            Message::Text(t) => {
                let t = t.to_string();
                if t == "START_VIDEO" || t == "REQUEST_KEYFRAME" {
                    let _ = s.send(Message::Binary(vec![0, 1, 2, 3].into())).await;
                } else if let Some(b) = t.strip_prefix("bin:") {
                    let byte = b.parse::<u8>().unwrap_or(0);
                    let _ = s.send(Message::Binary(vec![byte, 9, 9].into())).await;
                }
                if s.send(Message::Text(t.into())).await.is_err() {
                    break;
                }
            }
            Message::Binary(b) => {
                if s.send(Message::Binary(b)).await.is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
}

async fn ws_route(
    State(st): State<Arc<EngineState>>,
    RawQuery(q): RawQuery,
    ws: WebSocketUpgrade,
) -> Response {
    let greet = q.as_deref().is_some_and(|q| q.contains("greet"));
    st.ws_queries.lock().unwrap().push(q.unwrap_or_default());
    ws.on_upgrade(move |mut s| async move {
        if greet {
            let _ = s.send(Message::Text("MODE".into())).await;
            let _ = s.send(Message::Binary(vec![0, 1, 2, 3].into())).await;
        }
        ws_echo(s).await;
    })
}

async fn signaling_route(State(st): State<Arc<EngineState>>, ws: WebSocketUpgrade) -> Response {
    st.signaling_connects.fetch_add(1, Ordering::SeqCst);
    ws.on_upgrade(ws_echo)
}

async fn echo_headers(req: Request) -> Response {
    let m: serde_json::Map<String, serde_json::Value> = req
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").into()))
        .collect();
    axum::Json(m).into_response()
}

async fn cookies() -> Response {
    Response::builder()
        .header(header::SET_COOKIE, "a=1")
        .header(header::SET_COOKIE, "b=2")
        .body(axum::body::Body::from("ok"))
        .unwrap()
}

async fn switch(State(st): State<Arc<EngineState>>) -> Response {
    StatusCode::from_u16(st.switch_status.load(Ordering::SeqCst))
        .unwrap()
        .into_response()
}

pub async fn fake_engine() -> FakeEngine {
    let state = Arc::new(EngineState::default());
    state.switch_status.store(200, Ordering::SeqCst);
    let app = Router::new()
        .route(
            "/",
            get(|| async { axum::response::Html("<html><head></head><body>x</body></html>") }),
        )
        .route(
            "/api/files/dir",
            get(|| async {
                Response::builder()
                    .status(301)
                    .header(header::LOCATION, "/api/files/dir/")
                    .body(axum::body::Body::empty())
                    .unwrap()
            }),
        )
        .route("/cookies", get(cookies))
        .route("/echo-headers", any(echo_headers))
        .route("/api/switch", axum::routing::post(switch))
        .route("/api/websockets", get(ws_route))
        .route("/api/webrtc/signaling/", get(signaling_route))
        .with_state(state.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    FakeEngine { addr, state }
}

pub const USER: &str = "styx";
pub const PASS: &str = "pw";

pub struct Gw {
    pub handle: GatewayHandle,
    pub platform: Arc<FakePlatform>,
    pub dir: tempfile::TempDir,
}

impl Gw {
    pub fn addr(&self) -> SocketAddr {
        self.handle.addr
    }
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr())
    }
    pub fn state_path(&self) -> PathBuf {
        self.dir.path().join("gw_state.json")
    }
    pub fn state(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.state_path()).unwrap()).unwrap()
    }
}

pub fn base_cfg(upstream_port: u16, dir: &std::path::Path) -> GatewayConfig {
    GatewayConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        upstream_port,
        user: USER.into(),
        password: PASS.into(),
        state_path: dir.join("gw_state.json"),
        icon_dir: dir.to_path_buf(),
        hostname: "host1".into(),
        idle_timeout_s: 0,
        idle_warn_s: 60,
        idle_enabled: false,
        transport: Transport::WebSockets,
        max_session_s: 0,
        webrtc_off: false,
        timing: Timing::default(),
    }
}

/// Gateway over `upstream_port`; `tweak` edits the config; `files_dir` feeds the platform.
pub async fn start_gw(
    upstream_port: u16,
    files_dir: Option<PathBuf>,
    tweak: impl FnOnce(&mut GatewayConfig),
) -> Gw {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = base_cfg(upstream_port, dir.path());
    tweak(&mut cfg);
    let platform = Arc::new(FakePlatform::new(files_dir));
    let handle = spawn_gateway(cfg, platform.clone()).await.unwrap();
    Gw {
        handle,
        platform,
        dir,
    }
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

pub type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
pub use tokio_tungstenite::tungstenite::Message as WMsg;

/// Connect to `path?query` on the gateway with basic auth (and an optional Origin).
pub async fn ws_connect_at(
    gw: &Gw,
    path: &str,
    query: &str,
    origin: Option<&str>,
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    use base64::Engine;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let q = if query.is_empty() {
        String::new()
    } else {
        format!("?{query}")
    };
    let mut req = format!("ws://{}{path}{q}", gw.addr())
        .into_client_request()
        .unwrap();
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{PASS}"));
    req.headers_mut()
        .insert("authorization", format!("Basic {auth}").parse().unwrap());
    if let Some(o) = origin {
        req.headers_mut().insert("origin", o.parse().unwrap());
    }
    tokio_tungstenite::connect_async(req).await.map(|(s, _)| s)
}

pub async fn ws_connect(gw: &Gw, query: &str) -> Ws {
    ws_connect_at(gw, "/api/websockets", query, None)
        .await
        .unwrap()
}

/// Next text message, skipping binary frames.
pub async fn recv_text(ws: &mut Ws) -> String {
    use futures_util::StreamExt;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), ws.next()).await {
            Ok(Some(Ok(WMsg::Text(t)))) => return t.to_string(),
            Ok(Some(Ok(WMsg::Binary(_) | WMsg::Ping(_) | WMsg::Pong(_)))) => {}
            other => panic!("expected text, got {other:?}"),
        }
    }
}

/// Wait for the peer's close frame: `(code, reason)`.
pub async fn expect_close(ws: &mut Ws, within: std::time::Duration) -> (u16, String) {
    use futures_util::StreamExt;
    let end = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(end, ws.next()).await {
            Ok(Some(Ok(WMsg::Close(Some(f))))) => return (f.code.into(), f.reason.to_string()),
            Ok(Some(Ok(_))) => {}
            other => panic!("expected close, got {other:?}"),
        }
    }
}

pub async fn send(ws: &mut Ws, t: &str) {
    use futures_util::SinkExt;
    ws.send(WMsg::text(t)).await.unwrap();
}

/// Send and wait for the echo so the gateway has processed it.
pub async fn send_echo(ws: &mut Ws, t: &str) {
    send(ws, t).await;
    assert_eq!(recv_text(ws).await, t);
}

pub async fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..100 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}
