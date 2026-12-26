//! Settings → engine argv/env (contract §8).
use crate::platform::{EngineSpec, Platform};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const STREAM_MODE_FILE: &str = "stream-mode";
pub const OVERRIDE_FILE: &str = "stream-override.json";

/// Portal `encoder` (auto|av1|hevc|h264) moves that codec to the front of the
/// probed hardware list; an unavailable codec is ignored.
pub fn encoder_order(pref: Option<&str>, hw: &[String]) -> Vec<String> {
    let mut order: Vec<String> = hw.to_vec();
    if !order.iter().any(|e| e == "h264enc") {
        order.push("h264enc".into());
    }
    let want = match pref.map(str::to_lowercase).as_deref() {
        Some("av1") => "av1enc",
        Some("hevc") => "h265enc",
        Some("h264") => "h264enc",
        _ => return order,
    };
    if let Some(i) = order.iter().position(|e| e == want) {
        let e = order.remove(i);
        order.insert(0, e);
    }
    order
}

/// NVENC encoders past H.264 for an `nvidia-smi` compute capability.
pub fn nvenc_encoders(cc: &str) -> Vec<String> {
    let mut it = cc.trim().split('.').map(|x| x.parse::<u32>());
    let (Some(Ok(maj)), Some(Ok(min))) = (it.next(), it.next()) else {
        return vec![];
    };
    match (maj, min) {
        c if c >= (8, 9) => vec!["av1enc".into(), "h265enc".into()],
        c if c >= (5, 2) => vec!["h265enc".into()],
        _ => vec![],
    }
}

/// Python `int(value)` restricted to [lo, hi]; anything else is ignored.
fn int_in(v: Option<&Value>, lo: i64, hi: i64) -> Option<i64> {
    let n = match v? {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite())?.trunc() as i64,
        Value::String(s) => s.trim().parse::<i64>().ok()?,
        Value::Bool(b) => *b as i64,
        _ => return None,
    };
    (lo..=hi).contains(&n).then_some(n)
}

/// `new_key` wins when present (even null), else the old alias.
fn pick<'a>(s: &'a Value, new_key: &str, old_key: &str) -> Option<&'a Value> {
    s.get(new_key).or_else(|| s.get(old_key))
}

/// The stream's rate when the portal names none: quality first, as the owner asked.
const DEFAULT_KBPS: i64 = 50_000;

pub fn bitrate_arg(s: &Value) -> String {
    let kbps =
        int_in(pick(s, "video_bitrate_kbps", "bitrate_kbps"), 500, 200_000).unwrap_or(DEFAULT_KBPS);
    format!("--video-bitrate={kbps},{}-{kbps}", kbps.min(1000))
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(o) => o.to_string(),
    }
}

/// TURN settings → env (secrets never touch argv). The host and secret are always
/// blanked so selkies never falls back to its public demo relay.
pub fn turn_env(turn: Option<&Value>) -> BTreeMap<String, String> {
    let mut e = BTreeMap::new();
    e.insert("SELKIES_TURN_HOST".into(), String::new());
    e.insert("SELKIES_TURN_SHARED_SECRET".into(), String::new());
    let Some(t) = turn.filter(|t| t.is_object()) else {
        return e;
    };
    let mut set = |k: &str, v: String| {
        e.insert(k.into(), v);
    };
    match t.get("provider").and_then(Value::as_str) {
        Some("cloudflare") => {
            set("SELKIES_ENABLE_CLOUDFLARE_TURN", "true".into());
            set("SELKIES_CLOUDFLARE_TURN_TOKEN_ID", text(t.get("token_id")));
            set(
                "SELKIES_CLOUDFLARE_TURN_API_TOKEN",
                text(t.get("api_token")),
            );
        }
        Some("generic") => {
            set("SELKIES_TURN_HOST", text(t.get("host")));
            let port = t
                .get("port")
                .map(|p| text(Some(p)))
                .filter(|p| !p.is_empty());
            set("SELKIES_TURN_PORT", port.unwrap_or_else(|| "3478".into()));
            let tcp = t.get("protocol").and_then(Value::as_str) == Some("tcp");
            set(
                "SELKIES_TURN_PROTOCOL",
                if tcp { "tcp" } else { "udp" }.into(),
            );
            let tls = match t.get("tls") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => false,
                Some(Value::Number(n)) => n.as_f64() != Some(0.0),
                Some(Value::String(s)) => !s.is_empty(),
                Some(_) => true,
            };
            set("SELKIES_TURN_TLS", tls.to_string());
            let secret = text(t.get("shared_secret"));
            if secret.is_empty() {
                set("SELKIES_TURN_USERNAME", text(t.get("username")));
                set("SELKIES_TURN_PASSWORD", text(t.get("password")));
            }
            set("SELKIES_TURN_SHARED_SECRET", secret);
        }
        _ => {}
    }
    e
}

/// The transport the viewer last picked (`stream-mode`), if valid.
pub fn read_stream_mode(state_dir: &Path) -> Option<String> {
    let m = std::fs::read_to_string(state_dir.join(STREAM_MODE_FILE)).ok()?;
    let m = m.trim();
    matches!(m, "webrtc" | "websockets").then(|| m.to_string())
}

/// Extra flags from `stream-override.json` (`{"args":[...]}`); any problem → none.
pub fn read_override(state_dir: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(state_dir.join(OVERRIDE_FILE)) else {
        return vec![];
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return vec![];
    };
    let Some(list) = v.get("args").and_then(Value::as_array) else {
        return vec![];
    };
    let args: Option<Vec<String>> = list.iter().map(|a| a.as_str().map(String::from)).collect();
    args.unwrap_or_default()
}

/// Engine env var naming the file-transfer folder.
pub const FILE_MANAGER_PATH: &str = "FILE_MANAGER_PATH";
/// Engine flag turning file transfers off.
pub const NO_FILE_TRANSFERS: &str = "--file-transfers=none";

pub fn build_engine_spec(
    settings: &Value,
    port: u16,
    state_dir: &Path,
    platform: &dyn Platform,
) -> EngineSpec {
    let s = settings;
    let portal = if s.get("transport").and_then(Value::as_str) == Some("webrtc") {
        "webrtc"
    } else {
        "websockets"
    };
    let transport = read_stream_mode(state_dir).unwrap_or_else(|| portal.to_string());
    let framerate = s
        .get("framerate")
        .map_or_else(|| "60".to_string(), |v| text(Some(v)));
    let pref = s.get("encoder").and_then(Value::as_str);
    let encoders = encoder_order(pref, &platform.hw_encoders());
    let mut args: Vec<String> = vec![
        format!("--port={port}"),
        "--enable-basic-auth=false".into(),
        format!("--mode={transport}"),
        format!("--framerate={framerate}"),
        format!("--encoder={}", encoders.join(",")),
        // A second screen is a Styx display beside the stream's, which privacy mode makes.
        format!(
            "--second-screen={}",
            s.get("privacy_mode")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        ),
        "--printing-enabled=false|locked".into(),
        "--microphone-enabled=false|locked".into(),
        "--webcam-enabled=false|locked".into(),
        "--gamepad-enabled=false|locked".into(),
        "--video-10bit=false|locked".into(),
        // The encoders take any size, and the display is made at the page's: a size rounded to 16
        // is one no display has, which each layout pass then waits seconds for.
        "--force-aligned-resolution=false|locked".into(),
        bitrate_arg(s),
        "--enable-sharing=false".into(),
        // Another device may watch, read-only; it has no other way in: no input, no gamepad.
        "--enable-shared=true|locked".into(),
        "--enable-collab=false|locked".into(),
        "--enable-player2=false|locked".into(),
        "--enable-player3=false|locked".into(),
        "--enable-player4=false|locked".into(),
        "--raw-pointer-motion=false".into(),
    ];
    let mut env = BTreeMap::new();
    if let Some(crf) = int_in(pick(s, "video_crf", "h264_crf"), 5, 50) {
        env.insert("SELKIES_VIDEO_CRF".to_string(), crf.to_string());
    }
    let flag = |v: Option<&Value>| (v == Some(&Value::Bool(true))).to_string();
    env.insert(
        "SELKIES_VIDEO_STREAMING_MODE".into(),
        flag(pick(s, "video_streaming_mode", "h264_streaming_mode")),
    );
    env.insert("SELKIES_RATE_CONTROL_MODE".into(), "cbr".into());
    let paint = s.get("use_paint_over_quality") != Some(&Value::Bool(false));
    env.insert("SELKIES_USE_PAINT_OVER_QUALITY".into(), paint.to_string());
    // The exact pixels of a still screen, laid over a video that carries color at half its size.
    env.insert("SELKIES_VIDEO_LOSSLESS_STILL".into(), "true".into());
    // Off unless asked: 4:4:4 costs bandwidth, and a GPU without it encodes in software.
    env.insert(
        "SELKIES_VIDEO_FULLCOLOR".into(),
        flag(s.get("video_fullcolor")),
    );
    // A still screen is repainted near lossless.
    let pcrf = int_in(pick(s, "video_paintover_crf", "h264_paintover_crf"), 5, 50).unwrap_or(8);
    env.insert("SELKIES_VIDEO_PAINTOVER_CRF".into(), pcrf.to_string());
    env.extend(turn_env(s.get("turn")));
    // With no upload folder (no one signed in) transfers are off rather than falling back to the
    // engine account's own Desktop.
    match platform.upload_dir() {
        Some(dir) => {
            env.insert(FILE_MANAGER_PATH.into(), dir.display().to_string());
        }
        None => args.push(NO_FILE_TRANSFERS.into()),
    }
    let mut spec = EngineSpec {
        program: Default::default(),
        args: std::mem::take(&mut args),
        env,
    };
    platform.decorate_engine(&mut spec);
    spec.args.extend(read_override(state_dir));
    spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakePlatform;
    use serde_json::json;

    fn hw() -> Vec<String> {
        vec!["av1enc".into(), "h265enc".into()]
    }
    fn spec(s: &Value, dir: &Path) -> EngineSpec {
        build_engine_spec(s, 9000, dir, &FakePlatform::new(None))
    }
    fn has(spec: &EngineSpec, a: &str) -> bool {
        spec.args.iter().any(|x| x == a)
    }

    #[test]
    fn transfers_use_the_files_dir_or_are_off() {
        let d = tempfile::tempdir().unwrap();
        let off = spec(&json!({}), d.path());
        assert!(has(&off, NO_FILE_TRANSFERS));
        assert!(!off.env.contains_key(FILE_MANAGER_PATH));
        let dl = d.path().join("Downloads");
        let on = build_engine_spec(
            &json!({}),
            9000,
            d.path(),
            &FakePlatform::new(Some(dl.clone())),
        );
        assert!(!has(&on, NO_FILE_TRANSFERS));
        assert_eq!(on.env[FILE_MANAGER_PATH], dl.display().to_string());
    }

    #[test]
    fn v11_4_auto() {
        assert_eq!(
            encoder_order(Some("auto"), &hw()),
            ["av1enc", "h265enc", "h264enc"]
        );
        assert_eq!(encoder_order(None, &hw()), ["av1enc", "h265enc", "h264enc"]);
    }
    #[test]
    fn h264_is_listed_once() {
        let hw = ["av1enc", "h264enc"].map(String::from);
        assert_eq!(encoder_order(None, &hw), ["av1enc", "h264enc"]);
    }
    #[test]
    fn v11_4_hevc() {
        assert_eq!(
            encoder_order(Some("hevc"), &hw()),
            ["h265enc", "av1enc", "h264enc"]
        );
    }
    #[test]
    fn v11_4_h264_upper() {
        assert_eq!(
            encoder_order(Some("H264"), &hw()),
            ["h264enc", "av1enc", "h265enc"]
        );
    }
    #[test]
    fn v11_4_unavailable_ignored() {
        assert_eq!(
            encoder_order(Some("av1"), &["h265enc".to_string()]),
            ["h265enc", "h264enc"]
        );
    }
    #[test]
    fn v11_4_nvenc() {
        assert_eq!(nvenc_encoders("8.9"), ["av1enc", "h265enc"]);
        assert_eq!(nvenc_encoders("12.0\n"), ["av1enc", "h265enc"]);
        assert_eq!(nvenc_encoders("8.6"), ["h265enc"]);
        assert!(nvenc_encoders("5.0").is_empty());
        assert!(nvenc_encoders("").is_empty());
    }
    #[test]
    fn v11_5_default_and_values() {
        assert_eq!(bitrate_arg(&json!({})), "--video-bitrate=50000,1000-50000");
        assert_eq!(
            bitrate_arg(&json!({"video_bitrate_kbps":20000})),
            "--video-bitrate=20000,1000-20000"
        );
        assert_eq!(
            bitrate_arg(&json!({"bitrate_kbps":12000})),
            "--video-bitrate=12000,1000-12000"
        );
        assert_eq!(
            bitrate_arg(&json!({"video_bitrate_kbps":"junk"})),
            "--video-bitrate=50000,1000-50000"
        );
    }
    #[test]
    fn v11_5_low() {
        assert_eq!(
            bitrate_arg(&json!({"video_bitrate_kbps":800})),
            "--video-bitrate=800,800-800"
        );
    }
    #[test]
    fn v11_5_zero_default() {
        assert_eq!(
            bitrate_arg(&json!({"bitrate_kbps":0})),
            "--video-bitrate=50000,1000-50000"
        );
        assert_eq!(
            bitrate_arg(&json!({"bitrate_kbps":499})),
            "--video-bitrate=50000,1000-50000"
        );
        assert_eq!(
            bitrate_arg(&json!({"bitrate_kbps":200001})),
            "--video-bitrate=50000,1000-50000"
        );
    }
    #[test]
    fn v11_6_empty() {
        for t in [None, Some(json!({}))] {
            let e = turn_env(t.as_ref());
            assert_eq!(e["SELKIES_TURN_HOST"], "");
            assert_eq!(e["SELKIES_TURN_SHARED_SECRET"], "");
            assert_eq!(e.len(), 2);
        }
    }
    #[test]
    fn v11_6_cloudflare() {
        let e = turn_env(Some(
            &json!({"provider":"cloudflare","token_id":"i","api_token":"t"}),
        ));
        assert_eq!(e["SELKIES_ENABLE_CLOUDFLARE_TURN"], "true");
        assert_eq!(e["SELKIES_CLOUDFLARE_TURN_API_TOKEN"], "t");
        assert_eq!(e["SELKIES_TURN_HOST"], "");
    }
    #[test]
    fn v11_6_generic() {
        let e = turn_env(Some(
            &json!({"provider":"generic","host":"h","port":5349,"protocol":"tcp",
            "tls":true,"username":"u","password":"p"}),
        ));
        assert_eq!(e["SELKIES_TURN_HOST"], "h");
        assert_eq!(e["SELKIES_TURN_PORT"], "5349");
        assert_eq!(e["SELKIES_TURN_PROTOCOL"], "tcp");
        assert_eq!(e["SELKIES_TURN_TLS"], "true");
        assert_eq!(e["SELKIES_TURN_USERNAME"], "u");
        assert_eq!(e["SELKIES_TURN_PASSWORD"], "p");
        let e2 = turn_env(Some(
            &json!({"provider":"generic","host":"h","shared_secret":"s"}),
        ));
        assert_eq!(e2["SELKIES_TURN_PORT"], "3478");
        assert_eq!(e2["SELKIES_TURN_PROTOCOL"], "udp");
        assert_eq!(e2["SELKIES_TURN_TLS"], "false");
        assert!(!e2.contains_key("SELKIES_TURN_USERNAME"));
    }
    #[test]
    fn v11_14_builder_file_overrides_portal() {
        let d = tempfile::tempdir().unwrap();
        let s = json!({"transport":"websockets"});
        assert!(has(&spec(&s, d.path()), "--mode=websockets"));
        std::fs::write(d.path().join("stream-mode"), "webrtc\n").unwrap();
        assert!(has(&spec(&s, d.path()), "--mode=webrtc"));
        std::fs::write(d.path().join("stream-mode"), "junk").unwrap();
        assert!(has(&spec(&s, d.path()), "--mode=websockets"));
        assert_eq!(read_stream_mode(d.path()), None);
    }
    #[test]
    fn second_screen_follows_privacy_mode() {
        let d = tempfile::tempdir().unwrap();
        let off = json!({"privacy_mode": false});
        assert!(has(&spec(&off, d.path()), "--second-screen=false"));
    }
    #[test]
    fn spec_fixed_flags_and_env() {
        let d = tempfile::tempdir().unwrap();
        let sp = spec(&json!({}), d.path());
        for a in [
            "--port=9000",
            "--enable-basic-auth=false",
            "--framerate=60",
            "--second-screen=true",
            "--enable-sharing=false",
            "--enable-shared=true|locked",
            "--enable-collab=false|locked",
            "--enable-player2=false|locked",
            "--enable-player3=false|locked",
            "--enable-player4=false|locked",
            "--raw-pointer-motion=false",
            "--video-10bit=false|locked",
            "--force-aligned-resolution=false|locked",
            "--printing-enabled=false|locked",
            "--microphone-enabled=false|locked",
            "--webcam-enabled=false|locked",
            "--gamepad-enabled=false|locked",
        ] {
            assert!(has(&sp, a), "missing {a}");
        }
        assert_eq!(sp.env["SELKIES_RATE_CONTROL_MODE"], "cbr");
        assert_eq!(sp.env["SELKIES_VIDEO_STREAMING_MODE"], "false");
        assert_eq!(sp.env["SELKIES_USE_PAINT_OVER_QUALITY"], "true");
        assert_eq!(sp.env["SELKIES_VIDEO_LOSSLESS_STILL"], "true");
        assert_eq!(sp.env["SELKIES_VIDEO_FULLCOLOR"], "false");
        assert_eq!(sp.env["SELKIES_VIDEO_PAINTOVER_CRF"], "8");
        assert!(!sp.env.contains_key("SELKIES_VIDEO_CRF"));
        assert!(!sp.env.contains_key("SELKIES_AUDIO_ENABLED"));
        assert!(has(&sp, "--encoder=h264enc"));
    }
    #[test]
    fn spec_quality_knobs() {
        let d = tempfile::tempdir().unwrap();
        let sp = spec(
            &json!({"video_crf":25,"video_streaming_mode":true,"use_paint_over_quality":false,
            "video_fullcolor":true,"video_paintover_crf":99,"framerate":30}),
            d.path(),
        );
        assert_eq!(sp.env["SELKIES_VIDEO_CRF"], "25");
        assert_eq!(sp.env["SELKIES_VIDEO_STREAMING_MODE"], "true");
        assert_eq!(sp.env["SELKIES_USE_PAINT_OVER_QUALITY"], "false");
        assert_eq!(sp.env["SELKIES_VIDEO_FULLCOLOR"], "true");
        assert_eq!(sp.env["SELKIES_VIDEO_PAINTOVER_CRF"], "8");
        assert!(has(&sp, "--framerate=30"));
    }
    #[test]
    fn spec_override_appended_last() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("stream-override.json"),
            r#"{"args":["--framerate=30"]}"#,
        )
        .unwrap();
        assert_eq!(
            spec(&json!({}), d.path()).args.last().unwrap(),
            "--framerate=30"
        );
        std::fs::write(d.path().join("stream-override.json"), r#"{"args":[1]}"#).unwrap();
        assert!(read_override(d.path()).is_empty());
        std::fs::write(d.path().join("stream-override.json"), "garbage").unwrap();
        assert!(read_override(d.path()).is_empty());
    }
    #[test]
    fn spec_secrets_in_env_not_args() {
        let d = tempfile::tempdir().unwrap();
        let sp = spec(
            &json!({"turn":{"provider":"generic","host":"h","shared_secret":"topsecret"}}),
            d.path(),
        );
        assert_eq!(sp.env["SELKIES_TURN_SHARED_SECRET"], "topsecret");
        assert!(!sp.args.iter().any(|a| a.contains("topsecret")));
    }
}
