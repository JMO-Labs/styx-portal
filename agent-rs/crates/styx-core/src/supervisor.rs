//! Engine process supervision: non-blocking restart backoff, starvation watchdog,
//! kill-flag handling (contract §5.6, §5.9, §7).
use crate::engine_spec::build_engine_spec;
use crate::gateway::gw_state::kill_path;
use crate::platform::{EngineProcess, Platform};
use serde_json::Value;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A viewer without a frame this long means the engine is wedged.
pub const FRAME_START_TIMEOUT: Duration = Duration::from_secs(15);
pub const TERMINATE_GRACE: Duration = Duration::from_secs(10);
const ENGINE_LOG_MAX: u64 = 10 << 20;
const BACKOFF_MIN: Duration = Duration::from_secs(2);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// An engine that ran this long is not in a crash loop: it is replaced at once.
const RAN: Duration = Duration::from_secs(60);

/// Bind `127.0.0.1:0`, read the port, close.
pub fn pick_free_port() -> io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

pub struct Supervisor {
    platform: Arc<dyn Platform>,
    state_dir: PathBuf,
    port: u16,
    proc: Option<Box<dyn EngineProcess>>,
    started: Option<Instant>,
    next_start: Option<Instant>,
    backoff: Duration,
    last_restart: Option<Instant>,
    last_error: Option<String>,
}

impl Supervisor {
    pub fn new(platform: Arc<dyn Platform>, state_dir: PathBuf, port: u16) -> Self {
        Self {
            platform,
            state_dir,
            port,
            proc: None,
            started: None,
            next_start: None,
            backoff: BACKOFF_MIN,
            last_restart: None,
            last_error: None,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn next_start(&self) -> Option<Instant> {
        self.next_start
    }

    /// Notice an exit and schedule the restart.
    fn reap(&mut self, now: Instant) {
        let exited = match self.proc.as_mut() {
            Some(p) => !matches!(p.try_wait(), Ok(None)),
            None => false,
        };
        if exited {
            let ran = self
                .started
                .is_some_and(|t| now.saturating_duration_since(t) > RAN);
            let wait = if ran { Duration::ZERO } else { self.backoff };
            tracing::warn!(
                backoff_s = wait.as_secs(),
                "engine exited; restart scheduled"
            );
            self.proc = None;
            self.next_start = Some(now + wait);
            self.backoff = if ran {
                BACKOFF_MIN
            } else {
                (self.backoff * 2).min(BACKOFF_MAX)
            };
        }
    }

    /// Start the engine when there is none (first start immediate; after an exit once
    /// the backoff has passed). Never blocks.
    pub fn ensure_running(&mut self, settings: &Value, now: Instant) {
        self.reap(now);
        if self.proc.is_some() || self.next_start.is_some_and(|t| now < t) {
            return;
        }
        let spec = build_engine_spec(settings, self.port, &self.state_dir, &*self.platform);
        let logs = self.state_dir.join("logs");
        let log = logs.join("selkies.log");
        crate::fsutil::roll_log(&log, ENGINE_LOG_MAX); // only here is no engine writing to it
        let res =
            std::fs::create_dir_all(&logs).and_then(|_| self.platform.spawn_engine(&spec, &log));
        match res {
            Ok(p) => {
                self.proc = Some(p);
                self.started = Some(now);
                self.next_start = None;
            }
            Err(e) => {
                tracing::error!("engine setup failed: {e}");
                self.last_error = Some(format!("engine setup failed: {e}"));
                if self.next_start.is_some() {
                    // a failed *restart* backs off like a crash instead of retrying every tick
                    self.next_start = Some(now + self.backoff);
                    self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    /// Between heartbeats: notice an exit (e.g. the Windows console session changed) and
    /// restart on the backoff schedule without waiting for the next pass. Does nothing
    /// until the engine has been started once.
    pub fn tick(&mut self, settings: &Value, now: Instant) {
        if self.proc.is_some() || self.next_start.is_some() {
            self.ensure_running(settings, now);
        }
    }

    pub fn alive(&mut self) -> bool {
        self.reap(Instant::now());
        self.proc.is_some()
    }

    /// A healthy heartbeat: the next crash restarts after the minimum delay again.
    pub fn reset_backoff(&mut self) {
        self.backoff = BACKOFF_MIN;
    }

    /// Graceful stop, then kill after `grace`. The engine is respawned by the next pass.
    pub async fn terminate(&mut self, grace: Duration) {
        let Some(mut p) = self.proc.take() else {
            return;
        };
        let _ = p.request_stop();
        let end = Instant::now() + grace;
        while Instant::now() < end {
            if !matches!(p.try_wait(), Ok(None)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if matches!(p.try_wait(), Ok(None)) {
            let _ = p.kill();
        }
    }

    pub async fn restart(&mut self, now: Instant) {
        self.terminate(TERMINATE_GRACE).await;
        self.last_restart = Some(now);
    }

    /// §5.6: a viewer has waited `FRAME_START_TIMEOUT` for a frame, the engine is up and
    /// was not itself restarted within that time.
    pub fn watchdog_due(&self, starving_s: Option<f64>, engine_alive: bool, now: Instant) -> bool {
        let limit = FRAME_START_TIMEOUT.as_secs_f64();
        engine_alive
            && starving_s.is_some_and(|s| s >= limit)
            && self
                .last_restart
                .is_none_or(|t| now.saturating_duration_since(t) >= FRAME_START_TIMEOUT)
    }

    /// The gateway's `<state>.kill`: its reason, deleting it; any error → `None`.
    pub fn take_kill_flag(gw_state: &Path) -> Option<String> {
        let p = kill_path(gw_state);
        let why = std::fs::read_to_string(&p).ok()?;
        std::fs::remove_file(&p).ok()?;
        Some(why)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakePlatform;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    fn sup() -> (Arc<FakePlatform>, Supervisor, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let p = Arc::new(FakePlatform::new(None));
        (
            p.clone(),
            Supervisor::new(p, d.path().to_path_buf(), 9000),
            d,
        )
    }

    fn die(p: &FakePlatform) {
        p.last_engine()
            .unwrap()
            .alive
            .store(false, Ordering::SeqCst);
    }

    #[tokio::test]
    async fn first_start_immediate() {
        let (p, mut s, d) = sup();
        s.ensure_running(&json!({}), Instant::now());
        assert_eq!(p.spawns(), 1);
        assert!(s.alive());
        assert!(d.path().join("logs").is_dir());
        s.ensure_running(&json!({}), Instant::now());
        assert_eq!(p.spawns(), 1);
    }

    #[tokio::test]
    async fn backoff_doubles_to_60() {
        let (p, mut s, _d) = sup();
        let mut t = Instant::now();
        s.ensure_running(&json!({}), t);
        let mut deltas = vec![];
        for _ in 0..7 {
            die(&p);
            s.ensure_running(&json!({}), t);
            let next = s.next_start().unwrap();
            deltas.push((next - t).as_secs());
            let spawns = p.spawns();
            s.ensure_running(&json!({}), next - Duration::from_millis(1));
            assert_eq!(p.spawns(), spawns, "no respawn before the backoff");
            t = next;
            s.ensure_running(&json!({}), t);
            assert_eq!(p.spawns(), spawns + 1);
        }
        assert_eq!(deltas, [2, 4, 8, 16, 32, 60, 60]);
    }

    #[tokio::test]
    async fn an_engine_that_ran_is_replaced_at_once_and_one_that_did_not_waits() {
        let (p, mut s, _d) = sup();
        let t = Instant::now();
        s.ensure_running(&json!({}), t);
        die(&p);
        let t = t + Duration::from_secs(61);
        s.ensure_running(&json!({}), t);
        assert_eq!(p.spawns(), 2, "replaced in the same pass");
        die(&p);
        s.ensure_running(&json!({}), t);
        assert_eq!(p.spawns(), 2, "dead at once: a crash loop");
        assert_eq!((s.next_start().unwrap() - t).as_secs(), 2);
    }

    #[tokio::test]
    async fn reset_backoff_after_healthy() {
        let (p, mut s, _d) = sup();
        let mut t = Instant::now();
        s.ensure_running(&json!({}), t);
        for _ in 0..3 {
            die(&p);
            s.ensure_running(&json!({}), t);
            t = s.next_start().unwrap();
            s.ensure_running(&json!({}), t);
        }
        s.reset_backoff();
        die(&p);
        s.ensure_running(&json!({}), t);
        assert_eq!((s.next_start().unwrap() - t).as_secs(), 2);
    }

    #[test]
    fn watchdog_rule() {
        let (_p, mut s, _d) = sup();
        let now = Instant::now();
        assert!(!s.watchdog_due(None, true, now));
        assert!(!s.watchdog_due(Some(14.9), true, now));
        assert!(s.watchdog_due(Some(15.0), true, now));
        assert!(!s.watchdog_due(Some(30.0), false, now));
        s.last_restart = Some(now);
        assert!(!s.watchdog_due(Some(30.0), true, now + Duration::from_secs(14)));
        assert!(s.watchdog_due(Some(30.0), true, now + Duration::from_secs(15)));
    }

    #[test]
    fn kill_flag_read_and_deleted() {
        let d = tempfile::tempdir().unwrap();
        let st = d.path().join("gw_state.json");
        assert_eq!(Supervisor::take_kill_flag(&st), None);
        std::fs::write(kill_path(&st), "idle").unwrap();
        assert_eq!(Supervisor::take_kill_flag(&st), Some("idle".into()));
        assert!(!kill_path(&st).exists());
        assert_eq!(Supervisor::take_kill_flag(&st), None);
    }

    #[tokio::test]
    async fn spawn_error_sets_last_error() {
        let (p, mut s, _d) = sup();
        p.fail_spawn(true);
        s.ensure_running(&json!({}), Instant::now());
        assert!(s.last_error().unwrap().starts_with("engine setup failed: "));
        assert!(!s.alive());
        p.fail_spawn(false);
        s.clear_error();
        s.ensure_running(&json!({}), Instant::now());
        assert!(s.alive() && s.last_error().is_none());
    }

    #[tokio::test]
    async fn terminate_and_restart_respawn_immediately() {
        let (p, mut s, _d) = sup();
        let now = Instant::now();
        s.ensure_running(&json!({}), now);
        s.restart(now).await;
        assert!(!s.alive());
        assert!(s.next_start().is_none());
        s.ensure_running(&json!({}), now);
        assert_eq!(p.spawns(), 2);
    }

    #[tokio::test]
    async fn tick_restarts_after_exit_without_a_pass() {
        let (p, mut s, _d) = sup();
        let t = Instant::now();
        s.tick(&json!({}), t);
        assert_eq!(p.spawns(), 0, "tick never starts a first engine");
        s.ensure_running(&json!({}), t);
        die(&p);
        s.tick(&json!({}), t);
        assert_eq!(p.spawns(), 1, "exit noticed, restart scheduled");
        s.tick(&json!({}), t + Duration::from_secs(1));
        assert_eq!(p.spawns(), 1, "still inside the backoff");
        s.tick(&json!({}), t + Duration::from_secs(2));
        assert_eq!(p.spawns(), 2);
    }

    #[tokio::test]
    async fn failed_restart_backs_off() {
        let (p, mut s, _d) = sup();
        let t = Instant::now();
        s.ensure_running(&json!({}), t);
        die(&p);
        s.tick(&json!({}), t);
        p.fail_spawn(true);
        let t2 = t + Duration::from_secs(2);
        s.tick(&json!({}), t2);
        assert!(s.last_error().is_some());
        assert_eq!((s.next_start().unwrap() - t2).as_secs(), 4);
        p.fail_spawn(false);
        s.tick(&json!({}), t2 + Duration::from_secs(3));
        assert_eq!(p.spawns(), 1, "no retry before the new backoff");
        s.tick(&json!({}), t2 + Duration::from_secs(4));
        assert_eq!(p.spawns(), 2);
    }

    #[test]
    fn free_port_is_usable() {
        let port = pick_free_port().unwrap();
        assert!(port > 0);
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }
}
