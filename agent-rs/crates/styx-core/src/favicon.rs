//! Workstation favicon cache: `favicon`, `favicon.type`, `favicon.etag` in the state
//! dir, each written atomically, etag last (contract §4.7).
use crate::fsutil::write_atomic;
use crate::portal::PortalClient;
use std::path::Path;

pub const MAX_BYTES: usize = 512 * 1024;
const TYPES: [&str; 4] = ["image/png", "image/svg+xml", "image/x-icon", "image/webp"];

fn cached_etag(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("favicon.etag"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// `(body, content type, etag)`, or `None` when nothing complete is cached.
pub fn read(dir: &Path) -> Option<(Vec<u8>, String, String)> {
    Some((
        std::fs::read(dir.join("favicon")).ok()?,
        std::fs::read_to_string(dir.join("favicon.type"))
            .ok()?
            .trim()
            .to_string(),
        std::fs::read_to_string(dir.join("favicon.etag"))
            .ok()?
            .trim()
            .to_string(),
    ))
}

pub fn needs_sync(dir: &Path, etag: &str) -> bool {
    !etag.is_empty() && etag != cached_etag(dir)
}

/// Validate and cache a fetched icon. The stored etag is the one the fetch returned
/// (`fallback_etag` from the heartbeat when it had none). Never panics; any problem keeps
/// the old cache and returns false.
pub fn store(
    dir: &Path,
    fallback_etag: &str,
    fetched: Result<(Vec<u8>, String, String), String>,
) -> bool {
    let (body, ctype, got) = match fetched {
        Ok(f) => f,
        Err(e) => {
            log_warn(&format!("favicon sync failed: {e}"));
            return false;
        }
    };
    if !TYPES.contains(&ctype.as_str()) || body.is_empty() || body.len() > MAX_BYTES {
        log_warn(&format!(
            "favicon sync failed: unusable icon response ({ctype}, {} bytes)",
            body.len()
        ));
        return false;
    }
    let etag = if got.is_empty() { fallback_etag } else { &got };
    let put = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        write_atomic(&dir.join("favicon.type"), ctype.as_bytes())?;
        write_atomic(&dir.join("favicon"), &body)?;
        write_atomic(&dir.join("favicon.etag"), etag.as_bytes())
    };
    match put() {
        Ok(()) => true,
        Err(e) => {
            log_warn(&format!("favicon sync failed: {e}"));
            false
        }
    }
}

fn log_warn(msg: &str) {
    tracing::warn!("{msg}");
}

/// Fetch the icon when the heartbeat's `etag` is new.
pub async fn sync(client: &PortalClient, dir: &Path, etag: &str) -> bool {
    if !needs_sync(dir, etag) {
        return false;
    }
    let fetched = client
        .get_bytes("/api/agent/icon")
        .await
        .map_err(|e| e.to_string());
    store(dir, etag, fetched)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(etag: &str) -> Result<(Vec<u8>, String, String), String> {
        Ok((b"PNGDATA".to_vec(), "image/png".into(), etag.into()))
    }
    fn no_tmp(d: &Path) -> bool {
        std::fs::read_dir(d)
            .unwrap()
            .all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp"))
    }

    #[test]
    fn v11_16_store_and_read() {
        let d = tempfile::tempdir().unwrap();
        assert!(store(d.path(), "e1", png("e1")));
        assert_eq!(
            read(d.path()).unwrap(),
            (
                b"PNGDATA".to_vec(),
                "image/png".to_string(),
                "e1".to_string()
            )
        );
        assert!(no_tmp(d.path()));
    }
    #[test]
    fn v11_16_same_etag_no_sync() {
        let d = tempfile::tempdir().unwrap();
        assert!(needs_sync(d.path(), "e1"));
        assert!(store(d.path(), "e1", png("e1")));
        assert!(!needs_sync(d.path(), "e1"));
        assert!(!needs_sync(d.path(), ""));
        assert!(needs_sync(d.path(), "e2"));
    }
    #[test]
    fn v11_16_new_etag_rewrites_svg() {
        let d = tempfile::tempdir().unwrap();
        assert!(store(d.path(), "e1", png("e1")));
        assert!(store(
            d.path(),
            "e2",
            Ok((b"<svg/>".to_vec(), "image/svg+xml".into(), "e2".into()))
        ));
        assert_eq!(
            read(d.path()).unwrap(),
            (
                b"<svg/>".to_vec(),
                "image/svg+xml".to_string(),
                "e2".to_string()
            )
        );
    }
    #[test]
    fn v11_16_reject_type_and_size() {
        let d = tempfile::tempdir().unwrap();
        assert!(!store(
            d.path(),
            "e",
            Ok((b"x".to_vec(), "text/html".into(), "e".into()))
        ));
        assert!(!store(
            d.path(),
            "e",
            Ok((vec![0; 512 * 1024 + 1], "image/png".into(), "e".into()))
        ));
        assert!(!store(
            d.path(),
            "e",
            Ok((vec![], "image/png".into(), "e".into()))
        ));
        assert!(read(d.path()).is_none());
        assert!(store(
            d.path(),
            "e",
            Ok((vec![0; 512 * 1024], "image/png".into(), "e".into()))
        ));
    }
    #[test]
    fn v11_16_fetch_error_keeps_old_cache() {
        let d = tempfile::tempdir().unwrap();
        assert!(store(d.path(), "e1", png("e1")));
        assert!(!store(d.path(), "e2", Err("boom".into())));
        assert_eq!(read(d.path()).unwrap().2, "e1");
    }
    #[test]
    fn fallback_etag_used_when_fetch_has_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(store(
            d.path(),
            "hb",
            Ok((b"x".to_vec(), "image/png".into(), "".into()))
        ));
        assert_eq!(read(d.path()).unwrap().2, "hb");
    }
}
