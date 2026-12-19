//! TURN relay byte accounting (contract §5.8).
use serde_json::Value;

pub const MAX_RELAY: u64 = 10_000_000_000_000;
pub const MAX_RELAY_BPS: f64 = 250e6;
pub const RELAY_SLACK_B: f64 = 10_000_000.0;

/// A client-reported cumulative counter: a non-negative integer (not a bool) up to `MAX_RELAY`.
pub fn parse_relay(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= MAX_RELAY)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RelayCounter {
    pub last: u64,
    pub ts: f64,
}

impl RelayCounter {
    pub fn new(now: f64) -> Self {
        Self { last: 0, ts: now }
    }
}

/// Add the positive delta to `total`, capped at what `MAX_RELAY_BPS` could carry since the last credit.
pub fn credit(total: &mut u64, c: &mut RelayCounter, relay: u64, now: f64) {
    if relay > c.last {
        let cap = (now - c.ts).max(0.0) * MAX_RELAY_BPS / 8.0 + RELAY_SLACK_B;
        *total += ((relay - c.last) as f64).min(cap) as u64;
        c.last = relay;
        c.ts = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_relay_rules() {
        assert_eq!(parse_relay(&json!(5)), Some(5));
        assert_eq!(parse_relay(&json!(0)), Some(0));
        for v in [
            json!(-5),
            json!("x"),
            json!(true),
            json!(null),
            json!(5.5),
            json!(10_000_000_000_001u64),
        ] {
            assert_eq!(parse_relay(&v), None, "{v}");
        }
        assert_eq!(parse_relay(&json!(MAX_RELAY)), Some(MAX_RELAY));
    }
    #[test]
    fn v11_13_credit_sequence() {
        let (mut total, mut c) = (0u64, RelayCounter::new(100.0));
        let mut seen = vec![];
        for (i, r) in [96u64, 246, 246, 198, 300].into_iter().enumerate() {
            credit(&mut total, &mut c, r, 100.0 + 10.0 * (i + 1) as f64);
            seen.push(total);
        }
        assert_eq!(seen, [96, 246, 246, 246, 300]);
    }
    #[test]
    fn v11_13_cap() {
        let (mut total, mut c) = (0u64, RelayCounter::new(0.0));
        credit(&mut total, &mut c, 1_000_000_000_000, 1.0);
        assert!(total <= 250_000_000 / 8 + 10_000_000, "{total}");
        let before = total;
        let next = c.last + 5_000_000;
        credit(&mut total, &mut c, next, 11.0);
        assert_eq!(total - before, 5_000_000);
    }
}
