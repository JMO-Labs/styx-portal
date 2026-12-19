//! `/files` listing and download from the console user's Downloads (contract §4.8).
use super::server::{Shared, empty};
use axum::body::Body;
use axum::http::{Method, header};
use axum::response::Response;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::path::{Component, Path, PathBuf};

/// Python `urllib.parse.quote`: everything but `A-Za-z0-9_.-~/` is escaped.
const QUOTE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'.')
    .remove(b'-')
    .remove(b'~');

fn quote(s: &str) -> String {
    utf8_percent_encode(s, QUOTE).to_string()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn ctype(p: &Path) -> &'static str {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html",
        Some("txt") => "text/plain",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn display(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").map(String::from).unwrap_or(s)
}

fn html_resp(body: String) -> Response {
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(body))
        .unwrap()
}

pub async fn serve(sh: &Shared, req: axum::extract::Request) -> Response {
    let Some(dir) = sh.platform.files_dir() else {
        return empty(404);
    };
    let Ok(base) = dir.canonicalize() else {
        return empty(404);
    };
    let raw = req.uri().path().strip_prefix("/files").unwrap_or("");
    if raw.is_empty() {
        return redirect("files/");
    }
    let rel = percent_decode_str(raw.trim_start_matches('/'))
        .decode_utf8_lossy()
        .to_string();
    let joined = base.join(&rel);
    let target = match joined.canonicalize() {
        Ok(t) => t,
        Err(_) => {
            return if lexical(&joined).starts_with(&base) {
                empty(404)
            } else {
                empty(403)
            };
        }
    };
    if !target.starts_with(&base) {
        return empty(403);
    }
    let head = req.method() == Method::HEAD;
    if target.is_file() {
        return match tokio::fs::read(&target).await {
            Ok(data) => Response::builder()
                .header(header::CONTENT_TYPE, ctype(&target))
                .header(header::CONTENT_LENGTH, data.len())
                .body(if head {
                    Body::empty()
                } else {
                    Body::from(data)
                })
                .unwrap(),
            Err(_) => empty(404),
        };
    }
    if !target.is_dir() {
        return empty(404);
    }
    if !req.uri().path().ends_with('/') {
        let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("");
        return redirect(&format!("{}/", quote(name)));
    }
    let Ok(rd) = std::fs::read_dir(&target) else {
        return empty(403);
    };
    let mut items: Vec<(bool, String)> = rd
        .filter_map(Result::ok)
        .map(|e| {
            (
                e.path().is_dir(),
                e.file_name().to_string_lossy().to_string(),
            )
        })
        .collect();
    items.sort_by_key(|(d, n)| (!*d, n.to_lowercase()));
    let rows: String = items
        .iter()
        .map(|(d, n)| {
            let sl = if *d { "/" } else { "" };
            format!(
                "<li><a href=\"{}{sl}\">{}{sl}</a></li>",
                quote(n),
                escape(n)
            )
        })
        .collect();
    let rows = if rows.is_empty() {
        "<li><em>empty</em></li>".into()
    } else {
        rows
    };
    let up = if target == base {
        ""
    } else {
        "<li><a href=\"../\">../</a></li>"
    };
    html_resp(format!(
        "<!doctype html><meta charset='utf-8'><title>Files</title><style>body{{font:14px sans-serif;background:#fff;color:#222;padding:1.5em}}li{{margin:.25em 0}}</style><h2>{}</h2><ul>{up}{rows}</ul>",
        escape(&display(&target))
    ))
}

fn redirect(loc: &str) -> Response {
    Response::builder()
        .status(301)
        .header(header::LOCATION, loc)
        .body(Body::empty())
        .unwrap()
}
