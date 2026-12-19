//! The agent's outer loop: pass, interruptible sleep, shutdown (contract §3.7, §12.7).
use crate::agent::{Agent, PassOutcome, RunExit, RunOptions};
use crate::platform::Platform;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

impl Agent {
    /// Sleep up to `d` in `poll` steps; wakes early on a kill flag or when a deferred
    /// settings apply becomes possible. `false` = shutdown was requested.
    pub async fn sleep(&mut self, d: Duration, shutdown: &CancellationToken) -> bool {
        let end = Instant::now() + d;
        let poll = self.opts.timing.poll;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || self.kill_flag_present() || self.deferred_ready() {
                return !shutdown.is_cancelled();
            }
            self.sup.tick(&self.cfg.stream_settings, Instant::now());
            tokio::select! {
                _ = shutdown.cancelled() => return false,
                _ = tokio::time::sleep(left.min(poll)) => {}
            }
        }
    }
}

/// Run until shutdown or revocation. Stops the gateway and the engine on the way out.
pub async fn run(
    platform: Arc<dyn Platform>,
    opts: RunOptions,
    shutdown: CancellationToken,
) -> anyhow::Result<RunExit> {
    let mut agent = Agent::new(platform, opts).await?;
    let exit = loop {
        if shutdown.is_cancelled() {
            break RunExit::Stopped;
        }
        match agent.pass().await {
            PassOutcome::Revoked => break RunExit::Revoked,
            PassOutcome::Immediate => {}
            PassOutcome::Sleep(d) => {
                if !agent.sleep(d, &shutdown).await {
                    break RunExit::Stopped;
                }
                agent.cut_stream().await;
            }
        }
    };
    agent.shutdown().await;
    Ok(exit)
}
