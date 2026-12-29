//! Favicon and game-mode endpoints (contract §4.3, §4.7).
use super::config::Transport;
use super::server::{Shared, empty, origin_ok, text};
use crate::engine_spec::read_stream_mode;
use axum::body::Body;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use serde_json::Value;

pub fn favicon(sh: &Shared) -> Response {
    let Some((bytes, ctype, _)) = crate::favicon::read(&sh.cfg.icon_dir) else {
        return empty(404);
    };
    Response::builder()
        .header(header::CONTENT_TYPE, ctype)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        )
        .body(Body::from(bytes))
        .unwrap()
}

/// `0 < round(w*dpr), round(h*dpr) <= 20000`.
pub fn size_ok(d: &Value) -> bool {
    let dpr = num(d.get("dpr")).unwrap_or(1.0);
    match (num(d.get("w")), num(d.get("h"))) {
        (Some(w), Some(h)) => [w * dpr, h * dpr]
            .iter()
            .all(|v| v.is_finite() && (1.0..=20000.0).contains(&v.round())),
        _ => false,
    }
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `POST /styx/gamemode {active, w, h, dpr?}` or `{diag}`; the size is only validated
/// (no seat to pin here), then reported to the platform.
pub async fn gamemode(sh: &Shared, req: axum::extract::Request) -> Response {
    let d = match json_body(req).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if d.get("diag").is_some_and(Value::is_object) {
        return empty(204);
    }
    if size_ok(&d) {
        let dpr = num(d.get("dpr")).unwrap_or(1.0);
        let px = |k| (num(d.get(k)).unwrap_or(0.0) * dpr).round() as u32;
        let (active, size) = (d["active"] == true, (px("w"), px("h")));
        let platform = sh.platform.clone();
        tokio::task::spawn_blocking(move || platform.game_mode(active, size));
        empty(204)
    } else {
        text(400, "bad size")
    }
}

/// `POST /styx/thumb`: the page's small JPEG of its stream, kept beside the state file for the
/// agent to send to the portal ([`crate::thumb`]). Taken from the controller's page alone, by its
/// `styx_vid`.
pub async fn thumb(sh: &Shared, req: axum::extract::Request) -> Response {
    if !origin_ok(req.headers()) {
        return text(403, "forbidden origin");
    }
    let owner = req
        .headers()
        .get(crate::thumb::OWNER_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let (_, vid) = super::viewers::split_vid(req.uri().query().unwrap_or(""), "");
    let now = crate::fsutil::now_unix();
    if !sh.rt.lock().unwrap().viewers.controls(&vid, now, 5.0) {
        return text(403, "not the controller");
    }
    let Ok(body) = http_body_util::Limited::new(req.into_body(), crate::thumb::MAX_BYTES)
        .collect()
        .await
    else {
        return text(413, "thumbnail too large");
    };
    let dir = sh.cfg.state_path.with_file_name("");
    if crate::thumb::store(&dir, &owner, &body.to_bytes()) {
        empty(204)
    } else {
        text(400, "not a JPEG")
    }
}

/// A same-origin JSON body of at most 4 KiB, or the response refusing it.
async fn json_body(req: axum::extract::Request) -> Result<Value, Response> {
    if !origin_ok(req.headers()) {
        return Err(text(403, "forbidden origin"));
    }
    let body = http_body_util::Limited::new(req.into_body(), 4096)
        .collect()
        .await
        .map_err(|_| text(400, "bad size"))?
        .to_bytes();
    Ok(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// The longest side the engine's WebRTC page asks for (`STREAM_SIDE_CAP`).
const WEBRTC_SIDE: u32 = 4080;

/// Whether the next page streams over WebRTC: the viewer's pick, or the portal's setting.
fn webrtc(sh: &Shared) -> bool {
    let picked = sh.cfg.state_path.parent().and_then(read_stream_mode);
    picked.map_or(sh.cfg.transport == Transport::WebRtc, |m| m == "webrtc")
}

/// What the WebRTC page asks for in a window of `size`: both sides scaled down together to its
/// cap, then even. A page that opens tells its window alone, and a display made at that size
/// would be resized as the stream starts.
fn webrtc_size((w, h): (u32, u32)) -> (u32, u32) {
    let long = w.max(h);
    if long <= WEBRTC_SIDE {
        return (w, h);
    }
    let px = |side: u32| ((side * WEBRTC_SIDE / long) & !1).max(2);
    (px(w), px(h))
}

/// `POST /styx/opened {ms, page_ms, webrtc, relayed?, signal_ms?, offer_ms?, ice_ms?, link_ms?}`:
/// how long a page took to show its first picture, and over WebRTC to reach each step, for the log
/// only.
pub async fn opened(req: axum::extract::Request) -> Response {
    let d = match json_body(req).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let ms_of = |k| d.get(k).and_then(Value::as_u64).filter(|v| *v <= 600_000);
    if let (Some(ms), Some(page_ms)) = (ms_of("ms"), ms_of("page_ms")) {
        let webrtc = d.get("webrtc").and_then(Value::as_bool) == Some(true);
        let relayed = d.get("relayed").and_then(Value::as_bool);
        tracing::info!(
            ms,
            page_ms,
            webrtc,
            relayed,
            signal_ms = ms_of("signal_ms"),
            offer_ms = ms_of("offer_ms"),
            ice_ms = ms_of("ice_ms"),
            link_ms = ms_of("link_ms"),
            "a page showed its first picture"
        );
    }
    empty(204)
}

/// `POST /styx/viewport {w, h, display?, opening?}`: the stream size in physical pixels the page asked the
/// engine for (its `r,WxH`), reported to the platform so a later stream can get it natively.
/// `display: "display2"` is a second-screen page, which repeats it while open and sends
/// `{display: "display2", closed: true}` as it closes. `opening: true` is a page that has just
/// loaded and streams next.
pub async fn viewport(sh: &Shared, req: axum::extract::Request) -> Response {
    let d = match json_body(req).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if d.get("display").and_then(Value::as_str) == Some("display2")
        && d.get("closed").and_then(Value::as_bool) == Some(true)
    {
        let platform = sh.platform.clone();
        let _ = tokio::task::spawn_blocking(move || platform.second_screen_closed()).await;
        return empty(204);
    }
    // The values used are the values checked: whole pixels, no `dpr`.
    let px = |k| {
        num(d.get(k))
            .map(f64::round)
            .filter(|v| (1.0..=20000.0).contains(v))
            .map(|v| v as u32)
    };
    let (Some(w), Some(h)) = (px("w"), px("h")) else {
        return text(400, "bad size");
    };
    let size = (w, h);
    let second = d.get("display").and_then(Value::as_str) == Some("display2");
    let opening = d.get("opening").and_then(Value::as_bool) == Some(true);
    if opening && !sh.idle() {
        // Someone streams: the page may be refused, or only watch. If it does take the seat, it
        // sends its size again with its stream.
        return empty(204);
    }
    let size = if opening && webrtc(sh) {
        webrtc_size(size)
    } else {
        size
    };
    let platform = sh.platform.clone();
    let asked = move || {
        if second {
            return platform.second_screen(size);
        }
        let replaced = platform.viewport(size);
        if opening {
            platform.stream_opening();
        }
        replaced
    };
    match tokio::task::spawn_blocking(asked).await {
        Ok(true) => axum::Json(serde_json::json!({ "replaced": true })).into_response(),
        _ => empty(204),
    }
}
