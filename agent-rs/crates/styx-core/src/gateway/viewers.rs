//! Per-tab viewer bookkeeping and query-string helpers (contract §5.1-5.2).
use super::takeover::{FALLBACK, GUARD_S, MOVED_CODE};
use percent_encoding::percent_decode_str;
use std::collections::{HashMap, HashSet};
use tokio::sync::mpsc::UnboundedSender;

/// Close request for one downstream socket: `(code, reason)`.
pub type Kick = UnboundedSender<(u16, String)>;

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

fn label_or_default(l: &str) -> String {
    if l.is_empty() { FALLBACK } else { l }.to_string()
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
    label: String,
    kicks: Vec<(u64, Kick)>,
}

#[derive(Debug, Default)]
pub struct Viewers {
    by_vid: HashMap<String, Rec>,
    last_takeover: Option<(f64, String)>,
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
            r.kicks.retain(|(s, _)| *s != sock);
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

    /// Device label and close channel of a freshly attached socket.
    pub fn register(&mut self, vid: &str, sock: u64, label: &str, kick: Kick) {
        let r = self.by_vid.entry(vid.to_string()).or_default();
        r.label = label.to_string();
        r.kicks.push((sock, kick));
    }

    /// Label of the controller that makes `vid` busy: another connected, non-shared tab
    /// with input within `hold` seconds (the most recent one).
    pub fn busy_label(&self, vid: &str, now: f64, hold: f64) -> Option<String> {
        self.by_vid
            .iter()
            .filter(|(k, r)| {
                !r.socks.is_empty()
                    && !r.shared
                    && *k != vid
                    && r.last_input > 0.0
                    && now - r.last_input < hold
            })
            .max_by(|a, b| a.1.last_input.total_cmp(&b.1.last_input))
            .map(|(_, r)| label_or_default(&r.label))
    }

    pub fn busy(&self, vid: &str, now: f64, hold: f64) -> bool {
        self.busy_label(vid, now, hold).is_some()
    }

    /// Move the stream to `vid`: ask every other live non-shared vid's sockets to close
    /// `4004 moved:<label>`. `Err(label)` when a take-over happened less than
    /// [`GUARD_S`] ago (nothing is closed). Nothing to move (a reload of the same tab)
    /// is `Ok(0)` and does not arm the guard. Shared viewers stay.
    pub fn take_over(&mut self, vid: &str, label: &str, now: f64) -> Result<usize, String> {
        let others = |r: &Rec| !r.shared && !r.socks.is_empty();
        if !self.by_vid.iter().any(|(k, r)| k != vid && others(r)) {
            return Ok(0);
        }
        if let Some((t, who)) = &self.last_takeover
            && now - *t < GUARD_S
        {
            return Err(label_or_default(who));
        }
        let reason = format!("moved:{label}");
        let mut n = 0;
        for (_, r) in self.by_vid.iter().filter(|(k, r)| *k != vid && others(r)) {
            for (_, k) in &r.kicks {
                n += usize::from(k.send((MOVED_CODE, reason.clone())).is_ok());
            }
        }
        self.last_takeover = Some((now, label.to_string()));
        Ok(n)
    }

    /// Over WebRTC the engine keeps one watcher: two would throw each other out for ever. The
    /// newest has it; the others' sockets close `4004 moved:<label>`, which ends their retries.
    pub fn take_watch(&mut self, vid: &str, label: &str) {
        let others = self.by_vid.iter().filter(|(k, r)| *k != vid && r.shared);
        for (_, k) in others.flat_map(|(_, r)| &r.kicks) {
            let _ = k.send((MOVED_CODE, format!("moved:{label}")));
        }
    }

    /// A sub-display window needs its owner tab to be a live, non-shared viewer.
    pub fn has_live_owner(&self, owner: &str) -> bool {
        self.by_vid
            .get(owner)
            .is_some_and(|r| !r.socks.is_empty() && !r.shared)
    }

    /// Whether `vid` controls the stream, or did until less than `grace` seconds ago with nobody
    /// controlling it since: a page closing.
    pub fn controls(&self, vid: &str, now: f64, grace: f64) -> bool {
        let alone = || {
            !self
                .by_vid
                .values()
                .any(|r| !r.socks.is_empty() && !r.shared)
        };
        self.has_live_owner(vid)
            || self.by_vid.get(vid).is_some_and(|r| {
                !r.shared && r.left_at.is_some_and(|l| now - l <= grace) && alone()
            })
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
    #[test]
    fn busy_label_is_the_active_vids() {
        let mut v = Viewers::default();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        v.attach("A", 1, false, T);
        v.register("A", 1, "iPhone", tx);
        assert_eq!(v.busy_label("B", T + 1.0, 300.0), None, "no input yet");
        v.mark_input("A", T);
        assert_eq!(v.busy_label("B", T + 1.0, 300.0).as_deref(), Some("iPhone"));
        assert_eq!(
            v.busy_label("A", T + 1.0, 300.0),
            None,
            "never against itself"
        );
        v.attach("C", 2, false, T);
        v.mark_input("C", T + 0.5);
        assert_eq!(
            v.busy_label("B", T + 1.0, 300.0).as_deref(),
            Some("another device")
        );
    }
    #[test]
    fn take_over_kicks_others_not_viewers_or_self() {
        let mut v = Viewers::default();
        let mut rx = vec![];
        for (vid, sock, shared) in [("A", 1, false), ("S", 2, true), ("N", 3, false)] {
            let (tx, r) = tokio::sync::mpsc::unbounded_channel();
            v.attach(vid, sock, shared, T);
            v.register(vid, sock, vid, tx);
            rx.push(r);
        }
        assert_eq!(v.take_over("N", "Mac", T + 1.0), Ok(1));
        assert_eq!(rx[0].try_recv(), Ok((4004, "moved:Mac".to_string())));
        assert!(rx[1].try_recv().is_err(), "shared viewer untouched");
        assert!(rx[2].try_recv().is_err(), "new vid untouched");
    }
    #[test]
    fn rapid_second_take_over_refused() {
        let mut v = Viewers::default();
        let mut keep = vec![];
        for (vid, sock) in [("A", 1), ("B", 2)] {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            keep.push(rx);
            v.attach(vid, sock, false, T);
            v.register(vid, sock, vid, tx);
        }
        assert_eq!(v.take_over("B", "B", T), Ok(1));
        assert_eq!(v.take_over("A", "A", T + 1.0), Err("B".to_string()));
        assert_eq!(v.take_over("A", "A", T + 2.0), Ok(1), "guard expired");
    }
    #[test]
    fn take_over_with_nobody_else_is_free() {
        let mut v = Viewers::default();
        v.attach("A", 1, false, T);
        assert_eq!(v.take_over("A", "A", T), Ok(0));
        assert_eq!(v.take_over("A", "A", T), Ok(0), "no guard armed");
    }
}
