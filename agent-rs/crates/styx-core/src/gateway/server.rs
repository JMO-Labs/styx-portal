//! Listener, shared runtime state and request dispatch (contract §4.3).
use super::activity::{Msg, is_activity, is_bare_motion};
use super::config::{GatewayConfig, Transport};
use super::gw_state::GwState;
use super::viewers::Viewers;
use super::{auth, file_api, files, headers, index, misc, proxy, ws};
use crate::fsutil::now_unix;
use crate::platform::Platform;
use axum::body::Body;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Mutable gateway state behind one lock (never held across an await).
#[derive(Default)]
pub struct GwRuntime {
    pub viewers: Viewers,
    pub state: GwState,
    /// Stream (WebSocket) sockets, sub-windows excluded.
    pub ws_conns: u64,
    /// WebRTC signaling sockets.
    pub rtc_conns: u64,
    pub got_frame: bool,
    pub last_frame: f64,
    /// When the engine was last asked for a frame a viewer waits for.
    pub probed: f64,
    pub flushed: f64,
    /// Take-overs between closing the old sockets and counting the new one.
    pub handover: u64,
    /// Cancelled once the platform has its screens ready for the stream: until then no socket
    /// carries a page's message or a picture.
    pub ready: CancellationToken,
    /// Sub-display windows by owner vid, closed when the owner's last socket goes.
    pub subs: std::collections::HashMap<String, Vec<(u64, CancellationToken)>>,
    /// WebRTC sessions by sid.
    pub sessions: std::collections::HashMap<String, super::webrtc::Session>,
}

pub struct Shared {
    pub cfg: GatewayConfig,
    pub platform: Arc<dyn Platform>,
    pub rt: Mutex<GwRuntime>,
    pub cancel: CancellationToken,
    pub client: proxy::Client,
    next_sock: AtomicU64,
}

impl Shared {
    pub fn next_sock(&self) -> u64 {
        self.next_sock.fetch_add(1, Ordering::Relaxed)
    }

    /// Recompute the derived fields and write `gw_state.json`.
    pub fn write_state(&self) {
        let mut rt = self.rt.lock().unwrap();
        self.write_state_locked(&mut rt);
    }

    pub fn write_state_locked(&self, rt: &mut GwRuntime) {
        let now = now_unix();
        rt.state.active_connections = rt.ws_conns + rt.rtc_conns;
        rt.state.stream_starving = rt.ws_conns > 0 && !rt.got_frame;
        rt.state.ts = now;
        rt.flushed = now;
        if !self.cfg.state_path.as_os_str().is_empty() {
            rt.state.write(&self.cfg.state_path);
        }
    }

    /// Client input (contract §5.5): global clock, the tab's clock (`rec_vid`), starvation re-arm.
    pub fn mark_input(&self, m: &Msg, rec_vid: Option<&str>) {
        if !is_activity(m) {
            return;
        }
        let now = now_unix();
        let mut rt = self.rt.lock().unwrap();
        rt.state.last_input_ts = now;
        if let Some(v) = rec_vid {
            rt.viewers.mark_input(v, now);
        }
        let rearm = self.cfg.timing.stall_rearm.as_secs_f64();
        if rt.got_frame && now - rt.last_frame > rearm && !is_bare_motion(m) {
            rt.got_frame = false;
            rt.state.starving_since = now;
            self.write_state_locked(&mut rt);
        } else if now - rt.flushed >= self.cfg.timing.state_flush.as_secs_f64() {
            self.write_state_locked(&mut rt);
        }
    }

    /// Upstream video frame: disarms the stream-start watchdog.
    pub fn mark_frame(&self) {
        let now = now_unix();
        let mut rt = self.rt.lock().unwrap();
        rt.last_frame = now;
        if !rt.got_frame {
            rt.got_frame = true;
            self.write_state_locked(&mut rt);
        }
    }

    /// Whether to ask the engine for a frame: a viewer has waited `starve_probe` for one, since
    /// the wait began or the last ask. A still screen sends none, so input that changes nothing
    /// on it looks like a hung stream; a working engine answers the ask, and the watchdog is left
    /// the ones that do not.
    pub fn probe_due(&self) -> bool {
        let now = now_unix();
        let mut rt = self.rt.lock().unwrap();
        let waited = now - rt.state.starving_since.max(rt.probed);
        let due = rt.ws_conns > 0
            && !rt.got_frame
            && waited >= self.cfg.timing.starve_probe.as_secs_f64();
        if due {
            rt.probed = now;
        }
        due
    }

    /// Whether no viewer is connected or being handed over.
    pub fn idle(&self) -> bool {
        let rt = self.rt.lock().unwrap();
        rt.ws_conns + rt.rtc_conns + rt.handover == 0
    }

    /// Tell the platform when the total connection count crosses zero.
    pub async fn notify_stream(&self, active: bool) {
        let p = self.platform.clone();
        let _ = tokio::task::spawn_blocking(move || p.stream_active(active)).await;
    }

    /// Tell the platform the last viewer is gone: `closed` for good, or lost.
    pub async fn notify_end(&self, closed: bool) {
        if !closed {
            return self.notify_stream(false).await;
        }
        let p = self.platform.clone();
        let _ = tokio::task::spawn_blocking(move || p.stream_closed()).await;
    }

    pub fn upstream(&self) -> String {
        format!("http://127.0.0.1:{}", self.cfg.upstream_port)
    }
}

pub struct GatewayHandle {
    pub addr: std::net::SocketAddr,
    pub cancel: CancellationToken,
    join: JoinHandle<()>,
}

impl GatewayHandle {
    pub fn alive(&self) -> bool {
        !self.join.is_finished()
    }
    /// Cancel and wait, so the port is free when this returns.
    pub async fn stop(self) {
        self.cancel.cancel();
        let _ = self.join.await;
    }
}

/// Binds before returning; every connection task also watches the cancel token.
pub async fn spawn_gateway(
    cfg: GatewayConfig,
    platform: Arc<dyn Platform>,
) -> io::Result<GatewayHandle> {
    let listener = TcpListener::bind(cfg.listen).await?;
    let addr = listener.local_addr()?;
    let cancel = CancellationToken::new();
    let now = now_unix();
    let rt = GwRuntime {
        state: GwState {
            transport: match cfg.transport {
                Transport::WebRtc => "webrtc",
                Transport::WebSockets => "websockets",
            }
            .into(),
            last_input_ts: now,
            ..Default::default()
        },
        ..Default::default()
    };
    let shared = Arc::new(Shared {
        cfg,
        platform,
        rt: Mutex::new(rt),
        cancel: cancel.clone(),
        client: proxy::client(),
        next_sock: AtomicU64::new(1),
    });
    shared.write_state(); // resets stale counts from a previous gateway
    let join = tokio::spawn(accept_loop(listener, shared));
    Ok(GatewayHandle { addr, cancel, join })
}

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        tokio::select! {
            _ = shared.cancel.cancelled() => break,
            r = listener.accept() => {
                let Ok((stream, _)) = r else { continue };
                // No Nagle: it would hold the tail of each frame for an acknowledgement.
                let _ = stream.set_nodelay(true);
                let sh = shared.clone();
                tokio::spawn(async move {
                    let svc = hyper::service::service_fn({
                        let sh = sh.clone();
                        move |req: hyper::Request<Incoming>| {
                            let sh = sh.clone();
                            async move {
                                Ok::<_, Infallible>(handle(sh, req.map(Body::new)).await)
                            }
                        }
                    });
                    let conn = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .with_upgrades();
                    tokio::select! {
                        _ = sh.cancel.cancelled() => {}
                        _ = conn => {}
                    }
                });
            }
        }
    }
}

pub fn text(status: u16, body: &'static str) -> Response {
    Response::builder()
        .status(status)
        .body(Body::from(body))
        .unwrap()
}

pub fn empty(status: u16) -> Response {
    Response::builder()
        .status(status)
        .body(Body::empty())
        .unwrap()
}

pub fn header_str(h: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// Browser-only guard shared by WebSocket upgrades and every request that is not a read.
pub fn origin_ok(h: &HeaderMap) -> bool {
    auth::same_origin(header_str(h, header::ORIGIN), header_str(h, header::HOST))
}

fn is_upgrade(h: &HeaderMap) -> bool {
    header_str(h, header::UPGRADE).is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

async fn handle(sh: Arc<Shared>, req: axum::extract::Request) -> Response {
    let authed = auth::check_auth(
        header_str(req.headers(), header::AUTHORIZATION),
        &sh.cfg.user,
        &sh.cfg.password,
    );
    if !authed {
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(header::WWW_AUTHENTICATE, "Basic realm=\"styx\"")
            .body(Body::empty())
            .unwrap();
    }
    // A browser replays the login on another site's request, and the engine never sees the
    // Origin: whatever can change something is refused here.
    if !req.method().is_safe() && !origin_ok(req.headers()) {
        return text(403, "forbidden origin");
    }
    let (get, post) = (req.method() == Method::GET, req.method() == Method::POST);
    let path = req.uri().path().to_string();
    match path.as_str() {
        "/api/websockets" | "/websockets" | "/websocket" if get => {
            if is_upgrade(req.headers()) {
                ws::handle(sh, req).await
            } else {
                let qs = req
                    .uri()
                    .query()
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default();
                proxy::forward(&sh, req, &format!("/api/websockets{qs}")).await
            }
        }
        "/api/webrtc/signaling/" if get => super::webrtc::signaling(sh, req).await,
        "/styx/activity" if post => super::webrtc::activity(&sh, req).await,
        "/styx/refit" if post => super::webrtc::refit(req).await,
        "/styx/gamemode" if post => misc::gamemode(&sh, req).await,
        "/styx/thumb" if post => misc::thumb(&sh, req).await,
        "/styx/opened" if post => misc::opened(req).await,
        "/styx/viewport" if post => misc::viewport(&sh, req).await,
        "/" if get => {
            misc::page_asked(&sh, req.headers(), req.uri().query().unwrap_or_default());
            index_page(&sh, req.headers()).await
        }
        "/styx-favicon" if get => misc::favicon(&sh),
        p if (get || req.method() == Method::HEAD)
            && (p == "/files" || p.starts_with("/files/")) =>
        {
            files::serve(&sh, req).await
        }
        "/api/file-manager/browse" if get && file_api::split(&sh) => {
            file_api::browse(&sh, req).await
        }
        p if p.starts_with("/api/file-manager/") && file_api::split(&sh) => file_api::unsupported(),
        p if (get || req.method() == Method::HEAD)
            && p.starts_with("/api/files/")
            && file_api::split(&sh) =>
        {
            files::serve_at(&sh, req, "/api/files").await
        }
        _ => {
            let pq = req
                .uri()
                .path_and_query()
                .map(|p| p.as_str().to_string())
                .unwrap_or_else(|| "/".into());
            proxy::forward(&sh, req, &pq).await
        }
    }
}

async fn index_page(sh: &Shared, asked: &HeaderMap) -> Response {
    let (status, location, body) = match proxy::fetch_index(sh).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if status != 200 {
        let mut b = Response::builder().status(status);
        if let Some(l) = location {
            b = b.header(header::LOCATION, l);
        }
        return b.body(Body::from(body)).unwrap();
    }
    let icon = crate::favicon::read(&sh.cfg.icon_dir).map(|i| i.2);
    let html = index::inject(&String::from_utf8_lossy(&body), &sh.cfg, icon.as_deref());
    let page = Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::VARY, "Accept-Encoding");
    // The engine packs its own files; this one is put together here, 40 kB of it.
    match headers::takes_gzip(asked).then(|| gzip(html.as_bytes())) {
        Some(Ok(packed)) => page
            .header(header::CONTENT_ENCODING, "gzip")
            .body(Body::from(packed)),
        _ => page.body(Body::from(html)),
    }
    .unwrap()
}

fn gzip(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(body)?;
    e.finish()
}
