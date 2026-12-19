//! Settings diff and deferred-restart plan (contract §3.4).
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a settings change restarts. Reduced to the portable pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RestartKey {
    #[serde(rename = "selkies")]
    Engine,
    #[serde(rename = "gateway")]
    Gateway,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub old: Value,
    pub keys: Vec<RestartKey>,
}

/// Keys that must reach the running gateway without waiting for viewers to leave.
pub const IMMEDIATE_KEYS: [&str; 3] =
    ["idle_timeout_s", "idle_warn_lead_s", "idle_timeout_enabled"];

/// Deep JSON equality; numbers compare by value (`60 == 60.0`).
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// `idle`/`transport`/TURN-pause reach the gateway only through its launch config,
/// so the gateway always restarts together with the engine.
pub fn restart_keys(_old: &Value, _new: &Value) -> Vec<RestartKey> {
    vec![RestartKey::Engine, RestartKey::Gateway]
}

fn get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.get(k)
}

pub fn must_apply_now(old: &Value, new: &Value) -> bool {
    IMMEDIATE_KEYS
        .iter()
        .any(|k| match (get(old, k), get(new, k)) {
            (None, None) => false,
            (Some(a), Some(b)) => !json_eq(a, b),
            _ => true,
        })
}

pub fn merge_pending(p: Option<Pending>, old: &Value, new: &Value) -> Pending {
    let keys = restart_keys(old, new);
    match p {
        None => Pending {
            old: old.clone(),
            keys,
        },
        Some(mut p) => {
            for k in keys {
                if !p.keys.contains(&k) {
                    p.keys.push(k);
                }
            }
            p
        }
    }
}

/// Which keys to apply now and what stays pending.
pub fn restart_plan(
    p: Option<Pending>,
    apply_now: bool,
    viewers: bool,
) -> (Vec<RestartKey>, Option<Pending>) {
    let Some(p) = p else { return (vec![], None) };
    if !viewers {
        return (p.keys, None);
    }
    if !apply_now {
        return (vec![], Some(p));
    }
    let rest: Vec<RestartKey> = p
        .keys
        .iter()
        .copied()
        .filter(|k| *k != RestartKey::Gateway)
        .collect();
    let left = (!rest.is_empty()).then_some(Pending {
        old: p.old,
        keys: rest,
    });
    (vec![RestartKey::Gateway], left)
}

pub fn disconnect_msg(reason: &Value) -> String {
    let r = reason
        .as_str()
        .filter(|r| matches!(*r, "idle" | "logout" | "access"))
        .unwrap_or("unspecified");
    format!("server requested client disconnect ({r}); restarting gateway")
}

/// The caller deletes `<state_dir>/stream-mode` when this is true.
pub fn transport_changed(old: &Value, new: &Value) -> bool {
    old.get("transport") != new.get("transport")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KB: [RestartKey; 2] = [RestartKey::Engine, RestartKey::Gateway];

    #[test]
    fn v11_1_1_keys_always_engine_and_gateway() {
        assert_eq!(restart_keys(&json!({}), &json!({"idle_timeout_s": 60})), KB);
    }
    #[test]
    fn v11_1_2() {
        assert!(must_apply_now(
            &json!({"idle_timeout_s":900}),
            &json!({"idle_timeout_s":600})
        ));
    }
    #[test]
    fn v11_1_3_missing_differs_from_present() {
        assert!(must_apply_now(
            &json!({}),
            &json!({"idle_timeout_enabled": true})
        ));
    }
    #[test]
    fn v11_1_4() {
        assert!(!must_apply_now(
            &json!({"video_crf":25}),
            &json!({"video_crf":30})
        ));
    }
    #[test]
    fn v11_1_5() {
        let p = merge_pending(None, &json!({}), &json!({"idle_timeout_s":5}));
        assert_eq!(p.old, json!({}));
        assert_eq!(p.keys, KB);
    }
    #[test]
    fn v11_1_6() {
        let idle = merge_pending(None, &json!({}), &json!({"idle_timeout_s":5}));
        let (now, p) = restart_plan(Some(idle), true, true);
        assert_eq!(now, vec![RestartKey::Gateway]);
        assert_eq!(p.unwrap().keys, vec![RestartKey::Engine]);
    }
    #[test]
    fn v11_1_7() {
        let idle = merge_pending(None, &json!({}), &json!({"idle_timeout_s":5}));
        let (_, p) = restart_plan(Some(idle), true, true);
        let (now, p2) = restart_plan(p.clone(), false, true);
        assert!(now.is_empty());
        assert_eq!(p2, p);
    }
    #[test]
    fn v11_1_8() {
        let p = Pending {
            old: json!({}),
            keys: vec![RestartKey::Engine],
        };
        assert_eq!(
            restart_plan(Some(p), false, false),
            (vec![RestartKey::Engine], None)
        );
    }
    #[test]
    fn v11_1_9() {
        let idle = merge_pending(None, &json!({}), &json!({"idle_timeout_s":5}));
        assert_eq!(restart_plan(Some(idle), true, false), (KB.to_vec(), None));
    }
    #[test]
    fn v11_1_10() {
        assert_eq!(restart_plan(None, true, true), (vec![], None));
    }
    #[test]
    fn v11_1_11() {
        let p = merge_pending(None, &json!({"x":1}), &json!({"x":2}));
        let p = merge_pending(Some(p), &json!({"x":2}), &json!({"x":3}));
        assert_eq!(p.old, json!({"x":1}));
        assert_eq!(p.keys, KB);
    }
    #[test]
    fn viewers_and_apply_now_with_only_gateway_leaves_no_pending() {
        let p = Pending {
            old: json!({}),
            keys: vec![RestartKey::Gateway],
        };
        assert_eq!(
            restart_plan(Some(p), true, true),
            (vec![RestartKey::Gateway], None)
        );
    }
    #[test]
    fn numeric_settings_equal() {
        assert!(json_eq(&json!({"f":60}), &json!({"f":60.0})));
        assert!(!json_eq(&json!({"f":60}), &json!({"f":61})));
        assert!(json_eq(&json!([1, {"a": 2}]), &json!([1.0, {"a": 2.0}])));
        assert!(!json_eq(&json!({"a":1}), &json!({"a":1,"b":2})));
    }
    #[test]
    fn v11_3_known_reasons_verbatim() {
        for r in ["idle", "logout", "access"] {
            assert_eq!(
                disconnect_msg(&json!(r)),
                format!("server requested client disconnect ({r}); restarting gateway")
            );
        }
    }
    #[test]
    fn v11_3_unknown_reason() {
        for v in [json!("rm -rf"), json!(null), json!(7)] {
            assert_eq!(
                disconnect_msg(&v),
                "server requested client disconnect (unspecified); restarting gateway"
            );
        }
    }
    #[test]
    fn v11_14_transport_changed() {
        assert!(transport_changed(
            &json!({"transport":"websockets"}),
            &json!({"transport":"webrtc"})
        ));
        assert!(!transport_changed(
            &json!({"transport":"webrtc"}),
            &json!({"transport":"webrtc","x":1})
        ));
        assert!(transport_changed(
            &json!({}),
            &json!({"transport":"webrtc"})
        ));
    }
}
