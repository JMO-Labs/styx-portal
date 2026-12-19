//! Favicon and game-mode endpoints (contract §4.3, §4.7).
use super::server::{Shared, empty, origin_ok, text};
use axum::body::Body;
use axum::http::header;
use axum::response::Response;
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
/// (no seat to pin here).
pub async fn gamemode(req: axum::extract::Request) -> Response {
    if !origin_ok(req.headers()) {
        return text(403, "forbidden origin");
    }
    let body = match http_body_util::Limited::new(req.into_body(), 4096)
        .collect()
        .await
    {
        Ok(b) => b.to_bytes(),
        Err(_) => return text(400, "bad size"),
    };
    let d: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if d.get("diag").is_some_and(Value::is_object) {
        return empty(204);
    }
    let ok = size_ok(&d);
    if ok {
        empty(204)
    } else {
        text(400, "bad size")
    }
}
