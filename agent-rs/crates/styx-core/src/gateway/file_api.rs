//! The dashboard's file manager where uploads are staged apart from the files the user sees
//! (Windows: the engine writes a SYSTEM-only staging folder and the agent moves each upload into
//! the console user's Downloads). The engine would list its empty staging folder, so the gateway
//! answers the listing and downloads from the files dir, through the same confinement and ACL
//! checks as `/files`. Other file-manager writes are refused: uploads are the one way in.
use super::files;
use super::server::Shared;
use axum::body::Body;
use axum::http::{StatusCode, header};
use axum::response::Response;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::time::UNIX_EPOCH;

/// Whether this platform stages uploads apart from its files dir, so the gateway answers the
/// dashboard's file manager itself.
pub fn split(sh: &Shared) -> bool {
    let p = &sh.platform;
    p.files_dir().is_some() && p.upload_dir() != p.files_dir()
}

fn reply(status: StatusCode, body: Value) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn refuse(status: StatusCode, message: &str) -> Response {
    reply(status, json!({"status": "error", "message": message}))
}

/// `GET /api/file-manager/browse?path=<rel>`: the folder's entries, folders first.
pub async fn browse(sh: &Shared, req: axum::extract::Request) -> Response {
    let rel = req
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("path="))
        .map(|v| {
            percent_decode_str(&v.replace('+', " "))
                .decode_utf8_lossy()
                .to_string()
        })
        .unwrap_or_default();
    // An upload's end refreshes the dashboard before the agent has moved the file out of
    // staging: wait for that (moves take well under a second) so the new file is listed.
    // ponytail: polled, 2 s cap; a move notification if listings ever need to be instant.
    for _ in 0..20 {
        let platform = sh.platform.clone();
        if !tokio::task::spawn_blocking(move || platform.uploads_pending())
            .await
            .unwrap_or(false)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let Some(dir) = sh.platform.files_dir() else {
        return refuse(StatusCode::NOT_FOUND, "No one is signed in");
    };
    let Ok((base, target)) = files::confined(&dir, &rel) else {
        return refuse(StatusCode::NOT_FOUND, "Folder not found");
    };
    if !target.is_dir() || !sh.platform.file_access_ok(&target, false) {
        return refuse(StatusCode::NOT_FOUND, "Folder not found");
    }
    let Ok(rd) = std::fs::read_dir(&target) else {
        return refuse(StatusCode::FORBIDDEN, "Folder not readable");
    };
    let prefix = target
        .strip_prefix(&base)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let mut entries: Vec<Value> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            if md.file_type().is_symlink() {
                return None; // ponytail: links are not followed or listed, as downloads refuse them
            }
            let name = e.file_name().to_string_lossy().to_string();
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let secs = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            Some(json!({
                "name": name, "path": path, "is_dir": md.is_dir(),
                "size": if md.is_dir() { Value::Null } else { md.len().into() },
                "mtime": iso8601(secs),
            }))
        })
        .collect();
    entries.sort_by_key(|e| {
        (
            !e["is_dir"].as_bool().unwrap_or(false),
            e["name"].as_str().unwrap_or("").to_lowercase(),
        )
    });
    reply(StatusCode::OK, json!({"status": "ok", "entries": entries}))
}

/// Any other `/api/file-manager/*` action (mkdir, rename, delete, zip).
pub fn unsupported() -> Response {
    refuse(
        StatusCode::FORBIDDEN,
        "Not available on this workstation; use Upload to add files",
    )
}

/// Seconds since the epoch as UTC `YYYY-MM-DDTHH:MM:SSZ` (Hinnant's civil-from-days).
fn iso8601(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::iso8601;

    #[test]
    fn epoch_seconds_format_as_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601(1_797_724_799), "2026-12-19T23:59:59Z");
    }
}
