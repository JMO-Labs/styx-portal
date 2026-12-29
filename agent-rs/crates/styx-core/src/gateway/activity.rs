//! What counts as viewer input / a video frame (contract §5.5, §5.6, §11.10).

#[derive(Debug, Clone, Copy)]
pub enum Msg<'a> {
    Text(&'a str),
    Binary(&'a [u8]),
}

/// Python `str.isupper`: at least one cased char and none lowercase.
fn is_upper(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

/// Client→server message that counts as a person using the seat.
pub fn is_activity(m: &Msg) -> bool {
    match m {
        Msg::Binary(_) => true,
        Msg::Text(s) => {
            let cmd = s.split(',').next().unwrap_or("");
            !(is_upper(cmd) || cmd.starts_with('_') || cmd == "pong")
        }
    }
}

/// Pointer motion with no button and no wheel: input, but not worth re-arming starvation.
pub fn is_bare_motion(m: &Msg) -> bool {
    let Msg::Text(s) = m else { return false };
    let t: Vec<&str> = s.split(',').collect();
    matches!(t[0], "m" | "m2") && t.len() >= 5 && t[3] == "0" && t[4] == "0"
}

/// Upstream→client binary message that is video (`0x01` is audio).
pub fn is_frame(data: &[u8]) -> bool {
    data.first() != Some(&1)
}

/// Gap since the previous client message while video is on (log-only diagnostics).
pub struct StallClock {
    last: f64,
    video: bool,
}

/// Above the one message a second a page sends while its screen is still.
const STALL_LOG_S: f64 = 2.0;

impl StallClock {
    pub fn new(now: f64) -> Self {
        Self {
            last: now,
            video: false,
        }
    }

    pub fn tick(&mut self, m: &Msg, now: f64) -> Option<f64> {
        let gap = now - self.last;
        let hit = (self.video && gap > STALL_LOG_S).then_some(gap);
        self.last = now;
        if let Msg::Text(s) = m {
            match *s {
                "START_VIDEO" => self.video = true,
                "STOP_VIDEO" => self.video = false,
                _ => {}
            }
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Msg::{Binary, Text};

    #[test]
    fn v11_8_is_activity() {
        for s in [
            "CLIENT_FRAME_ACK",
            "START_AUDIO",
            "STOP_VIDEO",
            "SETTINGS,{}",
            "pong,1783193480.9",
            "_f,60",
            "_crf,25",
        ] {
            assert!(!is_activity(&Text(s)), "{s}");
        }
        for s in ["m2,0,0,1", "kd,65", "cw,hello", "r,1920,1080", ""] {
            assert!(is_activity(&Text(s)), "{s}");
        }
        assert!(is_activity(&Binary(&[1, 2])));
    }
    #[test]
    fn v11_8_bare_motion() {
        assert!(is_bare_motion(&Text("m,10,20,0,0")));
        assert!(is_bare_motion(&Text("m2,1,-1,0,0,42")));
        for s in ["m,10,20,1,0", "m,10,20,0,120", "kd,65", "m2,100,100"] {
            assert!(!is_bare_motion(&Text(s)), "{s}");
        }
        assert!(!is_bare_motion(&Binary(&[0])));
    }
    #[test]
    fn frame_is_not_audio() {
        assert!(is_frame(&[0, 1, 2]));
        assert!(!is_frame(&[1, 0]));
        assert!(is_frame(&[]));
    }
    #[test]
    fn v11_10_stall_clock() {
        let mut c = StallClock::new(0.0);
        assert_eq!(c.tick(&Text("kd,65"), 5.0), None);
        assert_eq!(c.tick(&Text("START_VIDEO"), 5.5), None);
        assert_eq!(c.tick(&Text("m2,1,1"), 6.6), None);
        assert_eq!(c.tick(&Text("pong,1"), 9.1), Some(2.5));
        assert_eq!(c.tick(&Binary(&[0]), 9.2), None);
        assert_eq!(c.tick(&Text("STOP_VIDEO"), 9.5), None);
        assert_eq!(c.tick(&Text("m2,1,1"), 20.0), None);
        assert_eq!(c.tick(&Text("START_VIDEO"), 20.5), None);
        assert_eq!(c.tick(&Text("m2,1,1"), 23.0), Some(2.5));
    }
}
