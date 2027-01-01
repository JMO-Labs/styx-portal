//! WebRTC sessions: signaling proxy, activity beacons and idle/max-session cuts
//! (contract §5.3, §5.4, §5.7-5.9). Media rides a peer connection the gateway cannot
//! see, so only the signaling socket and the page's beacons are tracked.
use super::gw_state::kill_path;
use super::misc::size_ok;
use super::server::{Shared, empty, origin_ok, text};
use super::takeover::{Handover, split_flags};
use super::turn::{RelayCounter, credit, parse_relay};
use super::viewers::{is_shared, split_sub, split_vid};
use super::ws::{
    BUSY_CODE, FINAL_CODE, Upstream, close_msg, connect_up, page_left, reject, to_client, to_up,
};
use crate::fsutil::now_unix;
use axum::extract::FromRequest;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as TMsg;
use tokio_util::sync::CancellationToken;

const PATH: &str = "/api/webrtc/signaling/";

#[derive(Debug)]
pub struct Session {
    pub opened: f64,
    pub last_activity: f64,
    pub socks: HashSet<u64>,
    pub gone_at: Option<f64>,
    pub dead: bool,
    /// Why the session was cut (set once; every socket of it closes with this).
    pub why: Option<&'static str>,
    pub relay: RelayCounter,
    /// Second windows' own cumulative counters, kept as long as the owner.
    pub subs: HashMap<String, RelayCounter>,
}

impl Session {
    pub fn new(now: f64) -> Self {
        Self {
            opened: now,
            last_activity: 0.0,
            socks: HashSet::new(),
            gone_at: None,
            dead: false,
            why: None,
            relay: RelayCounter::new(now),
            subs: HashMap::new(),
        }
    }
}

/// `"idle"` first, then `"max-session"`. No beacon at all counts as idle (fail-safe).
pub fn expired(s: &Session, now: f64, idle_s: Option<f64>, max_s: u64) -> Option<&'static str> {
    if let Some(i) = idle_s
        && now - s.opened.max(s.last_activity) >= i
    {
        return Some("idle");
    }
    (max_s > 0 && now - s.opened >= max_s as f64).then_some("max-session")
}

fn idle_s(sh: &Shared) -> Option<f64> {
    sh.cfg.idle_active().then_some(sh.cfg.idle_timeout_s as f64)
}

/// Origin-checked beacon body (≤ 4096 B); unparsable → `{}`. `None` = forbidden origin.
async fn beacon_body(req: axum::extract::Request) -> Option<Value> {
    if !origin_ok(req.headers()) {
        return None;
    }
    let bytes = http_body_util::Limited::new(req.into_body(), 4096)
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    Some(match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => v,
        _ => Value::Object(Default::default()),
    })
}

pub async fn activity(sh: &Shared, req: axum::extract::Request) -> Response {
    let Some(d) = beacon_body(req).await else {
        return text(403, "forbidden origin");
    };
    let Some(sid) = d.get("sid").and_then(Value::as_str) else {
        return empty(204);
    };
    let now = now_unix();
    {
        let mut guard = sh.rt.lock().unwrap();
        let rt = &mut *guard;
        let Some(s) = rt
            .sessions
            .get_mut(sid)
            .filter(|s| !s.dead && !s.socks.is_empty())
        else {
            return empty(204);
        };
        if d.get("active") != Some(&Value::Bool(false)) {
            s.last_activity = now;
            rt.viewers.mark_input(sid, now);
            rt.state.last_input_ts = now;
        }
        if let Some(r) = d.get("relay_bytes").and_then(parse_relay) {
            let total = &mut rt.state.turn_bytes_total;
            match d.get("sub").and_then(Value::as_str) {
                Some(sub) => {
                    if let Some(c) = s.subs.get_mut(sub) {
                        credit(total, c, r, now);
                    }
                }
                None => credit(total, &mut s.relay, r, now),
            }
        }
    }
    sh.write_state();
    empty(204)
}

/// Browser size → size-owner refit; there is no seat here, so only validate.
pub async fn refit(req: axum::extract::Request) -> Response {
    let Some(d) = beacon_body(req).await else {
        return text(403, "forbidden origin");
    };
    if size_ok(&d) {
        empty(204)
    } else {
        text(400, "bad size")
    }
}

pub async fn signaling(sh: Arc<Shared>, req: axum::extract::Request) -> Response {
    let upgrade = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if !upgrade {
        return text(426, "websocket upgrade required");
    }
    if !origin_ok(req.headers()) {
        return text(403, "forbidden origin");
    }
    if sh.cfg.webrtc_off {
        // selkies' own "serves WebSockets" status: the client flips back once
        return text(409, "WebRTC is paused (TURN budget reached)");
    }
    let raw = req.uri().query().unwrap_or("").to_string();
    let ua = req
        .headers()
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let (qs, flags) = split_flags(&raw, &ua);
    let (qs, sid) = split_vid(&qs, &format!("wr{}", uuid::Uuid::new_v4().simple()));
    let (qs, owner) = split_sub(&qs);
    let up = match WebSocketUpgrade::from_request(req, &()).await {
        Ok(u) => u.max_message_size(usize::MAX).max_frame_size(usize::MAX),
        Err(e) => return e.into_response(),
    };
    let now = now_unix();
    let grace = sh.cfg.timing.grace.as_secs_f64();
    if let Some(owner) = owner {
        return sub_signaling(sh, up, qs, owner, sid, now).await;
    }
    let shared = is_shared(&qs);
    let takeover = flags.takeover && !shared;
    let mut handover = None;
    let refuse: Option<(u16, String)> = {
        let mut rt = sh.rt.lock().unwrap();
        rt.sessions
            .retain(|_, s| !s.socks.is_empty() || s.gone_at.is_none_or(|g| now - g <= grace));
        if let Some(why) = sh.platform.hold() {
            Some((FINAL_CODE, why.to_string()))
        } else if rt.sessions.get(&sid).is_some_and(|s| s.dead) {
            Some((FINAL_CODE, "session ended".to_string()))
        } else if takeover {
            // Close the old device's sockets before the engine sees the new controller.
            match rt.viewers.take_over(&sid, &flags.label, now) {
                Ok(0) => None,
                Ok(_) => {
                    handover = Some(Handover::acquire(&sh, &mut rt));
                    None
                }
                Err(who) => Some((BUSY_CODE, format!("busy:{who}"))),
            }
        } else if shared {
            rt.viewers.take_watch(&sid, &flags.label);
            None
        } else {
            rt.viewers
                .busy_label(&sid, now, sh.cfg.hold().as_secs_f64())
                .map(|who| (BUSY_CODE, format!("busy:{who}")))
        }
    };
    if let Some((code, why)) = refuse {
        return up.on_upgrade(move |s| reject(s, code, why));
    }
    let Some(upstream) = connect_up(&sh, PATH, &qs).await else {
        return text(502, "stream backend unavailable");
    };
    let label = flags.label;
    up.on_upgrade(move |s| session(sh, s, upstream, sid, shared, label, handover))
}

async fn session(
    sh: Arc<Shared>,
    socket: WebSocket,
    up: Upstream,
    sid: String,
    shared: bool,
    label: String,
    handover: Option<Handover>,
) {
    let sock = sh.next_sock();
    let (ktx, krx) = unbounded_channel();
    let now = now_unix();
    let (first, ready) = {
        let mut rt = sh.rt.lock().unwrap();
        let before = rt.ws_conns + rt.rtc_conns;
        rt.rtc_conns += 1;
        if before == 0 {
            rt.ready = CancellationToken::new();
        }
        let s = rt
            .sessions
            .entry(sid.clone())
            .or_insert_with(|| Session::new(now));
        s.socks.insert(sock);
        s.gone_at = None;
        rt.viewers.attach(&sid, sock, shared, now);
        rt.viewers.register(&sid, sock, &label, ktx);
        rt.state.last_input_ts = now;
        sh.write_state_locked(&mut rt);
        (before == 0, rt.ready.clone())
    };
    drop(handover); // counted: the old sockets' closes can no longer zero the count
    if first {
        let (sh, ready) = (sh.clone(), ready.clone());
        tokio::spawn(async move {
            sh.notify_stream(true).await;
            ready.cancel();
        });
    }
    let check = || watch(&sh, &sid);
    let closed = raw_pump(&sh, socket, up, check, Some(krx), Some(&ready)).await;
    // A page that left early: the platform hears of the end only after the start.
    ready.cancelled().await;
    let now = now_unix();
    let (zero, cancels) = {
        let mut rt = sh.rt.lock().unwrap();
        rt.rtc_conns -= 1;
        let gone = rt.sessions.get_mut(&sid).is_none_or(|s| {
            s.socks.remove(&sock);
            s.gone_at = Some(now);
            s.socks.is_empty()
        });
        rt.viewers.detach(&sid, sock, now);
        let cancels = if gone { rt.subs.remove(&sid) } else { None };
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

/// `Ok(next check in)` or `Err(close)`; the first socket to see expiry cuts the session,
/// marks it dead and asks the agent (kill flag) to restart the engine.
fn watch(sh: &Shared, sid: &str) -> Result<Duration, (u16, &'static str)> {
    let now = now_unix();
    let mut rt = sh.rt.lock().unwrap();
    let Some(s) = rt.sessions.get_mut(sid) else {
        return Err((FINAL_CODE, "session ended"));
    };
    let why = s
        .why
        .or_else(|| sh.platform.hold())
        .or_else(|| expired(s, now, idle_s(sh), sh.cfg.max_session_s));
    if let Some(why) = why {
        if s.why.is_none() {
            s.why = Some(why);
            s.dead = true;
            if !sh.cfg.state_path.as_os_str().is_empty() {
                let _ = std::fs::write(kill_path(&sh.cfg.state_path), why);
            }
        }
        return Err((FINAL_CODE, why));
    }
    let mut left = 1.0f64;
    if let Some(i) = idle_s(sh) {
        left = left.min(i - (now - s.opened.max(s.last_activity)));
    }
    if sh.cfg.max_session_s > 0 {
        left = left.min(sh.cfg.max_session_s as f64 - (now - s.opened));
    }
    Ok(Duration::from_secs_f64(left.max(0.0) + 0.001))
}

/// Whether a page's message only asks for the engine's offer. Media and input go past this gateway
/// once the engine has the page's answer, so all else waits for the platform's screens.
fn asks_for_offer(m: &Message) -> bool {
    matches!(m, Message::Text(t) if t.starts_with("HELLO ") || t.starts_with("SESSION "))
}

/// Raw text/binary pump both ways with ping heartbeat; `check` drives timed cuts, and until
/// `ready` the page's side passes only what asks for an offer. Whether the stream was closed for
/// good: by its page closing, or by a timed cut.
async fn raw_pump(
    sh: &Shared,
    socket: WebSocket,
    up: Upstream,
    check: impl Fn() -> Result<Duration, (u16, &'static str)>,
    mut kick: Option<UnboundedReceiver<(u16, String)>>,
    ready: Option<&CancellationToken>,
) -> bool {
    let hb = sh.cfg.timing.ws_heartbeat;
    let (csink, mut cstream) = socket.split();
    let csink = Mutex::new(csink);
    let (mut usink, mut ustream) = up.split();
    let epoch = Instant::now();
    let last_rx = AtomicU64::new(0);
    let left = AtomicBool::new(false);
    let c2u = async {
        while let Some(Ok(m)) = cstream.next().await {
            last_rx.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
            if matches!(m, Message::Close(_)) {
                left.store(page_left(&m), Ordering::Relaxed);
                break;
            }
            let Some(out) = to_up(&m) else { continue };
            if let Some(ready) = ready.filter(|_| !asks_for_offer(&m)) {
                ready.cancelled().await;
            }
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
            let Some(out) = to_client(m) else { continue };
            if csink.lock().await.send(out).await.is_err() {
                break;
            }
        }
    };
    let ctl = async {
        let mut tick = tokio::time::interval_at(Instant::now() + hb, hb);
        loop {
            let wait = match check() {
                Ok(w) => w,
                Err((c, r)) => return Some((c, r.to_string())),
            };
            tokio::select! {
                _ = tick.tick() => {
                    let quiet = epoch
                        .elapsed()
                        .saturating_sub(Duration::from_millis(last_rx.load(Ordering::Relaxed)));
                    if quiet > hb.mul_f64(1.5) {
                        return None;
                    }
                    let _ = csink.lock().await.send(Message::Ping(Vec::new().into())).await;
                }
                _ = tokio::time::sleep(wait) => {}
                _ = sh.cancel.cancelled() => return None,
            }
        }
    };
    let close: Option<(u16, String)> = {
        tokio::pin!(c2u, u2c, ctl);
        tokio::select! {
            _ = &mut c2u => None,
            _ = &mut u2c => Some((1000, String::new())),
            c = &mut ctl => c,
            Some(k) = async { kick.as_mut()?.recv().await } => Some(k),
        }
    };
    let timed_out = matches!(&close, Some((FINAL_CODE, _)));
    if let Some((code, reason)) = close {
        let _ = csink.lock().await.send(close_msg(code, reason)).await;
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

/// Second window bound to its owner session: no viewer record, idle clock or session
/// of its own; closed 4003 when the owner's last socket goes.
async fn sub_signaling(
    sh: Arc<Shared>,
    up: WebSocketUpgrade,
    qs: String,
    owner: String,
    sub_sid: String,
    now: f64,
) -> Response {
    let live = sh.rt.lock().unwrap().sessions.get(&owner).is_some_and(|s| {
        !s.dead
            && !s.socks.is_empty()
            && expired(s, now, idle_s(&sh), sh.cfg.max_session_s).is_none()
    });
    if !live {
        return up.on_upgrade(|s| reject(s, BUSY_CODE, "no owner session"));
    }
    let Some(upstream) = connect_up(&sh, PATH, &qs).await else {
        return text(502, "stream backend unavailable");
    };
    up.on_upgrade(move |s| async move {
        let sock = sh.next_sock();
        let token = CancellationToken::new();
        {
            let mut rt = sh.rt.lock().unwrap();
            rt.subs
                .entry(owner.clone())
                .or_default()
                .push((sock, token.clone()));
            if let Some(s) = rt.sessions.get_mut(&owner) {
                s.subs
                    .entry(sub_sid)
                    .or_insert_with(|| RelayCounter::new(now));
            }
        }
        let t2 = token.clone();
        let check = move || {
            if t2.is_cancelled() {
                Err((BUSY_CODE, "owner closed"))
            } else {
                Ok(Duration::from_millis(200))
            }
        };
        raw_pump(&sh, s, upstream, check, None, None).await;
        if let Some(v) = sh.rt.lock().unwrap().subs.get_mut(&owner) {
            v.retain(|(k, _)| *k != sock);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_rules() {
        let mut s = Session::new(100.0);
        assert_eq!(expired(&s, 100.5, Some(1.0), 0), None);
        assert_eq!(expired(&s, 101.0, Some(1.0), 0), Some("idle"));
        s.last_activity = 100.9;
        assert_eq!(expired(&s, 101.5, Some(1.0), 0), None);
        assert_eq!(expired(&s, 101.5, None, 1), Some("max-session"));
        assert_eq!(expired(&s, 200.0, Some(1.0), 1), Some("idle"));
        assert_eq!(expired(&s, 200.0, None, 0), None);
    }
}
