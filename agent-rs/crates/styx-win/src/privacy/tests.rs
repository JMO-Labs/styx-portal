//! Privacy-mode ordering tests.
use super::*;
use std::sync::Arc;

type Log = Arc<Mutex<Vec<&'static str>>>;

fn fixture(lock_ok: bool) -> (tempfile::TempDir, Privacy, Log) {
    let dir = tempfile::tempdir().unwrap();
    let log: Log = Arc::default();
    let (l1, l2) = (log.clone(), log.clone());
    let ops = Ops {
        lock: Box::new(move || {
            l1.lock().unwrap().push("lock");
            if lock_ok { Ok(()) } else { Err("nope".into()) }
        }),
        restore: Box::new(move || {
            l2.lock().unwrap().push("restore");
            Ok(())
        }),
        mute: Box::new(|_| Ok(0)),
        unmute: Box::new(|_| Ok(())),
    };
    let p = Privacy::with_ops(dir.path().to_path_buf(), ops);
    (dir, p, log)
}

fn mid_stream(dir: &tempfile::TempDir, p: &Privacy) {
    std::fs::write(dir.path().join(MARKER), "1").unwrap();
    std::fs::write(dir.path().join(RECORD), "{}").unwrap();
    p.state().active = true;
}

#[test]
fn end_locks_before_it_restores() {
    let (dir, p, log) = fixture(true);
    mid_stream(&dir, &p);
    p.on_stream(false);
    assert_eq!(*log.lock().unwrap(), ["lock", "restore"]);
    assert!(!dir.path().join(MARKER).exists());
    assert!(!dir.path().join(RECORD).exists());
    assert_eq!(p.status(), "ok");
}

#[test]
fn a_viewer_back_within_the_grace_keeps_the_session() {
    let (dir, p, log) = fixture(true);
    mid_stream(&dir, &p);
    let ticket = p.left();
    p.on_stream(true);
    p.end_if_still_gone(ticket);
    assert!(log.lock().unwrap().is_empty());
    assert!(p.state().active);
    let ticket = p.left();
    p.end_if_still_gone(ticket);
    assert_eq!(*log.lock().unwrap(), ["lock", "restore"]);
}

#[test]
fn failed_lock_keeps_screens_private() {
    let (dir, p, log) = fixture(false);
    mid_stream(&dir, &p);
    p.on_stream(false);
    assert_eq!(*log.lock().unwrap(), ["lock"], "restore must be skipped");
    assert!(dir.path().join(MARKER).exists());
    assert!(dir.path().join(RECORD).exists());
    assert!(p.state().active && p.state().end_pending);
    // health retries the lock (and still refuses to restore)
    assert_eq!(p.status(), "degraded");
    assert_eq!(*log.lock().unwrap(), ["lock", "lock"]);
}

#[test]
fn begin_failing_at_the_marker_still_locks_at_the_end() {
    let (dir, p, log) = fixture(true);
    // a directory where the marker file belongs makes the atomic write fail
    std::fs::create_dir(dir.path().join(MARKER)).unwrap();
    p.on_stream(true);
    assert!(p.state().active, "active is set before any step");
    assert_eq!(p.status(), "degraded");
    assert!(log.lock().unwrap().is_empty());
    p.on_stream(false);
    assert_eq!(*log.lock().unwrap(), ["lock"]);
    assert!(!p.state().active);
}

#[test]
fn a_page_that_never_streams_ends_what_it_started() {
    let (dir, p, log) = fixture(true);
    std::fs::create_dir(dir.path().join(MARKER)).unwrap(); // begins without touching a display
    let ticket = p.open_early().unwrap();
    assert!(p.state().active);
    p.end_if_still_gone(ticket);
    assert_eq!(*log.lock().unwrap(), ["lock"]);
    assert!(!p.state().active);
}

#[test]
fn a_page_slow_to_load_renews_what_its_request_started() {
    let (dir, p, log) = fixture(true);
    std::fs::create_dir(dir.path().join(MARKER)).unwrap();
    let asked = p.open_early().unwrap();
    let loaded = p.open_early().expect("waits for the stream");
    p.end_if_still_gone(asked);
    assert!(log.lock().unwrap().is_empty());
    p.end_if_still_gone(loaded);
    assert_eq!(*log.lock().unwrap(), ["lock"]);
}

#[test]
fn a_stream_that_follows_its_page_is_never_cut() {
    let (dir, p, log) = fixture(true);
    std::fs::create_dir(dir.path().join(MARKER)).unwrap();
    let ticket = p.open_early().unwrap();
    p.on_stream(true);
    p.end_if_still_gone(ticket);
    assert!(log.lock().unwrap().is_empty());
    assert!(p.state().active);
}

#[test]
fn a_reloading_page_keeps_the_session_its_old_one_left() {
    let (dir, p, log) = fixture(true);
    mid_stream(&dir, &p);
    let closed = p.left();
    let opening = p.open_early().expect("waits for the page");
    p.end_if_still_gone(closed);
    assert!(log.lock().unwrap().is_empty());
    p.end_if_still_gone(opening);
    assert_eq!(*log.lock().unwrap(), ["lock", "restore"]);
}

#[test]
fn a_second_page_leaves_a_running_session_alone() {
    let (dir, p, _log) = fixture(true);
    mid_stream(&dir, &p);
    let seen = p.state().seen;
    assert_eq!(p.open_early(), None);
    assert_eq!(p.state().seen, seen, "a pending end keeps its ticket");
}

#[test]
fn an_opening_page_changes_nothing_without_privacy_mode() {
    let (_dir, p, _log) = fixture(true);
    p.set_enabled(false);
    assert_eq!(p.open_early(), None);
    assert!(!p.state().active);
}

#[test]
fn recover_with_only_the_marker_locks() {
    let (dir, p, log) = fixture(true);
    std::fs::write(dir.path().join(MARKER), "1").unwrap();
    p.recover();
    assert_eq!(*log.lock().unwrap(), ["lock"]);
    assert!(!dir.path().join(MARKER).exists());
}

#[test]
fn recover_locks_before_restoring_and_cleans_up() {
    let (dir, p, log) = fixture(true);
    mid_stream(&dir, &p);
    p.state().active = false;
    p.recover();
    assert_eq!(*log.lock().unwrap(), ["lock", "restore"]);
    assert!(!dir.path().join(MARKER).exists() && !dir.path().join(RECORD).exists());
}

#[test]
fn recover_without_a_lock_restores_nothing() {
    let (dir, p, log) = fixture(false);
    mid_stream(&dir, &p);
    p.state().active = false;
    p.recover();
    assert_eq!(*log.lock().unwrap(), ["lock"]);
    assert!(dir.path().join(MARKER).exists() && dir.path().join(RECORD).exists());
}

#[test]
fn nothing_to_recover_does_nothing() {
    let (_dir, p, log) = fixture(true);
    p.recover();
    assert!(log.lock().unwrap().is_empty());
}
