//! The workstation's preview in the portal: the streaming page posts a small JPEG of its picture
//! to the gateway, which keeps the newest one in the state directory, and the agent sends it on
//! after its next heartbeat. Nothing captures the screen for it, so there is no new picture unless
//! somebody streams, and the portal keeps the last one once the stream ends.
use crate::fsutil::write_atomic_private;
use crate::portal::client::PortalClient;
use std::path::Path;

/// The portal's own limit.
pub const MAX_BYTES: usize = 512 * 1024;
/// Names the portal user whose stream the picture shows: set by the portal's proxy on the page's
/// request, sent back with the picture.
pub const OWNER_HEADER: &str = "x-styx-uid";
const NAME: &str = "thumb.jpg";

/// Keep a JPEG for the next [`upload`]; false when it is not one or cannot be written. The file is
/// the owner's id (empty for a page opened past the portal), a line feed and the picture.
pub fn store(dir: &Path, owner: &str, data: &[u8]) -> bool {
    let named = owner.len() <= 64
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !named || !data.starts_with(b"\xff\xd8\xff") || data.len() > MAX_BYTES {
        return false;
    }
    let file = [owner.as_bytes(), b"\n", data].concat();
    write_atomic_private(&dir.join(NAME), &file)
        .inspect_err(|e| tracing::warn!("preview not kept: {e}"))
        .is_ok()
}

/// The owner and picture waiting, taken so that it is sent once.
fn take(dir: &Path) -> Option<(String, Vec<u8>)> {
    let path = dir.join(NAME);
    let mut owner = std::fs::read(&path).ok()?;
    std::fs::remove_file(&path).ok()?;
    let data = owner.split_off(owner.iter().position(|b| *b == b'\n')? + 1);
    owner.pop();
    Some((String::from_utf8(owner).ok()?, data))
}

/// Send the picture waiting, if any. One that cannot be sent is dropped: a newer one follows.
pub async fn upload(client: &PortalClient, dir: &Path) {
    let Some((owner, data)) = take(dir) else {
        return;
    };
    let headers = [("content-type", "image/jpeg"), (OWNER_HEADER, &owner)];
    let sent = client.post_bytes("/api/agent/thumbnail", &headers, data);
    if let Err(e) = sent.await {
        tracing::warn!("preview not sent: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_kept_with_its_owner_until_it_is_taken_once() {
        let d = tempfile::tempdir().unwrap();
        assert!(!store(d.path(), "u", b"<svg/>"));
        assert!(!store(d.path(), "u\nv", b"\xff\xd8\xff"));
        assert!(take(d.path()).is_none());
        assert!(store(d.path(), "u-1", b"\xff\xd8\xffold"));
        assert!(store(d.path(), "u-2", b"\xff\xd8\xffa\nb"));
        let kept = ("u-2".to_string(), b"\xff\xd8\xffa\nb".to_vec());
        assert_eq!(take(d.path()), Some(kept));
        assert!(take(d.path()).is_none());
        assert!(store(d.path(), "", b"\xff\xd8\xff"));
        assert_eq!(take(d.path()).unwrap().0, "");
    }
}
