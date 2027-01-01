#![cfg(feature = "test-util")]
mod support;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;
use support::engine::*;

const SIG: &str = "/api/webrtc/signaling/";
const MS: fn(u64) -> Duration = Duration::from_millis;

async fn gw_with(
    tweak: impl FnOnce(&mut styx_core::gateway::config::GatewayConfig),
) -> (FakeEngine, Gw) {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |c| {
        c.transport = styx_core::gateway::config::Transport::WebRtc;
        tweak(c);
    })
    .await;
    (e, g)
}

async fn sig(g: &Gw, sid: &str) -> Ws {
    ws_connect_at(g, SIG, &format!("styx_vid={sid}"), None)
        .await
        .unwrap()
}

async fn beacon(g: &Gw, body: serde_json::Value) -> u16 {
    client()
        .post(g.url("/styx/activity"))
        .basic_auth(USER, Some(PASS))
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

fn kill(g: &Gw) -> String {
    std::fs::read_to_string(g.dir.path().join("gw_state.json.kill")).unwrap_or_default()
}

#[tokio::test]
async fn v11_9_webrtc_idle_4001_and_kill() {
    let (_e, g) = gw_with(|c| {
        c.idle_enabled = true;
        c.idle_timeout_s = 1;
    })
    .await;
    let mut a = sig(&g, "S1").await;
    assert_eq!(expect_close(&mut a, MS(3000)).await.0, 4001);
    assert_eq!(kill(&g), "idle");
    drop(a);
    let mut r = sig(&g, "S1").await;
    assert_eq!(expect_close(&mut r, MS(2000)).await.0, 4001);
}

#[tokio::test]
async fn v11_9_webrtc_max_session() {
    let (_e, g) = gw_with(|c| c.max_session_s = 2).await;
    let t0 = std::time::Instant::now();
    let mut a = sig(&g, "S2").await;
    assert_eq!(
        expect_close(&mut a, MS(4000)).await,
        (4001, "max-session".into())
    );
    assert!(t0.elapsed() >= MS(1900), "{:?}", t0.elapsed());
    assert_eq!(kill(&g), "max-session");
}

#[tokio::test]
async fn v11_9_webrtc_paused_409() {
    let (e, g) = gw_with(|c| c.webrtc_off = true).await;
    let err = ws_connect_at(&g, SIG, "styx_vid=S", None)
        .await
        .unwrap_err();
    match err {
        tokio_tungstenite::tungstenite::Error::Http(r) => {
            assert_eq!(r.status(), 409);
            assert_eq!(
                r.body()
                    .as_deref()
                    .map(|b| String::from_utf8_lossy(b).to_string()),
                Some("WebRTC is paused (TURN budget reached)".into())
            );
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(e.state.signaling_connects.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn v11_13_beacons_credit() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = sig(&g, "B1").await;
    send_echo(&mut a, "hi").await;
    for (r, total) in [(96, 96), (246, 246), (246, 246), (198, 246), (300, 300)] {
        assert_eq!(beacon(&g, json!({"sid":"B1","relay_bytes":r})).await, 204);
        assert_eq!(g.state()["turn_bytes_total"], total, "after {r}");
    }
    beacon(&g, json!({"sid":"nope","relay_bytes":9999})).await;
    beacon(&g, json!({"sid":"B1","relay_bytes":-5})).await;
    beacon(&g, json!({"sid":"B1","relay_bytes":"x"})).await;
    beacon(&g, json!({"sid":"B1","relay_bytes":true})).await;
    assert_eq!(g.state()["turn_bytes_total"], 300);
    assert_eq!(g.state()["transport"], "webrtc");
}

#[tokio::test]
async fn beacon_keeps_session_alive() {
    let (_e, g) = gw_with(|c| {
        c.idle_enabled = true;
        c.idle_timeout_s = 1;
    })
    .await;
    let mut a = sig(&g, "K1").await;
    for _ in 0..7 {
        assert_eq!(beacon(&g, json!({"sid":"K1"})).await, 204);
        tokio::time::sleep(MS(300)).await;
    }
    send_echo(&mut a, "still here").await;
    assert_eq!(kill(&g), "");
}

#[tokio::test]
async fn non_upgrade_426() {
    let (_e, g) = gw_with(|_| {}).await;
    let r = client()
        .get(g.url(SIG))
        .basic_auth(USER, Some(PASS))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 426);
}

#[tokio::test]
async fn refit_bad_size_400() {
    let (_e, g) = gw_with(|_| {}).await;
    let post = |b: serde_json::Value, origin: Option<&str>| {
        let mut r = client()
            .post(g.url("/styx/refit"))
            .basic_auth(USER, Some(PASS))
            .json(&b);
        if let Some(o) = origin {
            r = r.header("origin", o);
        }
        async move { r.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(
        post(json!({"sid":"x","w":1280,"h":720,"dpr":2}), None).await,
        204
    );
    assert_eq!(post(json!({"sid":"x","w":0,"h":720}), None).await, 400);
    assert_eq!(post(json!({"sid":"x","w":30000,"h":720}), None).await, 400);
    assert_eq!(post(json!({"sid":"x"}), None).await, 400);
    assert_eq!(
        post(json!({"w":1,"h":1}), Some("https://evil.example")).await,
        403
    );
}

#[tokio::test]
async fn busy_signaling_4003_and_counts() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = sig(&g, "A").await;
    send_echo(&mut a, "hi").await;
    assert_eq!(beacon(&g, json!({"sid":"A"})).await, 204);
    assert_eq!(g.state()["active_connections"], 1);
    let mut b = sig(&g, "B").await;
    assert_eq!(
        expect_close(&mut b, MS(2000)).await,
        (4003, "busy:another device".into())
    );
    assert_eq!(g.platform.stream_events(), vec![true]);
}

#[tokio::test]
async fn sub_signaling_follows_owner() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut n = ws_connect_at(&g, SIG, "styx_sub=ghost", None)
        .await
        .unwrap();
    assert_eq!(
        expect_close(&mut n, MS(2000)).await,
        (4003, "no owner session".into())
    );
    let o = sig(&g, "O").await;
    let mut s = ws_connect_at(&g, SIG, "styx_sub=O&styx_vid=sub1", None)
        .await
        .unwrap();
    send_echo(&mut s, "x").await;
    drop(o);
    assert_eq!(
        expect_close(&mut s, MS(3000)).await,
        (4003, "owner closed".into())
    );
}

#[tokio::test]
async fn signaling_takeover_and_viewer_exempt() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect_at(&g, SIG, "styx_vid=A&styx_dev=Phone", None)
        .await
        .unwrap();
    send_echo(&mut a, "hi").await;
    assert_eq!(beacon(&g, json!({"sid":"A"})).await, 204);
    let mut v = ws_connect_at(&g, SIG, "styx_vid=V&role=viewer", None)
        .await
        .unwrap();
    send_echo(&mut v, "watch").await; // viewer is not refused as busy
    let mut b = ws_connect_at(&g, SIG, "styx_vid=B&styx_dev=Mac&styx_takeover=1", None)
        .await
        .unwrap();
    send_echo(&mut b, "go").await;
    assert_eq!(
        expect_close(&mut a, MS(2000)).await,
        (4004, "moved:Mac".into())
    );
    send_echo(&mut v, "still here").await;
    // The engine keeps one watcher: the newest, and the older is told rather than left to fight.
    let mut w = ws_connect_at(&g, SIG, "styx_vid=W&styx_dev=iPad&role=viewer", None)
        .await
        .unwrap();
    assert_eq!(
        expect_close(&mut v, MS(2000)).await,
        (4004, "moved:iPad".into())
    );
    send_echo(&mut w, "watch").await;
    send_echo(&mut b, "undisturbed").await;
    assert_eq!(g.platform.stream_events(), vec![true]);
}

/// While the platform's screens switch, a page gets the engine's offer and nothing it sends after
/// that passes, its answer before all: media and input start with it.
#[tokio::test]
async fn an_offer_passes_before_the_screens_are_ready_and_an_answer_does_not() {
    let (_e, g) = gw_with(|_| {}).await;
    g.platform.start_takes(600);
    let began = std::time::Instant::now();
    let mut a = sig(&g, "S1").await;
    for m in ["HELLO client {}", "SESSION server"] {
        send(&mut a, m).await;
        assert_eq!(recv_text(&mut a).await, m);
    }
    assert!(began.elapsed() < MS(500), "{:?}", began.elapsed());
    for m in [r#"{"sdp":{"type":"answer"}}"#, r#"{"ice":{}}"#] {
        send(&mut a, m).await;
        assert_eq!(recv_text(&mut a).await, m, "in the order sent");
        assert!(began.elapsed() >= MS(600), "{:?}", began.elapsed());
    }
}

/// The platform hears that a stream began before it hears that it ended.
#[tokio::test]
async fn a_page_that_leaves_while_the_screens_switch_ends_after_the_start() {
    let (_e, g) = gw_with(|_| {}).await;
    g.platform.start_takes(300);
    drop(sig(&g, "S1").await);
    wait_for("both events", || g.platform.stream_events().len() == 2).await;
    assert_eq!(g.platform.stream_events(), [true, false]);
}
