//! One heartbeat pass of the agent (contract §3.1-§3.6).
use crate::config::Config;
use crate::favicon;
use crate::fsutil::now_unix;
use crate::gateway::config::GatewayConfig;
use crate::gateway::gw_state::kill_path;
use crate::gateway::{GatewayHandle, spawn_gateway};
use crate::health::{
    HealthInput, TurnCounter, health_payload, read_gw_state, stream_starving_seconds,
    viewers_connected, write_state_err, write_state_ok,
};
use crate::platform::Platform;
use crate::portal::types::HeartbeatRequest;
use crate::portal::{PortalClient, PortalError};
use crate::settings::{
    Pending, RestartKey, disconnect_msg, json_eq, merge_pending, must_apply_now, restart_plan,
    transport_changed,
};
use crate::supervisor::{Supervisor, TERMINATE_GRACE, pick_free_port};
use crate::update::state as update_state;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const EXIT_REVOKED: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunExit {
    Stopped,
    Revoked,
}

/// Process exit code: 0 stopped, 3 revoked (the service manager must not restart), 1 error.
pub fn exit_code(r: &anyhow::Result<RunExit>) -> i32 {
    match r {
        Ok(RunExit::Stopped) => 0,
        Ok(RunExit::Revoked) => EXIT_REVOKED,
        Err(_) => 1,
    }
}

#[derive(Debug, Clone)]
pub struct LoopTiming {
    /// Granularity of the interruptible sleep.
    pub poll: Duration,
    pub default_interval: Duration,
}

impl Default for LoopTiming {
    fn default() -> Self {
        Self {
            poll: Duration::from_millis(500),
            default_interval: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub config_path: PathBuf,
    pub agent_version: &'static str,
    pub timing: LoopTiming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOutcome {
    Sleep(Duration),
    Immediate,
    Revoked,
}

pub struct Agent {
    pub(crate) platform: Arc<dyn Platform>,
    pub(crate) opts: RunOptions,
    pub(crate) cfg: Config,
    client: PortalClient,
    pub(crate) sup: Supervisor,
    gateway: Option<GatewayHandle>,
    gateway_error: Option<String>,
    pending: Option<Pending>,
    apply_now: bool,
    interval: Duration,
    turn: TurnCounter,
    hostname: String,
}

fn heartbeat_error(e: &PortalError) -> String {
    match e {
        PortalError::Decode(m) => format!("bad heartbeat response: {m}"),
        e => e.to_string(),
    }
}

impl Agent {
    pub async fn new(platform: Arc<dyn Platform>, opts: RunOptions) -> anyhow::Result<Agent> {
        let cfg = Config::load(&opts.config_path)?;
        let client = PortalClient::from_config(&cfg)?;
        let sup = Supervisor::new(
            platform.clone(),
            cfg.state_dir().to_path_buf(),
            pick_free_port()?,
        );
        let hostname = platform.host_info().hostname;
        platform.apply_settings(&cfg.stream_settings);
        let p = platform.clone();
        let _ = tokio::task::spawn_blocking(move || p.start()).await;
        Ok(Agent {
            platform,
            interval: opts.timing.default_interval,
            opts,
            cfg,
            client,
            sup,
            gateway: None,
            gateway_error: None,
            pending: None,
            apply_now: false,
            turn: TurnCounter::default(),
            hostname,
        })
    }

    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn gateway_addr(&self) -> Option<SocketAddr> {
        self.gateway.as_ref().map(|g| g.addr)
    }

    pub(crate) fn gw_state_path(&self) -> PathBuf {
        self.cfg.state_dir().join("gw_state.json")
    }

    pub(crate) fn viewers(&self) -> bool {
        viewers_connected(read_gw_state(&self.gw_state_path()).as_ref())
    }

    /// A deferred restart can go ahead now (no viewers left).
    pub(crate) fn deferred_ready(&self) -> bool {
        self.pending.is_some() && !self.viewers()
    }

    pub(crate) fn kill_flag_present(&self) -> bool {
        kill_path(&self.gw_state_path()).exists()
    }

    async fn stop_gateway(&mut self) {
        let had_viewers = self.viewers();
        if let Some(g) = self.gateway.take() {
            g.stop().await;
            if had_viewers {
                // The gateway can't report its viewers leaving once it is gone.
                let p = self.platform.clone();
                let _ = tokio::task::spawn_blocking(move || p.stream_active(false)).await;
            }
        }
    }

    pub(crate) async fn shutdown(&mut self) {
        self.stop_gateway().await;
        self.sup.terminate(TERMINATE_GRACE).await;
        let p = self.platform.clone();
        let _ = tokio::task::spawn_blocking(move || p.stop()).await;
    }

    /// The gateway asked for an engine restart (idle / max-session cut).
    pub async fn cut_stream(&mut self) {
        if let Some(why) = Supervisor::take_kill_flag(&self.gw_state_path()) {
            tracing::info!("gateway cut a WebRTC session ({why}); restarting engine");
            self.sup.restart(Instant::now()).await;
        }
    }

    async fn apply_pending(&mut self) {
        if self.pending.is_none() || !(self.apply_now || !self.viewers()) {
            return;
        }
        let viewers = self.viewers();
        let (keys, rest) = restart_plan(self.pending.take(), self.apply_now, viewers);
        self.pending = rest;
        self.apply_now = false;
        for k in keys {
            match k {
                RestartKey::Engine => self.sup.terminate(TERMINATE_GRACE).await,
                RestartKey::Gateway => self.stop_gateway().await,
            }
        }
    }

    async fn ensure_gateway(&mut self) {
        if self.gateway.as_ref().is_some_and(|g| g.alive()) {
            return;
        }
        let cfg = GatewayConfig::from_settings(&self.cfg, self.sup.port(), &self.hostname);
        match spawn_gateway(cfg, self.platform.clone()).await {
            Ok(g) => {
                self.gateway = Some(g);
                self.gateway_error = None;
            }
            Err(e) => {
                self.gateway = None;
                self.gateway_error = Some(format!("gateway failed to start: {e}"));
            }
        }
    }

    /// One iteration of the main loop.
    pub async fn pass(&mut self) -> PassOutcome {
        let dir = self.cfg.state_dir().to_path_buf();
        self.apply_pending().await;
        self.sup
            .ensure_running(&self.cfg.stream_settings, Instant::now());
        self.ensure_gateway().await;
        let engine_ok = self.sup.alive();
        let gateway_ok = self.gateway.as_ref().is_some_and(|g| g.alive());
        let last_error = if engine_ok && gateway_ok {
            self.sup.clear_error();
            None
        } else {
            Some(
                self.sup
                    .last_error()
                    .map(String::from)
                    .or_else(|| self.gateway_error.clone())
                    .unwrap_or_else(|| "selkies not running — see logs/selkies.log".into()),
            )
        };
        let now = now_unix();
        let gw = read_gw_state(&self.gw_state_path());
        let starving = stream_starving_seconds(gw.as_ref(), gateway_ok, now);
        if self.sup.watchdog_due(starving, engine_ok, Instant::now()) {
            tracing::warn!("watchdog: viewer frameless — restarting engine");
            self.sup.restart(Instant::now()).await;
            return PassOutcome::Immediate;
        }
        let turn_bytes = self.turn.delta(gw.as_ref(), gateway_ok);
        let health = health_payload(
            &HealthInput {
                cfg: &self.cfg,
                agent_version: self.opts.agent_version,
                engine_alive: engine_ok,
                gateway_alive: gateway_ok,
                gw: gw.as_ref(),
                turn_bytes,
                update: update_state::report(&dir),
                now,
            },
            &*self.platform,
        );
        let req = HeartbeatRequest {
            status: if engine_ok && gateway_ok {
                "online"
            } else {
                "error"
            }
            .into(),
            last_error,
            health,
        };
        let hb = match self.client.heartbeat(&req).await {
            Ok(hb) => hb,
            Err(e) => {
                let msg = heartbeat_error(&e);
                tracing::warn!("heartbeat failed: {msg}");
                write_state_err(&dir, &msg);
                return PassOutcome::Sleep(self.interval);
            }
        };
        write_state_ok(&dir, &hb.state);
        if hb.state == "revoked" {
            tracing::warn!("revoked by server; stopping");
            return PassOutcome::Revoked;
        }
        favicon::sync(&self.client, &dir, &hb.icon_etag).await;
        crate::thumb::upload(&self.client, &dir).await;
        if let Some(u) = &hb.update
            && !self.platform.updater_running()
        {
            match self
                .platform
                .launch_updater(&self.opts.config_path, &u.version)
            {
                Ok(()) => tracing::info!("agent update to {} started", u.version),
                Err(e) => tracing::warn!("could not start the updater: {e}"),
            }
        }
        if engine_ok && gateway_ok {
            update_state::confirm(&dir, self.opts.agent_version);
        }
        match hb.hold.as_deref() {
            Some("release") => self.platform.set_hold(true),
            Some("resume") => self.platform.set_hold(false),
            _ => {}
        }
        if hb.disconnect_clients {
            let reason = json!(hb.disconnect_reason);
            tracing::info!("{}", disconnect_msg(&reason));
            self.stop_gateway().await;
        }
        if !json_eq(&hb.stream_settings, &self.cfg.stream_settings) {
            self.settings_changed(hb.stream_settings);
            return PassOutcome::Immediate;
        }
        self.interval = Duration::from_secs(hb.heartbeat_interval_s);
        self.sup.reset_backoff();
        PassOutcome::Sleep(self.interval)
    }

    fn settings_changed(&mut self, new: Value) {
        self.platform.apply_settings(&new);
        let old = std::mem::replace(&mut self.cfg.stream_settings, new.clone());
        if transport_changed(&old, &new) {
            let _ = std::fs::remove_file(self.cfg.state_dir().join("stream-mode"));
        }
        if let Err(e) = self.cfg.save(&self.opts.config_path) {
            tracing::warn!("could not save config: {e}");
        }
        self.pending = Some(merge_pending(self.pending.take(), &old, &new));
        self.apply_now |= must_apply_now(&old, &new);
        if !self.apply_now && self.viewers() {
            tracing::info!("settings changed; applying when the last viewer disconnects");
        }
    }
}
