//! Injection of the shared JS shims into the engine's index page (contract §6).
use super::config::GatewayConfig;

macro_rules! shim {
    ($n:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../agent/shim_",
            $n,
            ".js"
        ))
    };
}

/// At the top of the head, before the first file it could lose.
pub const LOADRETRY: &str = shim!("loadretry");
/// First of the rest: the other shims read the density it steadies.
pub const HIDDEN: &str = shim!("hidden");
pub const TITLE: &str = shim!("title");
pub const FAVICON: &str = shim!("favicon");
pub const IDLE: &str = shim!("idle");
pub const WEBRTC: &str = shim!("webrtc");
pub const GAMEMODE: &str = shim!("gamemode");
pub const CODECPREF: &str = shim!("codecpref");
pub const CODEC_AUTO: &str = shim!("codec_auto");
pub const TOUCH_SCROLL: &str = shim!("touch_scroll");
pub const REFIT: &str = shim!("refit");
pub const THUMB: &str = shim!("thumb");
/// Plain JS (no `<script>` tag, so `node --check` works); wrapped on injection.
pub const TAKEOVER: &str = shim!("takeover");

/// Visible-during-connect grace of the title shim (ms).
pub const VIS_GRACE_MS: u32 = 12000;

/// JSON string literal safe inside an inline `<script>`.
fn js_str(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('<', "\\u003c")
}

/// Before the first `</head>`; without one, `prepend` shims go in front of the document
/// and the others are dropped.
fn put(html: &mut String, script: &str, prepend: bool) {
    if let Some(i) = html.find("</head>") {
        html.insert_str(i, script);
    } else if prepend {
        html.insert_str(0, script);
    }
}

pub fn inject(html: &str, cfg: &GatewayConfig, icon_etag: Option<&str>) -> String {
    let mut h = html.replacen("<head>", &format!("<head>{LOADRETRY}"), 1);
    put(&mut h, HIDDEN, true);
    put(
        &mut h,
        &TITLE
            .replace("__STYX_TITLE__", &js_str(&cfg.hostname))
            .replace("__STYX_VIS_GRACE_MS__", &VIS_GRACE_MS.to_string()),
        true,
    );
    if let Some(etag) = icon_etag {
        let href = js_str(&format!("styx-favicon?v={etag}"));
        put(&mut h, &FAVICON.replace("__STYX_ICON_HREF__", &href), true);
    }
    if cfg.idle_active() {
        let t = cfg.idle_timeout_s;
        let lead = cfg.idle_warn_s.min(t / 2).max(1);
        put(
            &mut h,
            &IDLE
                .replace("__STYX_IDLE_T__", &t.to_string())
                .replace("__STYX_IDLE_LEAD__", &lead.to_string()),
            true,
        );
    }
    // The rest need a <head>; the vid tagger (refit) is always on, there is no seat dir.
    let takeover = format!("<script id=\"styx-takeover\">{TAKEOVER}</script>");
    for s in [
        takeover.as_str(),
        WEBRTC,
        GAMEMODE,
        CODECPREF,
        CODEC_AUTO,
        TOUCH_SCROLL,
        REFIT,
        THUMB,
    ] {
        put(&mut h, s, false);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use serde_json::json;

    fn cfg(ss: serde_json::Value, host: &str) -> GatewayConfig {
        let c: Config = serde_json::from_value(json!({"server":"https://p","agent_token":"t",
            "install_dir":"/s","stream_settings":ss}))
        .unwrap();
        GatewayConfig::from_settings(&c, 1, host)
    }

    #[test]
    fn no_head_prepends_first_three_only() {
        let c = cfg(
            json!({"idle_timeout_s":900,"idle_timeout_enabled":true}),
            "h",
        );
        let out = inject("<body>x</body>", &c, Some("e"));
        assert!(out.ends_with("<body>x</body>"));
        assert!(out.contains("styx-favicon?v=e") && out.contains("styx-rc"));
        assert!(
            !out.contains("styx-refit")
                && !out.contains("styx-webrtc")
                && !out.contains("styx-takeover")
        );
    }
    #[test]
    fn order_with_head() {
        let c = cfg(json!({}), "h");
        let out = inject("<head></head>", &c, None);
        let pos = |n: &str| out.find(n).unwrap();
        assert!(out.starts_with("<head><script id=\"styx-loadretry\">"));
        assert!(pos("styx-takeover") < pos("styx-webrtc"));
        assert!(pos("styx-webrtc") < pos("styx-gamemode"));
        assert!(pos("styx-gamemode") < pos("styx-codecpref"));
        assert!(pos("styx-codecpref") < pos("styx-codec-auto"));
        assert!(pos("styx-codec-auto") < pos("styx-refit"));
        assert!(pos("styx-refit") < pos("styx-thumb"));
        assert!(out.ends_with("</head>"));
    }
    #[test]
    fn idle_lead_clamped() {
        let c = cfg(
            json!({"idle_timeout_s":100,"idle_warn_lead_s":90,"idle_timeout_enabled":true}),
            "h",
        );
        assert!(inject("<head></head>", &c, None).contains("LEAD=50"));
    }
}
