//! Fake portal shared by the integration tests: records every request, answers
//! from a path → response table.
#![allow(dead_code)]
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

#[derive(Clone)]
pub struct Canned {
    pub status: u16,
    pub ctype: String,
    pub etag: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Default)]
pub struct PortalState {
    pub requests: Mutex<Vec<Recorded>>,
    pub routes: Mutex<HashMap<String, Canned>>,
}

impl PortalState {
    pub fn set(&self, path: &str, status: u16, ctype: &str, body: &[u8]) {
        self.routes.lock().unwrap().insert(
            path.into(),
            Canned {
                status,
                ctype: ctype.into(),
                etag: None,
                body: body.to_vec(),
            },
        );
    }
    pub fn set_json(&self, path: &str, body: &str) {
        self.set(path, 200, "application/json", body.as_bytes());
    }
    pub fn set_etag(&self, path: &str, ctype: &str, etag: &str, body: &[u8]) {
        self.routes.lock().unwrap().insert(
            path.into(),
            Canned {
                status: 200,
                ctype: ctype.into(),
                etag: Some(etag.into()),
                body: body.to_vec(),
            },
        );
    }
    pub fn requests_to(&self, path: &str) -> Vec<(HeaderMap, Vec<u8>)> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == path)
            .map(|r| (r.headers.clone(), r.body.clone()))
            .collect()
    }
    pub fn paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }
}

async fn handler(State(st): State<Arc<PortalState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body: Bytes = axum::body::to_bytes(body, 64 << 20)
        .await
        .unwrap_or_default();
    let path = parts.uri.path().to_string();
    st.requests.lock().unwrap().push(Recorded {
        method: parts.method.to_string(),
        path: path.clone(),
        headers: parts.headers,
        body: body.to_vec(),
    });
    let Some(c) = st.routes.lock().unwrap().get(&path).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut b = Response::builder()
        .status(c.status)
        .header(header::CONTENT_TYPE, c.ctype);
    if let Some(e) = c.etag {
        b = b.header(header::ETAG, e);
    }
    b.body(axum::body::Body::from(c.body)).unwrap()
}

pub fn app(state: Arc<PortalState>) -> Router {
    Router::new().fallback(handler).with_state(state)
}

pub struct FakePortal {
    pub addr: SocketAddr,
    pub state: Arc<PortalState>,
    pub cert_pem: String,
}

impl FakePortal {
    pub fn url(&self, scheme: &str) -> String {
        format!("{scheme}://127.0.0.1:{}", self.addr.port())
    }
}

/// Self-signed cert for SAN `portal.invalid` (never matches 127.0.0.1).
pub fn self_signed() -> (String, String) {
    let ck = rcgen::generate_simple_self_signed(vec!["portal.invalid".to_string()]).unwrap();
    (ck.cert.pem(), ck.signing_key.serialize_pem())
}

pub async fn start_plain() -> FakePortal {
    let state = Arc::new(PortalState::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = app(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    FakePortal {
        addr,
        state,
        cert_pem: String::new(),
    }
}

pub async fn start_tls() -> FakePortal {
    let (cert_pem, key_pem) = self_signed();
    start_tls_with(cert_pem, key_pem).await
}

pub async fn start_tls_with(cert_pem: String, key_pem: String) -> FakePortal {
    let state = Arc::new(PortalState::default());
    let cfg = axum_server::tls_rustls::RustlsConfig::from_pem(
        cert_pem.clone().into_bytes(),
        key_pem.into_bytes(),
    )
    .await
    .unwrap();
    let handle = axum_server::Handle::new();
    let h = handle.clone();
    let app = app(state.clone());
    tokio::spawn(async move {
        axum_server::bind_rustls("127.0.0.1:0".parse().unwrap(), cfg)
            .handle(h)
            .serve(app.into_make_service())
            .await
            .unwrap()
    });
    let addr = handle.listening().await.unwrap();
    FakePortal {
        addr,
        state,
        cert_pem,
    }
}

pub mod engine;
