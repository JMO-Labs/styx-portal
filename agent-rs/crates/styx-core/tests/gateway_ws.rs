#![cfg(feature = "test-util")]
mod support;
use std::time::Duration;
use support::engine::*;

const MS: fn(u64) -> Duration = Duration::from_millis;

async fn gw_with(
    tweak: impl FnOnce(&mut styx_core::gateway::config::GatewayConfig),
) -> (FakeEngine, Gw) {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |c| {
        c.timing.connect_quiet = Duration::ZERO;
        tweak(c);
    })
    .await;
    (e, g)
}

#[tokio::test]
async fn v11_9_busy_refused_4003() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=A").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    let mut b = ws_connect(&g, "styx_vid=B").await;
    assert_eq!(
        expect_close(&mut b, MS(2000)).await,
        (4003, "busy:another device".into())
    );
    send_echo(&mut a, "kd,65").await;
}

#[tokio::test]
async fn v11_9_viewer_role_and_same_vid_ok() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=A").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    let mut v = ws_connect(&g, "styx_vid=V&role=viewer").await;
    send_echo(&mut v, "hello").await;
    let mut a2 = ws_connect(&g, "styx_vid=A").await;
    send_echo(&mut a2, "kd,1").await;
    send_echo(&mut a, "kd,2").await;
}

#[tokio::test]
async fn same_vid_reconnect_not_busy() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=T").await;
    send_echo(&mut a, "kd,65").await;
    let mut a2 = ws_connect(&g, "styx_vid=T").await;
    send_echo(&mut a2, "kd,66").await;
}

#[tokio::test]
async fn v11_9_hold_expires() {
    let (_e, g) = gw_with(|c| c.timing.busy_hold = MS(200)).await;
    let mut a = ws_connect(&g, "styx_vid=A").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    tokio::time::sleep(MS(300)).await;
    let mut b = ws_connect(&g, "styx_vid=B").await;
    send_echo(&mut b, "kd,1").await;
}

#[tokio::test]
async fn v11_9_idle_per_tab() {
    let (_e, g) = gw_with(|c| {
        c.idle_enabled = true;
        c.idle_timeout_s = 1;
    })
    .await;
    let mut a = ws_connect(&g, "styx_vid=A&role=viewer").await;
    let mut b = ws_connect(&g, "styx_vid=B&role=viewer").await;
    for _ in 0..8 {
        send_echo(&mut b, "kd,65").await;
        tokio::time::sleep(MS(200)).await;
    }
    assert_eq!(
        expect_close(&mut a, MS(2000)).await,
        (4001, "idle timeout".into())
    );
    send_echo(&mut b, "kd,65").await;
}

#[tokio::test]
async fn v11_9_connect_quiet() {
    let (_e, g) = gw_with(|c| {
        c.timing.connect_quiet = MS(500);
        c.timing.busy_hold = MS(900);
    })
    .await;
    let mut a = ws_connect(&g, "styx_vid=A").await;
    tokio::time::sleep(MS(600)).await;
    send_echo(&mut a, "kd,65").await; // counts: after the quiet window
    drop(a);
    tokio::time::sleep(MS(1000)).await; // hold expires
    let mut a = ws_connect(&g, "styx_vid=A").await;
    send_echo(&mut a, "r,1920x1080").await; // connect burst: does not renew
    let mut b = ws_connect(&g, "styx_vid=B").await;
    send_echo(&mut b, "kd,1").await;
}

#[tokio::test]
async fn v11_9_sub_without_owner_4003() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut s = ws_connect(&g, "styx_sub=unknown").await;
    assert_eq!(
        expect_close(&mut s, MS(2000)).await,
        (4003, "no owner session".into())
    );
}

#[tokio::test]
async fn sub_closed_when_owner_leaves() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut o = ws_connect(&g, "styx_vid=O").await;
    send_echo(&mut o, "hi").await;
    let mut s = ws_connect(&g, "styx_sub=O&x=1").await;
    send_echo(&mut s, "kd,1").await;
    drop(o);
    assert_eq!(
        expect_close(&mut s, MS(3000)).await,
        (4003, "owner closed".into())
    );
    assert_eq!(g.state()["active_connections"], 0);
}

#[tokio::test]
async fn ws_max_session_closes_4001() {
    let (_e, g) = gw_with(|c| c.max_session_s = 1).await;
    let t0 = std::time::Instant::now();
    let mut a = ws_connect(&g, "styx_vid=M").await;
    assert_eq!(
        expect_close(&mut a, MS(3000)).await,
        (4001, "max-session".into())
    );
    assert!(t0.elapsed() >= MS(900), "{:?}", t0.elapsed());
    drop(a);
    let mut r = ws_connect(&g, "styx_vid=M").await;
    assert_eq!(
        expect_close(&mut r, MS(2000)).await,
        (4001, "session ended".into())
    );
}

#[tokio::test]
async fn starvation_state() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=S").await;
    send_echo(&mut a, "hello").await;
    assert_eq!(g.state()["stream_starving"], true);
    send_echo(&mut a, "bin:0").await; // video frame
    wait_for("frame seen", || g.state()["stream_starving"] == false).await;
    drop(a);
    wait_for("closed", || g.state()["active_connections"] == 0).await;
    let mut a = ws_connect(&g, "styx_vid=S").await;
    send_echo(&mut a, "bin:1").await; // audio only
    tokio::time::sleep(MS(150)).await;
    assert_eq!(g.state()["stream_starving"], true);
    assert_eq!(g.state()["active_connections"], 1);
}

#[tokio::test]
async fn a_still_screen_is_asked_for_a_frame_not_left_starving() {
    let (_e, g) = gw_with(|c| {
        c.timing.stall_rearm = MS(50);
        c.timing.starve_probe = MS(1500);
    })
    .await;
    let mut a = ws_connect(&g, "styx_vid=Q").await;
    send_echo(&mut a, "bin:0").await; // video frame
    wait_for("frame seen", || g.state()["stream_starving"] == false).await;
    tokio::time::sleep(MS(100)).await;
    // Input after a quiet spell that changes nothing on the screen: no frame follows it.
    send_echo(&mut a, "kd,65").await;
    wait_for("waiting", || g.state()["stream_starving"] == true).await;
    wait_for("asked and answered", || {
        g.state()["stream_starving"] == false
    })
    .await;
}

#[tokio::test]
async fn styx_params_not_forwarded() {
    let (e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "a=1&styx_vid=x").await;
    send_echo(&mut a, "hi").await;
    assert_eq!(*e.state.ws_queries.lock().unwrap(), vec!["a=1".to_string()]);
}

#[tokio::test]
async fn stream_active_transitions() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=x").await;
    send_echo(&mut a, "hi").await;
    assert_eq!(g.platform.stream_events(), vec![true]);
    drop(a);
    wait_for("false event", || {
        g.platform.stream_events() == vec![true, false]
    })
    .await;
}

/// A page that closes says so; a connection that is lost does not.
#[tokio::test]
async fn a_closed_page_is_told_from_a_lost_one() {
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};
    let (_e, g) = gw_with(|_| {}).await;
    for (code, closed) in [
        (None, 0),
        (Some(CloseCode::Normal), 0),
        (Some(CloseCode::Away), 1),
    ] {
        let mut a = ws_connect(&g, "styx_vid=x").await;
        send_echo(&mut a, "hi").await;
        if let Some(code) = code {
            let reason = "".into();
            a.close(Some(CloseFrame { code, reason })).await.unwrap();
        }
        drop(a);
        wait_for("the end", || {
            g.platform.stream_events().last() == Some(&false)
        })
        .await;
        assert_eq!(g.platform.closed_events(), closed, "{code:?}");
    }
}

/// The engine's greeting passes while the platform still readies its screens; a picture, and the
/// page's own messages, which start the capture, do not, whichever socket they are on.
#[tokio::test]
async fn only_the_greeting_passes_before_the_screens_are_ready() {
    use futures_util::StreamExt;
    let (_e, g) = gw_with(|_| {}).await;
    g.platform.start_takes(800);
    let mut a = ws_connect(&g, "styx_vid=x&greet=1").await;
    send(&mut a, "SETTINGS").await;
    assert_eq!(recv_text(&mut a).await, "MODE");
    assert!(g.platform.stream_events().is_empty(), "greeted at once");
    let mut b = ws_connect(&g, "styx_vid=x").await;
    send(&mut b, "SETTINGS").await;
    for s in [&mut a, &mut b] {
        let early = tokio::time::timeout(MS(150), s.next()).await;
        assert!(early.is_err(), "passed before the screens: {early:?}");
    }
    let next = a.next().await.unwrap().unwrap();
    assert!(next.is_binary(), "the picture held back: {next:?}");
    assert_eq!(g.platform.stream_events(), vec![true]);
    assert_eq!(recv_text(&mut a).await, "SETTINGS");
    assert_eq!(recv_text(&mut b).await, "SETTINGS");
}

#[tokio::test]
async fn a_page_that_leaves_early_ends_the_stream_after_its_start() {
    let (_e, g) = gw_with(|_| {}).await;
    g.platform.start_takes(400);
    let mut a = ws_connect(&g, "styx_vid=x").await;
    a.close(None).await.unwrap();
    drop(a);
    wait_for("start, then end", || {
        g.platform.stream_events() == vec![true, false]
    })
    .await;
}

#[tokio::test]
async fn cross_origin_403() {
    let (_e, g) = gw_with(|_| {}).await;
    let err = ws_connect_at(&g, "/api/websockets", "", Some("https://evil.example"))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        tokio_tungstenite::tungstenite::Error::Http(r) if r.status() == 403
    ));
}

#[tokio::test]
async fn upstream_down_is_502() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let g = start_gw(port, None, |_| {}).await;
    let err = ws_connect_at(&g, "/api/websockets", "", None)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        tokio_tungstenite::tungstenite::Error::Http(r) if r.status() == 502
    ));
}

#[tokio::test]
async fn a_hold_cuts_live_streams_and_refuses_new_ones() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=H").await;
    send_echo(&mut a, "kd,1").await;
    g.platform.hold_with(Some("taken over at the workstation"));
    assert_eq!(
        expect_close(&mut a, MS(2500)).await,
        (4001, "taken over at the workstation".into())
    );
    let mut b = ws_connect(&g, "styx_vid=J").await;
    assert_eq!(
        expect_close(&mut b, MS(2000)).await,
        (4001, "taken over at the workstation".into())
    );
    g.platform.hold_with(None);
    let mut c = ws_connect(&g, "styx_vid=H").await;
    send_echo(&mut c, "kd,1").await;
}

#[tokio::test]
async fn takeover_skips_busy_and_moves_old_device() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=A&styx_dev=Phone").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    let mut b = ws_connect(&g, "styx_vid=B&styx_dev=Desk%20Top&styx_takeover=1").await;
    send_echo(&mut b, "kd,1").await;
    assert_eq!(
        expect_close(&mut a, MS(2000)).await,
        (4004, "moved:Desk Top".into())
    );
    assert_eq!(
        g.platform.stream_events(),
        vec![true],
        "privacy never toggled"
    );
    drop(a); // the old socket finishes closing
    wait_for("one connection", || g.state()["active_connections"] == 1).await;
    assert_eq!(
        g.platform.stream_events(),
        vec![true],
        "privacy never toggled"
    );
}

#[tokio::test]
async fn busy_reason_names_the_active_device() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=A&styx_dev=Phone").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    let mut b = ws_connect(&g, "styx_vid=B").await;
    assert_eq!(
        expect_close(&mut b, MS(2000)).await,
        (4003, "busy:Phone".into())
    );
}

#[tokio::test]
async fn takeover_never_closes_a_viewer_and_rapid_repeat_is_refused() {
    let (_e, g) = gw_with(|_| {}).await;
    let mut a = ws_connect(&g, "styx_vid=A&styx_dev=Phone").await;
    send_echo(&mut a, "m2,10,10,0,0").await;
    let mut v = ws_connect(&g, "styx_vid=V&role=viewer").await;
    send_echo(&mut v, "hello").await;
    let mut b = ws_connect(&g, "styx_vid=B&styx_dev=Mac&styx_takeover=1").await;
    send_echo(&mut b, "kd,1").await;
    assert_eq!(expect_close(&mut a, MS(2000)).await.0, 4004);
    send_echo(&mut v, "still here").await;
    let mut c = ws_connect(&g, "styx_vid=C&styx_dev=Phone&styx_takeover=1").await;
    assert_eq!(
        expect_close(&mut c, MS(2000)).await,
        (4003, "busy:Mac".into())
    );
    send_echo(&mut b, "kd,2").await;
}

#[tokio::test]
async fn a_preview_is_taken_from_the_controllers_page_alone() {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |_| {}).await;
    let kept = g.dir.path().join("thumb.jpg");
    let post = async |vid: &str, body: &[u8], origin: Option<&str>| {
        let r = client()
            .post(g.url(&format!("/styx/thumb?styx_vid={vid}")))
            .basic_auth(USER, Some(PASS))
            .header("x-styx-uid", "user-1")
            .body(body.to_vec());
        let r = match origin {
            Some(o) => r.header("origin", o),
            None => r,
        };
        r.send().await.unwrap().status().as_u16()
    };
    let jpeg = b"\xff\xd8\xffdata";
    assert_eq!(post("A", jpeg, None).await, 403, "nobody streams");
    let a = ws_connect(&g, "styx_vid=A").await;
    let _v = ws_connect(&g, "styx_vid=V&role=viewer").await;
    assert_eq!(post("V", jpeg, None).await, 403, "a watcher");
    assert_eq!(post("", jpeg, None).await, 403, "no page named");
    assert_eq!(post("A", jpeg, Some("https://evil.example")).await, 403);
    assert_eq!(post("A", b"<svg/>", None).await, 400);
    let big = [jpeg.as_slice(), &[0; 512 * 1024]].concat();
    assert_eq!(post("A", &big, None).await, 413);
    assert!(!kept.exists());
    assert_eq!(post("A", jpeg, None).await, 204);
    assert_eq!(std::fs::read(&kept).unwrap(), b"user-1\n\xff\xd8\xffdata");
    drop(a);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(post("A", jpeg, None).await, 204, "as its page closes");
    let _b = ws_connect(&g, "styx_vid=B").await;
    assert_eq!(
        post("A", jpeg, None).await,
        403,
        "somebody else controls it"
    );
}
