//! Seams the OS-specific crates implement (contract: OS-neutral core).
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub struct HostInfo {
    pub hostname: String,
    pub os_info: Value,
    pub gpu_info: Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

pub trait EngineProcess: Send {
    fn id(&self) -> Option<u32>;
    /// `Some(code)` once the process has exited.
    fn try_wait(&mut self) -> io::Result<Option<i32>>;
    /// Graceful stop (Windows: CTRL_BREAK / close).
    fn request_stop(&mut self) -> io::Result<()>;
    fn kill(&mut self) -> io::Result<()>;
}

impl EngineProcess for std::process::Child {
    fn id(&self) -> Option<u32> {
        Some(std::process::Child::id(self))
    }
    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        Ok(std::process::Child::try_wait(self)?.map(|s| s.code().unwrap_or(-1)))
    }
    fn request_stop(&mut self) -> io::Result<()> {
        self.kill()
    }
    fn kill(&mut self) -> io::Result<()> {
        std::process::Child::kill(self)
    }
}

pub trait Platform: Send + Sync + 'static {
    /// `"linux"` | `"windows"` (register + health).
    fn platform(&self) -> &'static str;
    /// `"console"` on Windows.
    fn display_server(&self) -> &'static str;
    fn host_info(&self) -> HostInfo;
    fn default_config_path(&self) -> PathBuf;
    /// Probed hardware encoders, ordered, e.g. `["av1enc","h265enc"]`.
    fn hw_encoders(&self) -> Vec<String>;
    /// Reported as `health.engine`.
    fn engine_id(&self) -> String;
    /// Program path, web root, audio, OS env (`SystemRoot`, …).
    fn decorate_engine(&self, spec: &mut EngineSpec);
    fn spawn_engine(&self, spec: &EngineSpec, log: &Path) -> io::Result<Box<dyn EngineProcess>>;
    /// Resolved per request (Windows: the console user's Downloads).
    fn files_dir(&self) -> Option<PathBuf>;
    /// Where the engine writes uploads (`None`: transfers off). Default: [`Self::files_dir`].
    /// Windows stages them in a SYSTEM-only folder and moves them as the user.
    fn upload_dir(&self) -> Option<PathBuf> {
        self.files_dir()
    }
    /// Whether a finished upload still waits to be moved out of [`Self::upload_dir`].
    fn uploads_pending(&self) -> bool {
        false
    }
    /// May the (already canonical) `path` be read (`write=false`) or written by the user this
    /// platform serves files for? Called by the files route before every access; the service
    /// is more privileged than that user, so Windows checks the user's token against the file's
    /// ACL. Default: allow.
    fn file_access_ok(&self, _path: &Path, _write: bool) -> bool {
        true
    }
    /// Merged last into health (privacy, `seat_shell="console"`, …).
    fn health_extra(&self) -> Map<String, Value>;
    /// Called by the gateway on `active_connections` 0→1 / 1→0, and with `false` when the
    /// gateway is torn down while viewers were connected. Must be idempotent.
    fn stream_active(&self, _active: bool) {}
    /// Instead of `stream_active(false)` where the last viewer's stream was closed for good (its
    /// page closed, or the session timed out) rather than lost, so nobody is expected back.
    fn stream_closed(&self) {
        self.stream_active(false);
    }
    /// A page that is about to stream has loaded and nobody is connected: what the stream start
    /// needs may begin now. A stream may never follow, so the platform must undo it by itself.
    fn stream_opening(&self) {}
    /// Why streams are refused right now, as the close reason a viewer is shown (Windows: the
    /// console was handed back to the person at the machine). `None` admits. Called on every
    /// stream admission and about once a second per live stream, so it must not block.
    fn hold(&self) -> Option<&'static str> {
        None
    }
    /// The portal's one-shot hold command: `true` hands the console to the person at the machine
    /// (viewers are cut and refused), `false` lets streams in again.
    fn set_hold(&self, _release: bool) {}
    /// Once, before the first engine spawn (Windows: undo a privacy session a crash left behind).
    fn start(&self) {}
    /// Once, when the agent shuts down cleanly (Windows: end any privacy session).
    fn stop(&self) {}
    /// The portal's stream settings, at start and whenever they change (Windows: `privacy_mode`).
    fn apply_settings(&self, _settings: &Value) {}
    /// The platform's own state directory, secured at start regardless of `--config`.
    fn state_dir(&self) -> Option<PathBuf> {
        None
    }
    /// Refuse state directories the platform cannot protect (Windows: only `%ProgramData%\Styx`).
    fn validate_state_dir(&self, _dir: &Path) -> Result<(), String> {
        Ok(())
    }
    /// Make `dir` (state + secrets) private to the agent's owner. Windows applies a protected
    /// DACL; unix relies on per-file 0600 modes.
    fn secure_state_dir(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }
    /// Client entered/left fullscreen game mode at `size` physical pixels.
    fn game_mode(&self, _active: bool, _size: (u32, u32)) {}
    /// The page asked the engine for a `size` physical-pixel stream (its `r,WxH`). `true` when
    /// the platform gave the stream a new display at that size, which the page then asks the
    /// engine for again so the engine lays out the display it streams.
    fn viewport(&self, _size: (u32, u32)) -> bool {
        false
    }
    /// A second-screen page (`#display2`) asked for a `size` stream, or repeated its size to
    /// say it is still open. `true` when the platform made a display at that size beside the
    /// stream's.
    fn second_screen(&self, _size: (u32, u32)) -> bool {
        false
    }
    /// The second-screen page closed: its display goes dark now rather than when its size
    /// reports stop, and its windows come back beside the stream's.
    fn second_screen_closed(&self) {}
    /// Start the updater outside our own process tree.
    fn launch_updater(&self, config: &Path, target: &str) -> io::Result<()>;
    fn updater_running(&self) -> bool;
}
