#![cfg(feature = "test-util")]
mod support;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use styx_core::gateway::config::Transport;
use support::engine::*;

fn get(gw: &Gw, path: &str) -> reqwest::RequestBuilder {
    client().get(gw.url(path)).basic_auth(USER, Some(PASS))
}

async fn closed_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

async fn gw() -> (FakeEngine, Gw) {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |_| {}).await;
    (e, g)
}

#[tokio::test]
async fn unauthenticated_is_401() {
    let (_e, g) = gw().await;
    let r = client().get(g.url("/")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(r.headers()["www-authenticate"], "Basic realm=\"styx\"");
    assert_eq!(r.bytes().await.unwrap().len(), 0);
}

#[tokio::test]
async fn proxy_strips_auth_and_lets_the_engine_compress() {
    let (_e, g) = gw().await;
    let v: Value = get(&g, "/echo-headers")
        .header("accept-encoding", "gzip")
        .header("cookie", "k=v")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(v.get("authorization").is_none());
    assert_eq!(v["accept-encoding"], "gzip");
    assert_eq!(v["cookie"], "k=v");
}

#[tokio::test]
async fn proxy_keeps_repeated_set_cookie() {
    let (_e, g) = gw().await;
    let r = get(&g, "/cookies").send().await.unwrap();
    assert_eq!(r.headers().get_all("set-cookie").iter().count(), 2);
}

#[tokio::test]
async fn redirect_location_made_relative() {
    let (_e, g) = gw().await;
    let r = get(&g, "/api/files/dir").send().await.unwrap();
    assert_eq!(r.status(), 301);
    assert_eq!(r.headers()["location"], "dir/");
}

#[tokio::test]
async fn upstream_down_is_502() {
    let g = start_gw(closed_port().await, None, |_| {}).await;
    let r = get(&g, "/anything").send().await.unwrap();
    assert_eq!(r.status(), 502);
    assert_eq!(r.text().await.unwrap(), "stream backend unavailable");
    assert_eq!(get(&g, "/").send().await.unwrap().status(), 502);
}

#[tokio::test]
async fn index_injects_refit_always() {
    let (_e, g) = gw().await;
    let b = get(&g, "/").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("id=\"styx-refit\"") && b.contains("id=\"styx-webrtc\""));
    assert!(!b.contains("styx-lockcursor"));
    assert!(b.contains("<body>x</body>"));
}

#[tokio::test]
async fn index_is_packed_for_a_browser_that_takes_it() {
    use std::io::Read;
    let (_e, g) = gw().await;
    let plain = get(&g, "/").send().await.unwrap();
    assert!(plain.headers().get("content-encoding").is_none());
    assert_eq!(plain.headers()["vary"], "Accept-Encoding");
    let plain = plain.text().await.unwrap();
    let r = get(&g, "/").header("accept-encoding", "gzip, br");
    let r = r.send().await.unwrap();
    assert_eq!(r.headers()["content-encoding"], "gzip");
    let packed = r.bytes().await.unwrap();
    assert!(packed.len() * 2 < plain.len());
    let mut back = String::new();
    flate2::read::GzDecoder::new(&packed[..])
        .read_to_string(&mut back)
        .unwrap();
    assert_eq!(back, plain);
}

#[tokio::test]
async fn index_title_escaped() {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |c| c.hostname = "h<x".into()).await;
    let b = get(&g, "/").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("h\\u003cx"));
    assert!(!b.contains("h<x"));
}

#[tokio::test]
async fn v11_12_idle_shim() {
    let e = fake_engine().await;
    let on = start_gw(e.addr.port(), None, |c| {
        c.idle_enabled = true;
        c.idle_timeout_s = 900;
        c.idle_warn_s = 60;
    })
    .await;
    let b = get(&on, "/").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("T=900,LEAD=60"), "{b}");
    let on = start_gw(e.addr.port(), None, |c| {
        c.idle_enabled = true;
        c.idle_timeout_s = 100;
        c.idle_warn_s = 90;
    })
    .await;
    let b = get(&on, "/").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("LEAD=50"));
    for (en, t) in [(false, 900), (true, 0)] {
        let g = start_gw(e.addr.port(), None, |c| {
            c.idle_enabled = en;
            c.idle_timeout_s = t;
        })
        .await;
        let b = get(&g, "/").send().await.unwrap().text().await.unwrap();
        assert!(!b.contains("styx-rc"));
    }
}

#[test]
fn shims_match_python_files() {
    use styx_core::gateway::index::*;
    let dir = format!("{}/../../../agent", env!("CARGO_MANIFEST_DIR"));
    for (n, s) in [
        ("title", TITLE),
        ("favicon", FAVICON),
        ("idle", IDLE),
        ("webrtc", WEBRTC),
        ("gamemode", GAMEMODE),
        ("codecpref", CODECPREF),
        ("codec_auto", CODEC_AUTO),
        ("touch_scroll", TOUCH_SCROLL),
        ("refit", REFIT),
    ] {
        assert_eq!(
            std::fs::read_to_string(format!("{dir}/shim_{n}.js")).unwrap(),
            s,
            "{n}"
        );
    }
}

#[tokio::test]
async fn favicon_route() {
    let (_e, g) = gw().await;
    assert_eq!(get(&g, "/styx-favicon").send().await.unwrap().status(), 404);
    assert!(styx_core::favicon::store(
        g.dir.path(),
        "e1",
        Ok((b"PNG".to_vec(), "image/png".into(), "e1".into()))
    ));
    let r = get(&g, "/styx-favicon").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.headers()["cache-control"], "no-cache");
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert!(
        r.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );
    let b = get(&g, "/").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("styx-favicon?v=e1"));
}

#[tokio::test]
async fn v11_14_switch_writes_mode() {
    let (e, g) = gw().await;
    let mode = g.dir.path().join("stream-mode");
    let post = |m: &str| {
        client()
            .post(g.url("/api/switch"))
            .basic_auth(USER, Some(PASS))
            .json(&json!({ "mode": m }))
            .send()
    };
    post("webrtc").await.unwrap();
    assert_eq!(std::fs::read_to_string(&mode).unwrap(), "webrtc");
    std::fs::remove_file(&mode).unwrap();
    post("bogus").await.unwrap();
    assert!(!mode.exists());
    // The page's own fallback to WebSockets is not a pick to keep.
    let auto = client()
        .post(g.url("/api/switch"))
        .basic_auth(USER, Some(PASS))
        .json(&json!({ "mode": "websockets", "auto": true }))
        .send();
    assert!(auto.await.unwrap().status().is_success());
    assert!(!mode.exists());
    e.state.switch_status.store(409, Ordering::SeqCst);
    assert_eq!(post("websockets").await.unwrap().status(), 409);
    assert!(!mode.exists());
}

#[tokio::test]
async fn gamemode_reports_the_physical_size_to_the_platform() {
    let (_e, g) = gw().await;
    let post = |body: Value| {
        client()
            .post(g.url("/styx/gamemode"))
            .basic_auth(USER, Some(PASS))
            .json(&body)
            .send()
    };
    assert_eq!(post(json!({"diag":{}})).await.unwrap().status(), 204);
    assert_eq!(
        post(json!({"active":true,"w":0,"h":982,"dpr":2}))
            .await
            .unwrap()
            .status(),
        400
    );
    let r = post(json!({"active":true,"w":1512,"h":982,"dpr":2})).await;
    assert_eq!(r.unwrap().status(), 204);
    for _ in 0..100 {
        if !g.platform.game_modes().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(g.platform.game_modes(), vec![(true, (3024, 1964))]);
}

#[tokio::test]
async fn viewport_reports_the_requested_stream_size_to_the_platform() {
    let (_e, g) = gw().await;
    let post = |body: Value| {
        client()
            .post(g.url("/styx/viewport"))
            .basic_auth(USER, Some(PASS))
            .json(&body)
            .send()
    };
    assert_eq!(post(json!({"w":0,"h":1450})).await.unwrap().status(), 400);
    // A tiny `dpr` must not smuggle a huge size past the check.
    let huge = json!({"w":4_000_000_000u64,"h":1450,"dpr":0.000001});
    assert_eq!(post(huge).await.unwrap().status(), 400);
    assert_eq!(
        post(json!({"w":2448,"h":1450})).await.unwrap().status(),
        204
    );
    for _ in 0..100 {
        if !g.platform.viewports().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(g.platform.viewports(), vec![(2448, 1450)]);
    assert!(g.platform.game_modes().is_empty());
    // A second-screen page's size goes to its own display, never the stream's.
    let second = json!({"w":1280,"h":800,"display":"display2"});
    assert_eq!(post(second).await.unwrap().status(), 204);
    assert_eq!(g.platform.viewports(), vec![(2448, 1450), (101_280, 800)]);
    // Its page closing takes its display away at once; a close says nothing of a size.
    let closed = json!({"display":"display2","closed":true});
    assert_eq!(post(closed).await.unwrap().status(), 204);
    assert_eq!(
        g.platform.viewports(),
        vec![(2448, 1450), (101_280, 800), (0, 0)]
    );
    // A page that has just loaded: its size first, then the head start for its stream.
    let opening = json!({"w":1500,"h":860,"opening":true});
    assert_eq!(post(opening).await.unwrap().status(), 204);
    assert_eq!(g.platform.viewports()[3..], [(1500, 860), (1, 1)]);
    // While someone streams, another device's page must not size their desktop by loading.
    let _a = ws_connect(&g, "styx_vid=A").await;
    let phone = json!({"w":400,"h":800,"opening":true});
    assert_eq!(post(phone).await.unwrap().status(), 204);
    assert_eq!(g.platform.viewports().len(), 5);
}

#[tokio::test]
async fn a_pages_first_picture_report_is_taken_from_its_own_origin_only() {
    let (_e, g) = gw().await;
    let post = |origin: String| {
        client()
            .post(g.url("/styx/opened"))
            .basic_auth(USER, Some(PASS))
            .header("Origin", origin)
            .json(&json!({"ms":412,"page_ms":66,"webrtc":true,"relayed":true,"ice_ms":300}))
            .send()
    };
    assert_eq!(post(g.url("")).await.unwrap().status(), 204);
    let evil = post("https://evil.example".into()).await.unwrap();
    assert_eq!(evil.status(), 403);
}

#[tokio::test]
async fn an_opening_page_gets_the_size_its_transport_will_ask_for() {
    // The viewer's pick goes before the portal's setting; the WebRTC page caps its longer side.
    for (portal, picked, want) in [
        (Transport::WebRtc, None, (4080, 2318)),
        (Transport::WebRtc, Some("websockets"), (4112, 2338)),
        (Transport::WebSockets, None, (4112, 2338)),
        (Transport::WebSockets, Some("webrtc"), (4080, 2318)),
    ] {
        let e = fake_engine().await;
        let g = start_gw(e.addr.port(), None, |c| {
            c.transport = portal;
            if let Some(mode) = picked {
                std::fs::write(c.state_path.with_file_name("stream-mode"), mode).unwrap();
            }
        })
        .await;
        let post = |body: Value| {
            client()
                .post(g.url("/styx/viewport"))
                .basic_auth(USER, Some(PASS))
                .json(&body)
                .send()
        };
        let opening = json!({"w":4112,"h":2338,"opening":true});
        assert_eq!(post(opening).await.unwrap().status(), 204);
        assert_eq!(g.platform.viewports()[0], want, "{portal:?} {picked:?}");
        // What the page itself asks for is taken as it is.
        let asked = json!({"w":4112,"h":2338});
        assert_eq!(post(asked).await.unwrap().status(), 204);
        assert_eq!(g.platform.viewports().last(), Some(&(4112, 2338)));
    }
}

#[tokio::test]
async fn asking_for_the_page_starts_the_screen_at_a_size_two_loads_had() {
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |_| {}).await;
    let get = |path: &str, headers: &[(&str, &str)]| {
        let r = client().get(g.url(path)).basic_auth(USER, Some(PASS));
        headers.iter().fold(r, |r, (k, v)| r.header(*k, *v)).send()
    };
    // What the gateway has a browser with `cookie` keep after it reports `body`.
    let post = async |cookie: &str, body: Value| {
        let r = client().post(g.url("/styx/viewport"));
        let r = r.basic_auth(USER, Some(PASS)).header("cookie", cookie);
        let r = r.json(&body).send().await.unwrap();
        let set = r.headers().get("set-cookie")?.to_str().unwrap();
        Some(set.split(';').next().unwrap().to_string())
    };
    let load = json!({"w":1500,"h":900,"opening":true});
    let once = post("", load.clone()).await.unwrap();
    let twice = post(&once, load.clone()).await.unwrap();
    assert_eq!(post(&twice, load).await.as_ref(), Some(&twice));
    let other = json!({"w":1400,"h":900,"opening":true});
    assert_eq!(post(&twice, other).await.unwrap(), "styx-size=1400x900");
    // A size taken later, full screen for one, is not what the next load has.
    assert_eq!(post(&twice, json!({"w":2560,"h":1440})).await, None);

    let before = g.platform.viewports().len();
    // `how` is what a browser says of the request: its mode, destination and site.
    let ask = async |path: &str, cookie: &str, how: &str, more: &[(&str, &str)]| {
        let names = ["sec-fetch-mode", "sec-fetch-dest", "sec-fetch-site"];
        let mut headers: Vec<_> = names.into_iter().zip(how.split(' ')).collect();
        headers.push(("cookie", cookie));
        headers.extend(more);
        assert_eq!(get(path, &headers).await.unwrap().status(), 200);
    };
    let opened = "navigate document none";
    ask("/", "", opened, &[]).await;
    ask("/", &once, opened, &[]).await;
    ask("/", "styx-size=0x900+", opened, &[]).await;
    ask("/?role=viewer", &twice, opened, &[]).await;
    let ahead = [("sec-purpose", "prefetch;prerender")];
    ask("/", &twice, opened, &ahead).await;
    for how in [
        "",
        "no-cors image same-site",
        "navigate iframe same-site",
        "navigate document cross-site",
    ] {
        ask("/", &twice, how, &[]).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(g.platform.viewports().len(), before, "nothing may start");
    let among = format!("a=b; {twice}");
    ask("/", &among, opened, &[]).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(g.platform.viewports()[before..], [(1500, 900), (1, 1)]);
}

#[tokio::test]
async fn gamemode_bad_size_400_and_origin_403() {
    let (_e, g) = gw().await;
    let post = |body: Value, origin: Option<&str>| {
        let mut r = client()
            .post(g.url("/styx/gamemode"))
            .basic_auth(USER, Some(PASS))
            .json(&body);
        if let Some(o) = origin {
            r = r.header("origin", o);
        }
        r.send()
    };
    assert_eq!(
        post(json!({"active":true,"w":1920,"h":1080}), None)
            .await
            .unwrap()
            .status(),
        204
    );
    assert_eq!(
        post(json!({"active":true,"w":99999,"h":1080}), None)
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(post(json!({"w":"x"}), None).await.unwrap().status(), 400);
    assert_eq!(
        post(json!({"diag":{"a":1}}), None).await.unwrap().status(),
        204
    );
    assert_eq!(
        post(json!({"w":1,"h":1}), Some("https://evil.example"))
            .await
            .unwrap()
            .status(),
        403
    );
}

#[tokio::test]
async fn stop_frees_port() {
    let (_e, g) = gw().await;
    let addr = g.addr();
    assert!(g.handle.alive());
    g.handle.stop().await;
    tokio::net::TcpListener::bind(addr).await.unwrap();
}

#[tokio::test]
async fn a_write_from_another_site_never_reaches_the_engine() {
    let (_e, g) = gw().await;
    let own = g.url("/");
    for (origin, want) in [("https://evil.example", 403), (own.as_str(), 200)] {
        let r = client()
            .post(g.url("/api/switch"))
            .basic_auth(USER, Some(PASS))
            .header("origin", origin)
            .json(&json!({"mode": "webrtc"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), want, "{origin}");
    }
}
