//! Per-tab viewer bookkeeping and query-string helpers (contract §5.1-5.2).
use percent_encoding::percent_decode_str;
use std::collections::{HashMap, HashSet};

pub const MAX_VID: usize = 64;

fn truncate(s: &str) -> String {
    s.chars().take(MAX_VID).collect()
}

/// `(query without styx_vid, vid)`; the vid is raw (not URL-decoded), the last one wins.
pub fn split_vid(qs: &str, fallback: &str) -> (String, String) {
    let (mut vid, mut keep) = (String::new(), vec![]);
    for part in qs.split('&') {
        if let Some(v) = part.strip_prefix("styx_vid=") {
            vid = truncate(v);
        } else if !part.is_empty() {
            keep.push(part);
        }
    }
    (
        keep.join("&"),
        if vid.is_empty() {
            fallback.to_string()
        } else {
            vid
        },
    )
}

/// `(query without styx_sub, owner)`; `Some("")` when named but empty.
pub fn split_sub(qs: &str) -> (String, Option<String>) {
    let (mut owner, mut keep) = (None, vec![]);
    for part in qs.split('&') {
        if let Some(v) = part.strip_prefix("styx_sub=") {
            owner = Some(truncate(&percent_decode_str(v).decode_utf8_lossy()));
        } else if !part.is_empty() {
            keep.push(part);
        }
    }
    (keep.join("&"), owner)
}

/// selkies `role=viewer`: read-only, never owns the seat.
pub fn is_shared(qs: &str) -> bool {
    qs.split('&').any(|p| p == "role=viewer")
}

#[derive(Debug, Default)]
struct Rec {
    socks: HashSet<u64>,
    shared: bool,
    last_input: f64,
    start: Option<f64>,
    left_at: Option<f64>,
    ended: bool,
}

#[derive(Debug, Default)]
pub struct Viewers {
    by_vid: HashMap<String, Rec>,
}

impl Viewers {
    pub fn attach(&mut self, vid: &str, sock: u64, shared: bool, _now: f64) {
        let r = self.by_vid.entry(vid.to_string()).or_default();
        r.socks.insert(sock);
        r.shared = shared;
    }

    pub fn detach(&mut self, vid: &str, sock: u64, now: f64) {
        if let Some(r) = self.by_vid.get_mut(vid) {
            r.socks.remove(&sock);
            if r.socks.is_empty() {
                r.left_at = Some(now);
            }
        }
    }

    pub fn has_sockets(&self, vid: &str) -> bool {
        self.by_vid.get(vid).is_some_and(|r| !r.socks.is_empty())
    }

    pub fn last_input(&self, vid: &str) -> f64 {
        self.by_vid.get(vid).map_or(0.0, |r| r.last_input)
    }

    pub fn mark_input(&mut self, vid: &str, now: f64) {
        if let Some(r) = self.by_vid.get_mut(vid) {
            r.last_input = now;
        }
    }

    /// Another controller tab is connected and had input within `hold` seconds.
    pub fn busy(&self, vid: &str, now: f64, hold: f64) -> bool {
        self.by_vid.iter().any(|(k, r)| {
            !r.socks.is_empty()
                && !r.shared
                && k != vid
                && r.last_input > 0.0
                && now - r.last_input < hold
        })
    }

    /// A sub-display window needs its owner tab to be a live, non-shared viewer.
    pub fn has_live_owner(&self, owner: &str) -> bool {
        self.by_vid
            .get(owner)
            .is_some_and(|r| !r.socks.is_empty() && !r.shared)
    }

    /// First-open time of this vid's session; kept while it has sockets or left less
    /// than `grace` seconds ago, otherwise a new session starts now. Call after `attach`.
    pub fn session_start(&mut self, vid: &str, now: f64, grace: f64) -> f64 {
        let r = self.by_vid.entry(vid.to_string()).or_default();
        match (r.start, r.left_at.take()) {
            (Some(s), Some(l)) if now - l <= grace => s,
            (Some(s), None) => s,
            _ => {
                r.start = Some(now);
                r.ended = false;
                now
            }
        }
    }

    pub fn mark_ended(&mut self, vid: &str) {
        if let Some(r) = self.by_vid.get_mut(vid) {
            r.ended = true;
        }
    }

    pub fn is_ended(&self, vid: &str, now: f64, grace: f64) -> bool {
        self.by_vid.get(vid).is_some_and(|r| {
            r.ended && (!r.socks.is_empty() || r.left_at.is_some_and(|l| now - l <= grace))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: f64 = 1_000_000.0;

    #[test]
    fn v11_11_split_sub() {
        assert_eq!(
            split_sub("x=1&styx_sub=A%201&y=2"),
            ("x=1&y=2".into(), Some("A 1".into()))
        );
        assert_eq!(split_sub("x=1"), ("x=1".into(), None));
        assert_eq!(split_sub(""), ("".into(), None));
        assert_eq!(split_sub("styx_sub="), ("".into(), Some("".into())));
        let long = format!("styx_sub={}", "a".repeat(500));
        assert_eq!(split_sub(&long).1.unwrap().len(), 64);
    }
    #[test]
    fn v11_11_split_vid() {
        assert_eq!(
            split_vid("a=1&styx_vid=abc&b=2", "fb"),
            ("a=1&b=2".into(), "abc".into())
        );
        assert_eq!(split_vid("a=1", "fb"), ("a=1".into(), "fb".into()));
        assert_eq!(split_vid("styx_vid=", "fb").1, "fb");
    }
    #[test]
    fn v11_11_split_vid_truncates() {
        assert_eq!(
            split_vid(&format!("styx_vid={}", "a".repeat(80)), "fb")
                .1
                .len(),
            64
        );
    }
    #[test]
    fn shared_role() {
        assert!(is_shared("a=1&role=viewer"));
        assert!(!is_shared("role=viewers"));
        assert!(!is_shared(""));
    }
    #[test]
    fn busy_rules() {
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        v.mark_input("A", T);
        assert!(
            v.busy("B", T + 1.0, 300.0),
            "other vid with fresh input is busy"
        );
        assert!(!v.busy("A", T + 1.0, 300.0), "same vid never busy");
        assert!(!v.busy("B", T + 301.0, 300.0), "hold expired");
        v.attach("S", 2, true, T);
        v.mark_input("S", T);
        assert!(!v.busy("S", T + 1.0, 0.0));
        let mut v = Viewers::default();
        v.attach("A", 1, true, T);
        v.mark_input("A", T);
        assert!(!v.busy("B", T + 1.0, 300.0), "shared never blocks");
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        assert!(!v.busy("B", T + 1.0, 300.0), "no input never blocks");
        v.mark_input("A", T);
        v.detach("A", 1, T + 1.0);
        assert!(!v.busy("B", T + 2.0, 300.0), "no live socket never blocks");
    }
    #[test]
    fn same_vid_reconnect_two_sockets() {
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        v.mark_input("A", T);
        v.attach("A", 2, false, T + 1.0);
        v.detach("A", 1, T + 1.0);
        assert!(v.has_live_owner("A"));
        v.detach("A", 2, T + 2.0);
        assert!(!v.has_live_owner("A"));
    }
    #[test]
    fn owner_must_be_live_and_not_shared() {
        let mut v = Viewers::default();
        assert!(!v.has_live_owner("A"));
        v.attach("A", 1, true, T);
        assert!(!v.has_live_owner("A"));
        v.attach("B", 2, false, T);
        assert!(v.has_live_owner("B"));
    }
    #[test]
    fn session_start_survives_reconnect_within_grace() {
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        assert_eq!(v.session_start("A", T, 60.0), T);
        v.detach("A", 1, T + 10.0);
        v.attach("A", 2, false, T + 20.0);
        assert_eq!(v.session_start("A", T + 20.0, 60.0), T, "kept within grace");
        v.detach("A", 2, T + 30.0);
        v.attach("A", 3, false, T + 100.0);
        assert_eq!(
            v.session_start("A", T + 100.0, 60.0),
            T + 100.0,
            "restarted after grace"
        );
    }
    #[test]
    fn ended_blocks_reconnect_until_grace() {
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        v.session_start("A", T, 60.0);
        v.mark_ended("A");
        v.detach("A", 1, T + 5.0);
        assert!(v.is_ended("A", T + 10.0, 60.0));
        assert!(!v.is_ended("A", T + 70.0, 60.0));
        assert!(!v.is_ended("nobody", T, 60.0));
        v.attach("A", 2, false, T + 70.0);
        assert_eq!(v.session_start("A", T + 70.0, 60.0), T + 70.0);
        assert!(!v.is_ended("A", T + 71.0, 60.0));
    }
}
