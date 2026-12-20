//! Ask-then-take-over for a second device: device labels, the `styx_takeover` /
//! `styx_dev` query flags and the handover guard that keeps privacy mode steady.
use super::server::{GwRuntime, Shared};
use percent_encoding::percent_decode_str;
use std::sync::Arc;

/// Close code sent to a socket whose stream moved to another device.
pub const MOVED_CODE: u16 = 4004;
/// A second take-over inside this window is refused (engine limit: 3 per 5 s).
pub const GUARD_S: f64 = 1.5;
const MAX_LABEL: usize = 32;
pub const FALLBACK: &str = "another device";

/// Page-supplied label: ASCII letters, digits, space, `-`, `.`; at most 32 chars.
pub fn sanitize_label(raw: &str) -> Option<String> {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '.'))
        .take(MAX_LABEL)
        .collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Coarse device name from a `User-Agent` (iPhone/iPad before Mac, Android before Linux).
pub fn label_from_ua(ua: &str) -> &'static str {
    [
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Mac", "Mac"),
        ("Linux", "Linux"),
    ]
    .iter()
    .find(|(k, _)| ua.contains(k))
    .map_or(FALLBACK, |(_, l)| l)
}

pub struct Flags {
    pub takeover: bool,
    pub label: String,
}

/// `(query without styx_takeover/styx_dev, flags)`; label = `styx_dev` else the UA's.
pub fn split_flags(qs: &str, ua: &str) -> (String, Flags) {
    let (mut takeover, mut dev, mut keep) = (false, None, vec![]);
    for part in qs.split('&') {
        if part == "styx_takeover=1" {
            takeover = true;
        } else if part.starts_with("styx_takeover=") {
        } else if let Some(v) = part.strip_prefix("styx_dev=") {
            dev = sanitize_label(&percent_decode_str(v).decode_utf8_lossy());
        } else if !part.is_empty() {
            keep.push(part);
        }
    }
    let label = dev.unwrap_or_else(|| label_from_ua(ua).to_string());
    (keep.join("&"), Flags { takeover, label })
}

/// Held by a take-over from before the old sockets are closed until the new socket is
/// counted, so the connection count (privacy mode) never drops to 0 in between.
pub struct Handover(Arc<Shared>);

impl Handover {
    pub fn acquire(sh: &Arc<Shared>, rt: &mut GwRuntime) -> Self {
        rt.handover += 1;
        Self(sh.clone())
    }
}

impl Drop for Handover {
    fn drop(&mut self) {
        let zero = {
            let mut rt = self.0.rt.lock().unwrap();
            rt.handover = rt.handover.saturating_sub(1);
            rt.handover == 0 && rt.ws_conns + rt.rtc_conns == 0
        };
        // The new socket never arrived (backend down, client gone): end the stream.
        if zero && let Ok(h) = tokio::runtime::Handle::try_current() {
            let sh = self.0.clone();
            h.spawn(async move { sh.notify_stream(false).await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_sanitizing() {
        assert_eq!(sanitize_label("My iPhone-12.5").unwrap(), "My iPhone-12.5");
        assert_eq!(sanitize_label("a<b>\"c\u{e9}\n").unwrap(), "abc");
        assert_eq!(sanitize_label("  <>  "), None);
        assert_eq!(sanitize_label(&"x".repeat(80)).unwrap().len(), 32);
    }
    #[test]
    fn ua_labels() {
        let ip = "Mozilla/5.0 (iPhone; CPU iPhone OS 17 like Mac OS X)";
        assert_eq!(label_from_ua(ip), "iPhone");
        assert_eq!(label_from_ua("Mozilla/5.0 (Linux; Android 14)"), "Android");
        assert_eq!(label_from_ua("Mozilla/5.0 (Windows NT 10.0)"), "Windows");
        assert_eq!(label_from_ua("Mozilla/5.0 (X11; Linux x86_64)"), "Linux");
        assert_eq!(label_from_ua(""), "another device");
    }
    #[test]
    fn flags_split() {
        let (q, f) = split_flags("a=1&styx_takeover=1&styx_dev=My%20Mac&b=2", "iPhone");
        assert_eq!(q, "a=1&b=2");
        assert!(f.takeover);
        assert_eq!(f.label, "My Mac");
        let (q, f) = split_flags("a=1&styx_takeover=0", "Windows NT");
        assert_eq!(q, "a=1");
        assert!(!f.takeover);
        assert_eq!(f.label, "Windows");
    }
}
