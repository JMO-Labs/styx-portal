#![cfg(feature = "test-util")]
//! The gateway's own file routes: `/files`, and the dashboard's file manager where uploads are
//! staged apart from the files dir.
mod support;
use serde_json::{Value, json};
use support::engine::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn get(gw: &Gw, path: &str) -> reqwest::RequestBuilder {
    client().get(gw.url(path)).basic_auth(USER, Some(PASS))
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
async fn a_large_file_arrives_whole() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let data: Vec<u8> = (0..3_000_001u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(fd.path().join("big.bin"), &data).unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let r = get(&g, "/files/big.bin").send().await.unwrap();
    assert_eq!(r.headers()["content-length"], "3000001");
    assert!(r.bytes().await.unwrap() == data);
    let head = client()
        .head(g.url("/files/big.bin"))
        .basic_auth(USER, Some(PASS))
        .send()
        .await
        .unwrap();
    assert_eq!(head.headers()["content-length"], "3000001");
}

/// A sparse file no memory could hold: it is sent as it is read.
#[cfg(unix)]
#[tokio::test]
async fn a_download_is_not_read_into_memory_first() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let huge = std::fs::File::create(fd.path().join("huge.bin")).unwrap();
    huge.set_len(1 << 40).unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    let mut r = get(&g, "/files/huge.bin").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(!r.chunk().await.unwrap().unwrap().is_empty());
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
    let e = fake_engine().await;
    let g = start_gw(e.addr.port(), None, |_| {}).await;
    assert_eq!(get(&g, "/files/").send().await.unwrap().status(), 404);
    assert_eq!(get(&g, "/files").send().await.unwrap().status(), 404);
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

#[tokio::test]
async fn staged_uploads_make_the_gateway_answer_the_dashboard_file_manager() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let staging = tempfile::tempdir().unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    // Uploads land in the files dir: the engine's own file manager is proxied.
    let r = get(&g, "/api/file-manager/browse").send().await.unwrap();
    assert_eq!(
        r.status(),
        404,
        "proxied to the fake engine, which has no such route"
    );

    g.platform.stage_uploads(staging.path().to_path_buf());
    let root: Value = get(&g, "/api/file-manager/browse")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(root["status"], "ok");
    let names: Vec<&str> = root["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["sub", "A.png", "b.txt"],
        "folders first, then by name"
    );
    assert_eq!(root["entries"][0]["is_dir"], true);
    assert_eq!(root["entries"][0]["size"], Value::Null);
    assert_eq!(root["entries"][2]["size"], 5);
    assert!(root["entries"][2]["mtime"].as_str().unwrap().ends_with('Z'));

    let sub: Value = get(&g, "/api/file-manager/browse?path=sub")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sub["entries"][0]["path"], "sub/in.txt");
    let r = get(&g, "/api/files/sub/in.txt").send().await.unwrap();
    assert_eq!(r.text().await.unwrap(), "in");

    for bad in [
        "?path=..",
        "?path=%2e%2e",
        "?path=sub%2f..%2f..",
        "?path=nope",
    ] {
        let r = get(&g, &format!("/api/file-manager/browse{bad}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{bad}");
    }
    assert_eq!(
        get(&g, "/api/files/..%2fx").send().await.unwrap().status(),
        404
    );
    let r = client()
        .post(g.url("/api/file-manager/mkdir"))
        .basic_auth(USER, Some(PASS))
        .json(&json!({"path": "new"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    assert!(!fd.path().join("new").exists());

    g.platform.deny_files(true);
    assert_eq!(
        get(&g, "/api/file-manager/browse")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        get(&g, "/api/files/b.txt").send().await.unwrap().status(),
        404
    );
}

#[tokio::test]
async fn the_listing_waits_for_an_upload_still_being_moved() {
    let e = fake_engine().await;
    let fd = files_gw_dir();
    let staging = tempfile::tempdir().unwrap();
    let g = start_gw(e.addr.port(), Some(fd.path().to_path_buf()), |_| {}).await;
    g.platform.stage_uploads(staging.path().to_path_buf());
    g.platform.set_uploads_pending(true);
    let p = g.platform.clone();
    let dir = fd.path().to_path_buf();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        std::fs::write(dir.join("moved.txt"), "m").unwrap();
        p.set_uploads_pending(false);
    });
    let t = std::time::Instant::now();
    let r: Value = get(&g, "/api/file-manager/browse")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(t.elapsed() >= std::time::Duration::from_millis(300));
    assert!(
        r["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "moved.txt")
    );

    // A move that never finishes delays the listing by at most about two seconds.
    g.platform.set_uploads_pending(true);
    let t = std::time::Instant::now();
    let r = get(&g, "/api/file-manager/browse").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(t.elapsed() < std::time::Duration::from_secs(4));
}
