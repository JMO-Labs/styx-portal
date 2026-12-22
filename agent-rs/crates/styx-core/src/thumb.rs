//! The workstation's preview in the portal: the streaming page posts a small JPEG of its picture
//! to the gateway, which keeps the newest one in the state directory, and the agent sends it on
//! after its next heartbeat. Nothing captures the screen for it, so there is no new picture unless
//! somebody streams, and the portal keeps the last one once the stream ends.
use crate::fsutil::write_atomic_private;
use crate::portal::client::PortalClient;
use std::path::Path;

/// The portal's own limit.
pub const MAX_BYTES: usize = 512 * 1024;
const NAME: &str = "thumb.jpg";

/// Keep a JPEG for the next [`upload`]; false when it is not one or cannot be written.
pub fn store(dir: &Path, data: &[u8]) -> bool {
    if !data.starts_with(b"\xff\xd8\xff") || data.len() > MAX_BYTES {
        return false;
    }
    write_atomic_private(&dir.join(NAME), data)
        .inspect_err(|e| tracing::warn!("preview not kept: {e}"))
        .is_ok()
}

/// The picture waiting, taken so that it is sent once.
fn take(dir: &Path) -> Option<Vec<u8>> {
    let path = dir.join(NAME);
    let data = std::fs::read(&path).ok()?;
    std::fs::remove_file(&path).ok()?;
    Some(data)
}

/// Send the picture waiting, if any. One that cannot be sent is dropped: a newer one follows.
pub async fn upload(client: &PortalClient, dir: &Path) {
    let Some(data) = take(dir) else { return };
    let sent = client.post_bytes("/api/agent/thumbnail", "image/jpeg", data);
    if let Err(e) = sent.await {
        tracing::warn!("preview not sent: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_kept_until_it_is_taken_once() {
        let d = tempfile::tempdir().unwrap();
        assert!(!store(d.path(), b"<svg/>"));
        assert!(take(d.path()).is_none());
        assert!(store(d.path(), b"\xff\xd8\xffold"));
        assert!(store(d.path(), b"\xff\xd8\xffnew"));
        assert_eq!(take(d.path()).unwrap(), b"\xff\xd8\xffnew");
        assert!(take(d.path()).is_none());
    }
}
