//! `/files` listing and download from the console user's Downloads (contract §4.8).
use super::server::{Shared, empty};
use axum::body::Body;
use axum::http::{Method, header};
use axum::response::Response;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::path::{Component, Path, PathBuf};
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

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

/// Active content never renders same-origin with the gateway.
fn is_active(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("html" | "htm" | "svg" | "xml" | "xhtml")
    )
}

/// `base` + the `Normal` segments of a decoded request path; `None` for anything that
/// could leave `base` (prefix, root, `..`, `\`, `:`, NUL) so no filesystem call ever sees it.
fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut out = base.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    out.starts_with(base).then_some(out)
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

/// The canonical files dir and `rel` resolved inside it. `Err(404)` when either is missing or
/// `rel` is spelled to leave the dir; `Err(403)` when a link leads out of it.
pub fn confined(dir: &Path, rel: &str) -> Result<(PathBuf, PathBuf), u16> {
    let base = dir.canonicalize().map_err(|_| 404u16)?;
    let target = safe_join(&base, rel)
        .ok_or(404u16)?
        .canonicalize()
        .map_err(|_| 404u16)?;
    if target.starts_with(&base) {
        Ok((base, target))
    } else {
        Err(403)
    }
}

/// `/files/...`, the gateway's own listing and downloads.
pub async fn serve(sh: &Shared, req: axum::extract::Request) -> Response {
    serve_at(sh, req, "/files").await
}

/// The same, mounted at `prefix` (`/api/files` answers the dashboard's downloads where uploads
/// are staged apart, see `file_api`).
pub async fn serve_at(sh: &Shared, req: axum::extract::Request, prefix: &str) -> Response {
    let mut r = serve_inner(sh, req, prefix).await;
    let h = r.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::CONTENT_SECURITY_POLICY, "sandbox".parse().unwrap());
    r
}

async fn serve_inner(sh: &Shared, req: axum::extract::Request, prefix: &str) -> Response {
    let Some(dir) = sh.platform.files_dir() else {
        return empty(404);
    };
    let raw = req.uri().path().strip_prefix(prefix).unwrap_or("");
    if raw.is_empty() {
        let leaf = prefix.rsplit('/').next().unwrap_or("files");
        return redirect(&format!("{leaf}/"));
    }
    let rel = percent_decode_str(raw.trim_start_matches('/'))
        .decode_utf8_lossy()
        .to_string();
    let (base, target) = match confined(&dir, &rel) {
        Ok(v) => v,
        Err(status) => return empty(status),
    };
    if !sh.platform.file_access_ok(&target, false) {
        return empty(404);
    }
    let head = req.method() == Method::HEAD;
    if target.is_file() {
        let Ok(file) = tokio::fs::File::open(&target).await else {
            return empty(404);
        };
        let Ok(len) = file.metadata().await.map(|m| m.len()) else {
            return empty(404);
        };
        let active = is_active(&target);
        let mut b = Response::builder()
            .header(
                header::CONTENT_TYPE,
                if active {
                    "application/octet-stream"
                } else {
                    ctype(&target)
                },
            )
            .header(header::CONTENT_LENGTH, len);
        if active {
            b = b.header(header::CONTENT_DISPOSITION, "attachment");
        }
        // Read as it is sent, no further than the length announced: a log may still grow.
        let body = if head {
            Body::empty()
        } else {
            Body::from_stream(ReaderStream::with_capacity(file.take(len), 64 * 1024))
        };
        return b.body(body).unwrap();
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
