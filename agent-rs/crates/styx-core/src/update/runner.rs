//! The update state machine (contract §9.4). OS-specific install/restart sit behind [`Installer`].
use super::manifest::{Manifest, validate_local, verify};
use super::state::{UpdateState, UpdateStatus, read, write};
use crate::portal::PortalClient;
use std::path::{Path, PathBuf};
use std::time::Duration;

const STAGING: &str = ".update-staging";

#[derive(Debug, Clone)]
pub struct GateTiming {
    pub timeout: Duration,
    pub poll: Duration,
}

impl Default for GateTiming {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(180),
            poll: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StagedFile {
    pub local: String,
    pub path: PathBuf,
}

pub trait Installer: Send + Sync {
    /// Swap the staged files in and keep rollback material (Windows: MSI major upgrade, P1c).
    fn install(&self, staged: &[StagedFile]) -> Result<(), String>;
    /// Windows MSI: no-op (the upgrade restarts the service).
    fn restart_agent(&self) -> Result<(), String>;
    /// Put the previous version back; the caller then restarts the agent again.
    fn rollback(&self) -> Result<(), String>;
    /// Appended to the `rolled_back` error (e.g. the last journal lines).
    fn diagnostics(&self) -> String;
}

fn record(dir: &Path, status: UpdateStatus, from: &str, to: &str, err: Option<String>) {
    let _ = write(dir, &UpdateState::new(status, from, to, err));
}

fn fail(dir: &Path, from: &str, to: &str, msg: String) -> Result<(), String> {
    record(dir, UpdateStatus::Failed, from, to, Some(msg.clone()));
    Err(msg)
}

/// Download and verify everything into a fresh staging dir; nothing installed yet.
async fn stage(client: &PortalClient, dir: &Path, m: &Manifest) -> Result<Vec<StagedFile>, String> {
    let staging = dir.join(STAGING);
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let mut out = vec![];
    for f in &m.files {
        let path = staging.join(&f.local);
        client
            .download(&f.source(), &path, f.size)
            .await
            .map_err(|e| format!("download of {} failed: {e}", f.remote))?;
        verify(&path, &f.sha256, f.size)
            .map_err(|_| format!("sha256/size mismatch for {}", f.remote))?;
        out.push(StagedFile {
            local: f.local.clone(),
            path,
        });
    }
    Ok(out)
}

pub async fn run_update(
    client: &PortalClient,
    state_dir: &Path,
    from: &str,
    target: &str,
    installer: &dyn Installer,
    gate: GateTiming,
) -> Result<(), String> {
    record(state_dir, UpdateStatus::Updating, from, target, None);
    let m: Manifest = match client.get_json("/api/agent/update-manifest").await {
        Ok(m) => m,
        Err(e) => {
            return fail(
                state_dir,
                from,
                target,
                format!("manifest fetch failed: {e}"),
            );
        }
    };
    if m.version != target {
        let msg = format!("manifest version {} != {target}", m.version);
        return fail(state_dir, from, target, msg);
    }
    if !m.deps.is_empty() {
        let names: Vec<&str> = m.deps.keys().map(String::as_str).collect();
        let msg = format!("manifest deps not supported: {}", names.join(", "));
        return fail(state_dir, from, target, msg);
    }
    if let Some(e) = m.files.iter().find_map(|f| validate_local(&f.local).err()) {
        return fail(state_dir, from, target, e);
    }
    let staging = state_dir.join(STAGING);
    let staged = match stage(client, state_dir, &m).await {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return fail(state_dir, from, target, e);
        }
    };
    let installed = installer.install(&staged);
    let _ = std::fs::remove_dir_all(&staging);
    if let Err(e) = installed {
        return fail(state_dir, from, target, e);
    }
    if let Err(e) = installer.restart_agent() {
        let _ = installer.rollback();
        let _ = installer.restart_agent();
        return fail(state_dir, from, target, format!("restart failed: {e}"));
    }
    // health gate: the new agent flips `updating` to `ok` once engine and gateway are up
    let deadline = tokio::time::Instant::now() + gate.timeout;
    loop {
        if read(state_dir).is_some_and(|s| s.state == UpdateStatus::Ok && s.to == target) {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(gate.poll).await;
    }
    let _ = installer.rollback();
    let _ = installer.restart_agent();
    let msg: String = format!(
        "new agent not healthy in 180 s: {}",
        installer.diagnostics()
    )
    .chars()
    .take(500)
    .collect();
    record(
        state_dir,
        UpdateStatus::RolledBack,
        from,
        target,
        Some(msg.clone()),
    );
    Err(msg)
}
