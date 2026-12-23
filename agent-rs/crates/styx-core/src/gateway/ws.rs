//! Stream WebSocket proxy: busy refusal, idle/max-session cuts, starvation and
//! activity tracking (contract §4.5, §5.1-5.6).
use super::activity::{Msg, StallClock, is_frame};
use super::server::{Shared, origin_ok, text};
use super::takeover::{Handover, split_flags};
use super::viewers::{is_shared, split_sub, split_vid};
use crate::fsutil::now_unix;
use axum::extract::FromRequest;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as TMsg;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tokio_util::sync::CancellationToken;

pub type Upstream = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Close = Option<(u16, String)>;

pub const BUSY_CODE: u16 = 4003;
pub const FINAL_CODE: u16 = 4001;
/// How often a live stream re-asks [`crate::platform::Platform::hold`].
const HOLD_CHECK: Duration = Duration::from_secs(1);
/// How often a silent client's stream is checked for a viewer waiting on a frame.
const PROBE_CHECK: Duration = Duration::from_secs(1);

pub async fn connect_up(sh: &Shared, path: &str, qs: &str) -> Option<Upstream> {
    let q = if qs.is_empty() {
        String::new()
    } else {
        format!("?{qs}")
    };
    let url = format!("ws://127.0.0.1:{}{path}{q}", sh.cfg.upstream_port);
    let cfg = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    // No Nagle: it would hold each small mouse message until the one before it is acknowledged.
    tokio_tungstenite::connect_async_with_config(url, Some(cfg), true)
        .await
        .ok()
        .map(|(s, _)| s)
}

/// Whether a close from the page says the page itself is going (RFC 6455's 1001: its tab closed or
/// went elsewhere). A lost connection or a phone's suspended tab sends none.
pub fn page_left(m: &Message) -> bool {
    matches!(m, Message::Close(Some(f)) if f.code == 1001)
}

pub fn close_msg(code: u16, reason: impl Into<Utf8Bytes>) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

/// Complete the handshake, close with `code`, and give the peer a moment to echo it.
pub async fn reject(mut s: WebSocket, code: u16, reason: impl Into<Utf8Bytes>) {
    let _ = s.send(close_msg(code, reason)).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(m)) = s.recv().await {
            if matches!(m, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

pub fn to_up(m: &Message) -> Option<TMsg> {
    match m {
        Message::Text(t) => Some(TMsg::text(t.as_str())),
        Message::Binary(b) => Some(TMsg::Binary(b.clone())),
        _ => None,
    }
}

pub fn to_client(m: TMsg) -> Option<Message> {
    match m {
        TMsg::Text(t) => Some(Message::Text(t.as_str().into())),
        TMsg::Binary(b) => Some(Message::Binary(b)),
        _ => None,
    }
}

pub fn msg_of(m: &Message) -> Msg<'_> {
    match m {
        Message::Text(t) => Msg::Text(t.as_str()),
        Message::Binary(b) => Msg::Binary(b),
        _ => Msg::Binary(&[]),
    }
}

pub async fn handle(sh: Arc<Shared>, req: axum::extract::Request) -> Response {
    if !origin_ok(req.headers()) {
        return text(403, "forbidden origin");
    }
    let raw = req.uri().query().unwrap_or("").to_string();
    let ua = req
        .headers()
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let (qs, flags) = split_flags(&raw, &ua);
    let (qs, vid) = split_vid(&qs, &format!("ws{}", uuid::Uuid::new_v4().simple()));
    let (qs, owner) = split_sub(&qs);
    let up = match WebSocketUpgrade::from_request(req, &()).await {
        Ok(u) => u.max_message_size(usize::MAX).max_frame_size(usize::MAX),
        Err(e) => return e.into_response(),
    };
    if let Some(owner) = owner {
        return sub_handle(sh, up, qs, owner).await;
    }
    let shared = is_shared(&qs);
    let takeover = flags.takeover && !shared;
    let now = now_unix();
    let (busy, ended) = {
        let rt = sh.rt.lock().unwrap();
        (
            if shared || takeover {
                None
            } else {
                rt.viewers
                    .busy_label(&vid, now, sh.cfg.hold().as_secs_f64())
            },
            sh.cfg.max_session_s > 0
                && rt
                    .viewers
                    .is_ended(&vid, now, sh.cfg.timing.grace.as_secs_f64()),
        )
    };
    if let Some(why) = sh.platform.hold() {
        return up.on_upgrade(move |s| reject(s, FINAL_CODE, why));
    }
    if let Some(who) = busy {
        return up.on_upgrade(move |s| reject(s, BUSY_CODE, format!("busy:{who}")));
    }
    if ended {
        return up.on_upgrade(|s| reject(s, FINAL_CODE, "session ended"));
    }
    // Close the old device's sockets before the engine sees the new controller (it would
    // supersede the old one with its own close); the guard holds the connection count.
    let handover = if takeover {
        let mut rt = sh.rt.lock().unwrap();
        match rt.viewers.take_over(&vid, &flags.label, now) {
            Ok(0) => None,
            Ok(_) => Some(Handover::acquire(&sh, &mut rt)),
            Err(who) => {
                drop(rt);
                return up.on_upgrade(move |s| reject(s, BUSY_CODE, format!("busy:{who}")));
            }
        }
    } else {
        None
    };
    let Some(upstream) = connect_up(&sh, "/api/websockets", &qs).await else {
        return text(502, "stream backend unavailable");
    };
    let label = flags.label;
    up.on_upgrade(move |s| session(sh, s, upstream, vid, shared, label, handover))
}

async fn session(
    sh: Arc<Shared>,
    socket: WebSocket,
    up: Upstream,
    vid: String,
    shared: bool,
    label: String,
    handover: Option<Handover>,
) {
    let sock = sh.next_sock();
    let (ktx, krx) = unbounded_channel();
    let opened = now_unix();
    let (first, start, ready) = {
        let mut rt = sh.rt.lock().unwrap();
        let before = rt.ws_conns + rt.rtc_conns;
        rt.ws_conns += 1;
        if before == 0 {
            rt.ready = CancellationToken::new();
        }
        rt.state.last_input_ts = opened;
        if rt.ws_conns == 1 {
            rt.got_frame = false;
            rt.state.starving_since = opened;
            rt.last_frame = opened;
        }
        rt.viewers.attach(&vid, sock, shared, opened);
        rt.viewers.register(&vid, sock, &label, ktx);
        let grace = sh.cfg.timing.grace.as_secs_f64();
        let start = rt.viewers.session_start(&vid, opened, grace);
        sh.write_state_locked(&mut rt);
        (before == 0, start, rt.ready.clone())
    };
    drop(handover); // counted: the old sockets' closes can no longer zero the count
    if first {
        let (sh, ready) = (sh.clone(), ready.clone());
        tokio::spawn(async move {
            sh.notify_stream(true).await;
            ready.cancel();
        });
    }
    let closed = pump(&sh, socket, up, &vid, (opened, start), krx, &ready).await;
    // A page that left early: the platform hears of the end only after the start.
    ready.cancelled().await;
    let now = now_unix();
    let (zero, cancels) = {
        let mut rt = sh.rt.lock().unwrap();
        rt.ws_conns -= 1;
        rt.viewers.detach(&vid, sock, now);
        let cancels = if rt.viewers.has_sockets(&vid) {
            None
        } else {
            rt.subs.remove(&vid)
        };
        sh.write_state_locked(&mut rt);
        (rt.ws_conns + rt.rtc_conns + rt.handover == 0, cancels)
    };
    for (_, t) in cancels.into_iter().flatten() {
        t.cancel();
    }
    if zero {
        sh.notify_end(closed).await;
    }
}

/// Whether the stream was closed for good: by its page closing, or by a timeout.
async fn pump(
    sh: &Shared,
    socket: WebSocket,
    up: Upstream,
    vid: &str,
    (opened, start): (f64, f64),
    mut kick: UnboundedReceiver<(u16, String)>,
    ready: &CancellationToken,
) -> bool {
    let t = &sh.cfg.timing;
    let (csink, mut cstream) = socket.split();
    let csink = Mutex::new(csink);
    let (mut usink, mut ustream) = up.split();
    let epoch = Instant::now();
    let last_rx = AtomicU64::new(0); // ms since `epoch`
    let left = AtomicBool::new(false);
    let c2u = async {
        // The page's settings start the capture, so they wait for the platform's screens.
        ready.cancelled().await;
        let mut stall = StallClock::new(now_unix());
        loop {
            // Woken without a message too: a page that waits for a picture may send nothing.
            let next = tokio::time::timeout(PROBE_CHECK.min(t.starve_probe), cstream.next()).await;
            if sh.probe_due() && usink.send(TMsg::text("REQUEST_KEYFRAME")).await.is_err() {
                break;
            }
            let m = match next {
                Err(_) => continue,
                Ok(Some(Ok(m))) => m,
                Ok(_) => break,
            };
            last_rx.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
            if matches!(m, Message::Close(_)) {
                left.store(page_left(&m), Ordering::Relaxed);
                break;
            }
            let Some(out) = to_up(&m) else { continue };
            let now = now_unix();
            let im = msg_of(&m);
            if let Some(gap) = stall.tick(&im, now) {
                tracing::debug!(vid, gap, "ws stall: client silent");
            }
            let quiet = now - opened < t.connect_quiet.as_secs_f64();
            sh.mark_input(&im, if quiet { None } else { Some(vid) });
            if usink.send(out).await.is_err() {
                break;
            }
        }
    };
    let u2c = async {
        while let Some(Ok(m)) = ustream.next().await {
            if matches!(m, TMsg::Close(_)) {
                break;
            }
            if let TMsg::Binary(b) = &m {
                // The engine's greeting goes out at once and saves a round trip; no picture does.
                ready.cancelled().await;
                if is_frame(b) {
                    sh.mark_frame();
                }
            }
            let Some(out) = to_client(m) else { continue };
            if csink.lock().await.send(out).await.is_err() {
                break;
            }
        }
    };
    let ctl = async {
        let hb = t.ws_heartbeat;
        let mut tick = tokio::time::interval_at(Instant::now() + hb, hb);
        loop {
            if let Some(why) = sh.platform.hold() {
                return Some((FINAL_CODE, why.to_string()));
            }
            let now = now_unix();
            let idle_wait = if sh.cfg.idle_active() {
                let last = sh.rt.lock().unwrap().viewers.last_input(vid).max(opened);
                let idle = now - last;
                let lim = sh.cfg.idle_timeout_s as f64;
                if idle >= lim {
                    return Some((FINAL_CODE, "idle timeout".to_string()));
                }
                Duration::from_secs_f64((lim - idle).min(1.0) + 0.001)
            } else {
                Duration::from_secs(3600)
            };
            let max_wait = if sh.cfg.max_session_s > 0 {
                let left = start + sh.cfg.max_session_s as f64 - now;
                if left <= 0.0 {
                    sh.rt.lock().unwrap().viewers.mark_ended(vid);
                    return Some((FINAL_CODE, "max-session".to_string()));
                }
                Duration::from_secs_f64(left.min(3600.0))
            } else {
                Duration::from_secs(3600)
            };
            tokio::select! {
                _ = tick.tick() => {
                    let quiet = epoch.elapsed().saturating_sub(Duration::from_millis(last_rx.load(Ordering::Relaxed)));
                    if quiet > hb.mul_f64(1.5) {
                        return None;
                    }
                    let _ = csink.lock().await.send(Message::Ping(Vec::new().into())).await;
                }
                _ = tokio::time::sleep(idle_wait.min(max_wait).min(HOLD_CHECK)) => {}
                _ = sh.cancel.cancelled() => return None,
            }
        }
    };
    let close: Close = {
        tokio::pin!(c2u, u2c, ctl);
        tokio::select! {
            _ = &mut c2u => None,
            _ = &mut u2c => Some((1000, String::new())),
            c = &mut ctl => c,
            Some(k) = kick.recv() => Some(k),
        }
    };
    let timed_out = matches!(&close, Some((FINAL_CODE, _)));
    if let Some((code, reason)) = close {
        let _ = csink.lock().await.send(close_msg(code, reason)).await;
        // let the client echo the close before the socket goes away
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            while let Some(Ok(m)) = cstream.next().await {
                if matches!(m, Message::Close(_)) {
                    break;
                }
            }
        })
        .await;
    }
    timed_out || left.load(Ordering::Relaxed)
}

/// Sub-display window bound to an owner tab: no viewer record, busy check, idle clock or
/// connection count of its own; closed 4003 when the owner's last socket goes.
async fn sub_handle(sh: Arc<Shared>, up: WebSocketUpgrade, qs: String, owner: String) -> Response {
    if !sh.rt.lock().unwrap().viewers.has_live_owner(&owner) {
        return up.on_upgrade(|s| reject(s, BUSY_CODE, "no owner session"));
    }
    let Some(upstream) = connect_up(&sh, "/api/websockets", &qs).await else {
        return text(502, "stream backend unavailable");
    };
    up.on_upgrade(move |s| sub_session(sh, s, upstream, owner))
}

async fn sub_session(sh: Arc<Shared>, socket: WebSocket, up: Upstream, owner: String) {
    let sock = sh.next_sock();
    let token = CancellationToken::new();
    sh.rt
        .lock()
        .unwrap()
        .subs
        .entry(owner.clone())
        .or_default()
        .push((sock, token.clone()));
    let (csink, mut cstream) = socket.split();
    let csink = Mutex::new(csink);
    let (mut usink, mut ustream) = up.split();
    let c2u = async {
        while let Some(Ok(m)) = cstream.next().await {
            if matches!(m, Message::Close(_)) {
                break;
            }
            let Some(out) = to_up(&m) else { continue };
            sh.mark_input(&msg_of(&m), Some(&owner));
            if usink.send(out).await.is_err() {
                break;
            }
        }
    };
    let u2c = async {
        while let Some(Ok(m)) = ustream.next().await {
            let Some(out) = to_client(m) else { continue };
            if csink.lock().await.send(out).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        _ = c2u => {}
        _ = u2c => {}
        _ = token.cancelled() => {
            let _ = csink.lock().await.send(close_msg(BUSY_CODE, "owner closed")).await;
        }
        _ = sh.cancel.cancelled() => {}
    }
    if let Some(v) = sh.rt.lock().unwrap().subs.get_mut(&owner) {
        v.retain(|(s, _)| *s != sock);
    }
}
