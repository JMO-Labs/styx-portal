#![cfg(feature = "test-util")]
mod support;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use support::engine::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
async fn proxy_strips_auth_and_accept_encoding() {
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
    assert!(v.get("accept-encoding").is_none());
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

fn files_gw_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("b.txt"), "hello").unwrap();
    std::fs::write(d.path().join("A.png"), "x").unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    std::fs::write(d.path().join("sub/in.txt"), "in").unwrap();
    d
}

#[tokio::test]
async fn files_listing_and_escape() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let b = get(&g, "/files/")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(b.starts_with("<!doctype html><meta charset='utf-8'><title>Files</title>"));
    assert!(
        b.find("sub/").unwrap() < b.find("A.png").unwrap(),
        "dirs first: {b}"
    );
    assert!(b.find("A.png").unwrap() < b.find("b.txt").unwrap());
    assert!(!b.contains("../"));
    let r = get(&g, "/files/b.txt").send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "text/plain");
    assert_eq!(r.text().await.unwrap(), "hello");
    let sub = get(&g, "/files/sub/")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(sub.contains("<a href=\"../\">"));
    assert_eq!(get(&g, "/files/nope").send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn files_denied_by_platform_acl_is_404() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    assert_eq!(get(&g, "/files/b.txt").send().await.unwrap().status(), 200);
    g.platform.deny_files(true);
    for p in ["/files/b.txt", "/files/", "/files/sub/in.txt"] {
        assert_eq!(get(&g, p).send().await.unwrap().status(), 404, "{p}");
    }
}

#[tokio::test]
async fn files_root_without_slash_redirects() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let r = get(&g, "/files").send().await.unwrap();
    assert_eq!(
        (
            r.status().as_u16(),
            r.headers()["location"].to_str().unwrap()
        ),
        (301, "files/")
    );
}

#[tokio::test]
async fn files_subdir_without_slash_redirects() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let r = get(&g, "/files/sub").send().await.unwrap();
    assert_eq!(
        (
            r.status().as_u16(),
            r.headers()["location"].to_str().unwrap()
        ),
        (301, "sub/")
    );
}

#[tokio::test]
async fn files_none_is_404() {
    let (_e, g) = gw().await;
    assert_eq!(get(&g, "/files/").send().await.unwrap().status(), 404);
    assert_eq!(get(&g, "/files").send().await.unwrap().status(), 404);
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

async fn raw_get(g: &Gw, target: &str) -> String {
    use base64::Engine;
    let auth = base64::engine::general_purpose::STANDARD.encode("styx:pw");
    let mut s = tokio::net::TcpStream::connect(g.addr()).await.unwrap();
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: a\r\nAuthorization: Basic {auth}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn files_hostile_paths_are_404() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    for p in [
        "/files/%2e%2e/x",
        "/files/..%2fx",
        "/files/../x",
        "/files/%5c%5chost%5cshare%5cx",
        "/files//host/share/x",
        "/files/C:%5cWindows%5cwin.ini",
        "/files/a%00b",
    ] {
        let out = raw_get(&g, p).await;
        assert!(out.starts_with("HTTP/1.1 404"), "{p}: {out}");
    }
    let out = raw_get(&g, "/files/sub/in.txt").await;
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
}

#[cfg(unix)]
#[tokio::test]
async fn files_symlink_escape_is_403() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("s"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path().join("s"), fd.path().join("link")).unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    assert_eq!(get(&g, "/files/link").send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn files_active_content_is_attachment_and_all_hardened() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    std::fs::write(fd.path().join("x.html"), "<script>1</script>").unwrap();
    std::fs::write(fd.path().join("y.svg"), "<svg/>").unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let r = get(&g, "/files/x.html").send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    assert_eq!(r.headers()["content-disposition"], "attachment");
    let r = get(&g, "/files/y.svg").send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    let r = get(&g, "/files/A.png").send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "image/png");
    for p in [
        "/files/A.png",
        "/files/x.html",
        "/files/",
        "/files",
        "/files/sub",
        "/files/nope",
    ] {
        let r = get(&g, p).send().await.unwrap();
        assert_eq!(r.headers()["x-content-type-options"], "nosniff", "{p}");
        assert_eq!(r.headers()["content-security-policy"], "sandbox", "{p}");
    }
}
