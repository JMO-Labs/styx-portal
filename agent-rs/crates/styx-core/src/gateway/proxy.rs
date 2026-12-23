//! Reverse proxy to the engine's HTTP port (contract §4.4, §4.6, §4.9).
use super::headers::{is_hop, relative_location};
use super::server::{Shared, text};
use axum::body::Body;
use axum::http::{HeaderValue, Method, header};
use axum::response::Response;
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use std::time::Duration;

pub type Client = HyperClient<HttpConnector, Body>;

pub fn client() -> Client {
    let mut c = HttpConnector::new();
    c.set_connect_timeout(Some(Duration::from_secs(10)));
    HyperClient::builder(TokioExecutor::new())
        .pool_max_idle_per_host(0)
        .build(c)
}

const UNAVAILABLE: &str = "stream backend unavailable";

/// Forward `req` to `<upstream><pq>` as-is (minus hop headers) and stream the answer back.
pub async fn forward(sh: &Shared, req: axum::extract::Request, pq: &str) -> Response {
    let (parts, body) = req.into_parts();
    let Ok(bytes) = body.collect().await.map(|b| b.to_bytes()) else {
        return text(400, "bad request body");
    };
    let mut b = hyper::Request::builder()
        .method(parts.method.clone())
        .uri(format!("{}{}", sh.upstream(), pq));
    for (k, v) in &parts.headers {
        if !is_hop(k.as_str()) {
            b = b.header(k, v);
        }
    }
    let Ok(up_req) = b.body(Body::from(bytes.clone())) else {
        return text(400, "bad request");
    };
    let resp = match sh.client.request(up_req).await {
        Ok(r) => r,
        Err(_) => return text(502, UNAVAILABLE),
    };
    let (rp, rb) = resp.into_parts();
    let mut out = Response::builder().status(rp.status);
    if rp.status == hyper::StatusCode::OK && parts.uri.path().starts_with("/assets/") {
        // Named by their content, so a copy never goes stale.
        out = out.header(
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        );
    }
    for (k, v) in &rp.headers {
        if is_hop(k.as_str()) {
            continue;
        }
        if k == header::LOCATION {
            let loc = relative_location(v.to_str().unwrap_or(""), parts.uri.path());
            if let Ok(hv) = HeaderValue::from_str(&loc) {
                out = out.header(k, hv);
            }
        } else {
            out = out.header(k, v);
        }
    }
    if parts.method == Method::POST
        && parts.uri.path().ends_with("/api/switch")
        && rp.status.is_success()
    {
        remember_mode(sh, &bytes);
    }
    out.body(Body::new(rb)).unwrap()
}

/// Keep the sidebar's transport pick so a restarted engine starts in it.
fn remember_mode(sh: &Shared, body: &Bytes) {
    let mode = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        // The page's own fallback says so: one viewer's network is not a pick to keep.
        .filter(|v| v.get("auto") != Some(&serde_json::Value::Bool(true)))
        .and_then(|v| v.get("mode").and_then(|m| m.as_str().map(String::from)));
    if let Some(m) = mode.filter(|m| m == "webrtc" || m == "websockets")
        && !sh.cfg.state_path.as_os_str().is_empty()
    {
        super::gw_state::write_stream_mode(&sh.cfg.state_path, &m);
    }
}

/// `GET /` from the engine with no headers: `(status, Location, body)`, or the error response.
pub async fn fetch_index(sh: &Shared) -> Result<(u16, Option<String>, Bytes), Response> {
    let req = hyper::Request::builder()
        .uri(format!("{}/", sh.upstream()))
        .body(Body::empty())
        .unwrap();
    let fut = async {
        let r = sh
            .client
            .request(req)
            .await
            .map_err(|_| text(502, UNAVAILABLE))?;
        let (p, b) = r.into_parts();
        let body = b
            .collect()
            .await
            .map_err(|_| text(502, UNAVAILABLE))?
            .to_bytes();
        let loc = p
            .headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        Ok((p.status.as_u16(), loc, body))
    };
    match tokio::time::timeout(Duration::from_secs(15), fut).await {
        Ok(r) => r,
        Err(_) => Err(text(504, "stream backend timed out")),
    }
}
