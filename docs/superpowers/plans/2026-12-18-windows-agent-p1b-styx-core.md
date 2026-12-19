# Windows Agent P1b: `styx-core` (OS-neutral Rust core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Cargo workspace `agent-rs/` whose `styx-core` crate does everything the Python agent does that
is not OS-specific (config, portal client with CA pinning, heartbeat loop, settings → restart plan, engine
args, health, gateway with auth/busy/idle/WebRTC/files/shims, engine supervision, updater state machine), plus
a `styx-agent` binary whose `run`/`status`/`update` subcommands drive the core on Linux for tests.

**Architecture:** `styx-core` is a library with no OS calls beyond std/tokio; everything OS-specific goes
through the `Platform`, `EngineProcess` and `Installer` traits defined in Task 2 (P1c implements them for
Windows). The gateway runs **in-process** as a tokio task (restart = cancel + respawn) but keeps the Python
file interface (`gw_state.json`, `.kill`, `stream-mode`, `favicon*`) so the contract's test vectors port 1:1.
The injected JS shims move to shared files read by both the Python gateway and the Rust gateway.

**Tech Stack:** Rust 2024 / MSRV 1.89, tokio, axum 0.8 (+ hyper 1 / hyper-util 0.1 for the proxy),
tokio-tungstenite (upstream WS), reqwest 0.13 + rustls, serde/serde_json, sha2, base64, subtle, thiserror,
anyhow, tracing. Python side: pytest (agent tests), node for JS shim tests.

**Spec:** `docs/superpowers/specs/2026-12-18-windows-agent-design.md` ("Repository layout", "Gateway",
"Updates", "Calls made"). **Behaviour contract (normative, read it):** `docs/build/agent-contract.md` §1-§12.
Portal side already done: `docs/superpowers/plans/2026-12-18-windows-agent-p1a-backend-platform.md`.

## Global Constraints

- **Out of scope (P1c):** Windows service, session following, privacy mode, virtual display, engine launch
  into the console session, MSI, `enroll.ps1`, `styx-agent enroll|service|doctor|uninstall`, fetching the
  server cert for pinning. P1b only defines the trait seams P1c implements (Task 2).
- Layout: `agent-rs/Cargo.toml` (workspace, `resolver = "3"`, members `crates/*`, `bins/*`),
  `agent-rs/crates/styx-core`, `agent-rs/bins/styx-agent`. `[workspace.package]`: `edition = "2024"`,
  `rust-version = "1.89"`, `license = "GPL-2.0-only"`. `bins/styx-agent` version **`0.1.0`**.
- Dependencies (in `[workspace.dependencies]`; add with `cargo add`, latest release within the major given):
  `tokio 1` (rt-multi-thread, macros, net, time, fs, process, signal, sync, io-util), `tokio-util 0.7`
  (CancellationToken), `axum 0.8` (ws), `hyper 1` (client, http1), `hyper-util 0.1` (client-legacy, http1,
  tokio), `http-body-util 0.1`, `tokio-tungstenite` (latest), `futures-util 0.3`, `reqwest 0.13`
  (`default-features = false`, features `rustls`, `json`, `stream`), `serde 1` (derive), `serde_json 1`,
  `sha2 0.10`, `base64 0.22`, `subtle 2`, `thiserror 2`, `anyhow 1`, `tracing 0.1`, `tracing-subscriber 0.3`
  (bin only), `uuid 1` (v4), `percent-encoding 2`, `bytes 1`. Dev: `tempfile 3`, `rcgen` (latest),
  `axum-server` (latest, `tls-rustls`). No other crates without a note in the task. No clap: the bin parses
  `std::env::args` by hand.
- TLS (contract §2.2): if `cfg.server_cert` is non-empty and the file exists → reqwest
  `tls_certs_only([that PEM])` + `tls_danger_accept_invalid_hostnames(true)` (chain/expiry still verified,
  hostname not). Otherwise default roots with hostname verification. `User-Agent: styx-agent` exactly,
  `Authorization: Bearer <agent_token>`, 15 s timeout, no retries inside the client.
- `#![forbid(unsafe_code)]` in `styx-core`. Every source file < 500 lines (split a module before it crosses).
- **Shared shims:** flat files `agent/shim_*.js` (flat, not a subdir: deployed Python updaters write
  `install_dir/<local>` without creating parent dirs). Rust embeds them with
  `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../agent/shim_<name>.js"))`. Templated shims use
  literal placeholders replaced by plain string replace in both languages: `__STYX_TITLE__`,
  `__STYX_VIS_GRACE_MS__`, `__STYX_IDLE_T__`, `__STYX_IDLE_LEAD__`, `__STYX_ICON_HREF__`.
- **§12 fixes (do not port the bug):**
  - `styx-refit` (vid tagger) is **always** injected by the Rust gateway (there is no seat dir).
  - `idle_timeout_s` null/non-number/negative → **0 = idle disabled**; `idle_warn_lead_s` null/invalid → 60.
  - Revoked → `run` returns `RunExit::Revoked`; the binary exits with **`EXIT_REVOKED = 3`** (the service
    manager treats 3 as "do not restart"; P1c configures that). Config missing → 1, unknown command → 2.
  - Malformed heartbeat response (non-JSON, missing `state`, wrong types) → logged, `state.json`
    `{ok:false,error:"bad heartbeat response: <e>"}`, retry after the current interval. Never panics.
  - Shutdown (`CancellationToken`, wired to Ctrl-C/SIGTERM in the bin) interrupts the heartbeat sleep at once.
  - `GET /files` (no slash) → `301 Location: files/` (resolves to `/…/files/` under any prefix).
  - `max_session_s > 0` is enforced on WebSocket transport too: per vid, clock starts at the vid's first
    socket and survives reconnects for `GRACE_S = 60`; on expiry close **4001 `max-session`**; a reconnect of
    that vid within grace gets 4001 `session ended`. No kill flag for WS (closing the socket ends the stream).
  - Bare-hex CA pins are accepted (`check_pin`), bools are not counts (`active_connections`), settings compare
    numerically (`60 == 60.0`).
- Other decisions: engine restart backoff is **non-blocking** (next start time; the pass still heartbeats);
  `/files` route is always registered (404 when `Platform::files_dir()` is `None` or missing); lockcursor and
  cursor-hide shims are never injected by Rust (rs engine, no seat); heartbeat does not send `lan_ip` (parity);
  manifest `deps` non-empty → update `failed` `manifest deps not supported: <names>`; health `engine` =
  `Platform::engine_id()`; state dir = `cfg.install_dir` (P1c's enroll sets it to `%ProgramData%\Styx`).
- Contract test vectors become Rust unit tests named `v11_<section>_<case>`. **Not ported (Linux-seat
  HOOKs):** §11.1 #12-#13, §11.2 (`parse_fps` feeds only Linux `seat`/`portal` keys), §11.4 `vainfo` row,
  §11.14 standby-kill part, §11.17 deps/`.py`-compile/full-mode rows, §11.18. Restart keys are reduced to the
  portable `{Engine, Gateway}`, so §11.1 `K` = `[Engine, Gateway]` in the ported vectors.
- Log text is not asserted by Rust tests (tracing); only status codes, close codes, files and payloads are.
- Commands: Rust `cd agent-rs && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`.
  Python agent: `cd agent && ../backend/.venv/bin/python -m pytest tests -q`. Backend:
  `cd backend && .venv/bin/python -m pytest -q`.
- Commits: Conventional Commits, one per task, message body ends with:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_011K7jrW2mU57FAs9deEZ82k
  ```

## Review Focus

- Null `idle_timeout_s` from the portal → gateway starts with idle disabled, no panic
  (`gateway_config_null_idle_disables`, Task 6).
- Same-tab reconnect in websockets mode is not refused 4003 while the old socket lingers: vid tagger injected
  without a seat (`index_injects_refit_always`, Task 7) and same vid never busy (`same_vid_reconnect_not_busy`, Task 8).
- `/files` without slash lands on the listing (`files_root_without_slash_redirects`, Task 7).
- WebSocket session longer than `max_session_s` is cut with final 4001 (`ws_max_session_closes_4001`, Task 8).
- Revoked agent does not restart-loop (`revoked_pass_returns_revoked`, `exit_code_revoked_is_3`, Task 11).
- Garbage heartbeat body → failed pass, loop continues (`malformed_heartbeat_is_failed_pass`, Task 11).
- Ctrl-C during a 30 s interval exits in < 1 s (`shutdown_interrupts_sleep`, Task 11).
- Pinned self-signed portal cert whose name/IP does not match must connect; any other cert must fail
  (`pinned_cert_ignores_hostname`, `other_cert_rejected`, Task 4).
- Manifest entry `local` with `/`, `\`, `..` or empty → update `failed`, nothing written outside staging
  (`manifest_local_path_traversal_rejected`, Task 12); download larger than `size` aborts early
  (`download_over_size_aborts`, Task 12).

---

### Task 1: Shared shim files (Python reads them)

**Files:**
- Create: `agent/shim_title.js`, `agent/shim_idle.js`, `agent/shim_favicon.js`, `agent/shim_webrtc.js`,
  `agent/shim_gamemode.js`, `agent/shim_lockcursor.js`, `agent/shim_touch_scroll.js`,
  `agent/shim_codecpref.js`, `agent/shim_codec_auto.js`, `agent/shim_refit.js`, `.gitattributes`
- Modify: `agent/gateway_html.py` (TITLE/IDLE/FAVICON templates, `WEBRTC_JS`, `GAMEMODE_JS`, `LOCKCURSOR_JS`,
  `TOUCH_SCROLL_JS`), `agent/codecpref.py` (`CODECPREF_JS`, `CODEC_AUTO_JS`), `agent/refit.py` (`RELOAD_JS`),
  `backend/app/services/workstations.py` (`AGENT_UPDATE_FILES`), `agent/enroll.sh` (download list ~line 264)
- Test: `agent/tests/test_packaging.py`, existing `agent/tests/test_*js.py`, `test_gateway.py`

**Interfaces:**
- Produces: the ten `agent/shim_*.js` files, byte-identical to today's Python strings (including the
  `<script id=…>`/`</script>` text) except templated ones, which carry the placeholders from Global Constraints.
  Python module constants keep their names (`WEBRTC_JS` etc.) so tests and importers are unchanged; they are
  now `_shim("webrtc")` where `def _shim(name: str) -> str` reads `Path(__file__).with_name(f"shim_{name}.js")`
  (UTF-8). `CURSOR_HIDE_CSS` and `HOLD_HTML` stay in Python (seat-only, not shared).

- [ ] **Step 1: Write the failing test** in `agent/tests/test_packaging.py`:

```python
def test_shim_files_are_served_and_installed():
    shims = sorted(p.name for p in AGENT.glob("shim_*.js"))
    assert len(shims) == 10
    block = BACKEND_LIST.read_text().split("AGENT_UPDATE_FILES = [", 1)[1].split("]", 1)[0]
    served = set(re.findall(r'\("[^"]+", "([^"]+)"\)', block))
    sh = (AGENT / "enroll.sh").read_text()
    for name in shims:
        assert name in served, f"{name} not in AGENT_UPDATE_FILES"
        assert f'"{name} {name}"' in sh, f"{name} not installed by enroll.sh"
```

Also add `test_rendered_shims_unchanged` in `agent/tests/test_gateway.py`: before touching code, capture
`inject_title("<head></head>", "h<x")`, `inject_idle_watchdog("<head></head>", 900, 60, True)`,
`inject_favicon("<head></head>", 'a"</script>')`, and the ten constants into a golden dict written to
`agent/tests/data/shims_golden.json` (generate once from the current code, commit it); the test asserts equality.

- [ ] **Step 2: Run** `cd agent && ../backend/.venv/bin/python -m pytest tests/test_packaging.py -q` → FAIL
  (no shim files). Golden test passes (generated from current code).
- [ ] **Step 3: Move strings to files.** Copy each string verbatim; in templates replace `%s`/`%d` with the
  placeholders (`inject_title`: `__STYX_TITLE__` ← `json.dumps(hostname).replace("<","\\u003c")`,
  `__STYX_VIS_GRACE_MS__` ← `str(VIS_GRACE_MS)`; idle: `__STYX_IDLE_T__`, `__STYX_IDLE_LEAD__`; favicon:
  `__STYX_ICON_HREF__`). Replace substitutions with `.replace(...)`. Files end without a trailing newline
  (the golden test catches it). `.gitattributes`: `agent/shim_*.js text eol=lf`. Append `("shim_x.js",
  "shim_x.js")` pairs to `AGENT_UPDATE_FILES` and `"shim_x.js shim_x.js"` to the enroll.sh loop.
- [ ] **Step 4: Run** agent suite (`cd agent && ../backend/.venv/bin/python -m pytest tests -q`) and backend
  suite → all PASS, including node-driven `test_*_js.py`.
- [ ] **Step 5: Commit** `refactor(agent): move injected JS shims to shared files` (+ trailers).

---

### Task 2: Workspace skeleton, config, platform seams, CI

**Files:**
- Create: `agent-rs/Cargo.toml`, `agent-rs/.gitignore` (`/target`), `agent-rs/crates/styx-core/Cargo.toml`
  (feature `test-util = []`), `src/lib.rs`, `src/fsutil.rs`, `src/config.rs`, `src/platform.rs`,
  `src/testing.rs` (`#[cfg(any(test, feature = "test-util"))]`), `agent-rs/bins/styx-agent/Cargo.toml`,
  `bins/styx-agent/src/main.rs`
- Modify: `.github/workflows/ci.yml` (new job), `docs/build/testing.md` (row + commands), `agent-rs/README.md`
- Test: unit tests in `fsutil.rs`, `config.rs`; `bins/styx-agent/tests/cli.rs`

**Interfaces:**
- Produces:
  - `fsutil::write_atomic(path: &Path, data: &[u8]) -> io::Result<()>` (write `<name>.tmp`, rename over;
    on unix set mode `0o600` when `private` variant used) and `fsutil::write_atomic_private(path, data)`.
  - `fsutil::now_unix() -> f64`.
  - `config::Config { server: String, agent_token: String, workstation_id: String, port: u16,
    selkies_user: String, selkies_password: String, mode: String /*default "mirror"*/, stream_settings: Value
    /*default {}*/, install_dir: PathBuf, ca_pin: String, server_cert: String, #[serde(flatten)] extra:
    Map<String, Value> }` with `Config::load(path) -> Result<Config, ConfigError>` and
    `Config::save(&self, path) -> io::Result<()>` (pretty JSON, `write_atomic_private`, unknown keys kept).
    `ConfigError::Missing(PathBuf)` displays `Config missing at <path> — re-run enrollment.`
  - `config::Config::state_dir(&self) -> &Path` (= `install_dir`).
  - `platform.rs` (the seams P1c implements):

```rust
pub struct HostInfo { pub hostname: String, pub os_info: Value, pub gpu_info: Value }
pub struct EngineSpec { pub program: PathBuf, pub args: Vec<String>, pub env: BTreeMap<String, String> }

pub trait EngineProcess: Send {
    fn id(&self) -> Option<u32>;
    fn try_wait(&mut self) -> io::Result<Option<i32>>;   // Some(code) once exited
    fn request_stop(&mut self) -> io::Result<()>;          // graceful (Windows: CTRL_BREAK/close)
    fn kill(&mut self) -> io::Result<()>;
}
impl EngineProcess for std::process::Child { /* request_stop = kill */ }

pub trait Platform: Send + Sync + 'static {
    fn platform(&self) -> &'static str;          // "linux" | "windows" (register + health)
    fn display_server(&self) -> &'static str;    // "console" on Windows
    fn host_info(&self) -> HostInfo;
    fn default_config_path(&self) -> PathBuf;
    fn hw_encoders(&self) -> Vec<String>;        // probed, ordered, e.g. ["av1enc","h265enc"]
    fn engine_id(&self) -> String;               // health.engine
    fn decorate_engine(&self, spec: &mut EngineSpec); // program path, web root, audio, OS env (SystemRoot…)
    fn spawn_engine(&self, spec: &EngineSpec, log: &Path) -> io::Result<Box<dyn EngineProcess>>;
    fn files_dir(&self) -> Option<PathBuf>;      // resolved per request (Windows: console user's Downloads)
    fn health_extra(&self) -> Map<String, Value>; // merged last into health (privacy, seat_shell="console", …)
    fn stream_active(&self, _active: bool) {}    // gateway calls on active_connections 0→1 / 1→0
    fn launch_updater(&self, config: &Path, target: &str) -> io::Result<()>; // outside own process tree
    fn updater_running(&self) -> bool;
}
```

  - `testing::FakePlatform` (feature `test-util`): `FakePlatform::new(files_dir: Option<PathBuf>)`,
    `spawn_engine` returns a `FakeProcess` whose `FakeProcessHandle { alive: Arc<AtomicBool> }` is retrievable
    via `FakePlatform::last_engine() -> Option<FakeProcessHandle>`; records `stream_active` calls
    (`stream_events() -> Vec<bool>`), `launch_updater` targets (`updater_targets() -> Vec<String>`), spawn count
    (`spawns() -> usize`). `platform()` = `"linux"`, `display_server()` = `"virtual"`.
  - Bin: `styx-agent --version` prints `styx-agent 0.1.0`; unknown command prints
    `Unknown command: <c> (expected run|status|update)` and exits 2.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn config_roundtrip_keeps_unknown_keys() {
    // write {"server":"https://p","agent_token":"t",…,"seat_socket_index":3}; load; save; reload
    assert_eq!(c2.extra["seat_socket_index"], json!(3));
    assert!(!dir.path().join("config.json.tmp").exists());
}
#[test] fn config_missing_message() {
    let e = Config::load(&p).unwrap_err();
    assert_eq!(e.to_string(), format!("Config missing at {} — re-run enrollment.", p.display()));
}
#[cfg(unix)] #[test] fn config_save_is_owner_only() { assert_eq!(mode & 0o777, 0o600); }
// bins/styx-agent/tests/cli.rs (env!("CARGO_BIN_EXE_styx-agent"))
#[test] fn version_flag() { assert_eq!(stdout, "styx-agent 0.1.0\n"); }
#[test] fn unknown_command_exits_2() { assert_eq!(status.code(), Some(2)); }
```

- [ ] **Step 2: Run** `cd agent-rs && cargo test` → FAIL (does not compile).
- [ ] **Step 3: Implement** the files above. CI job in `.github/workflows/ci.yml`:

```yaml
  agent-rs:
    strategy:
      fail-fast: false
      matrix: { os: [ubuntu-latest, windows-latest] }
    runs-on: ${{ matrix.os }}
    defaults: { run: { working-directory: agent-rs } }
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with: { components: "rustfmt, clippy" }
      - uses: Swatinem/rust-cache@v2
        with: { workspaces: agent-rs }
      - run: cargo fmt --check
      - run: cargo clippy --all-targets --all-features -- -D warnings
      - run: cargo test --all-features
```

  `.gitlab-ci.yml` runs no agent tests today, so it is not changed. `docs/build/testing.md`: add row
  `| Agent (Rust) | cargo test | agent-rs/ | yes (ubuntu + windows) |` and the three commands.
- [ ] **Step 4: Run** `cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-features` → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): workspace skeleton, config and platform seams` (+ trailers).

---

### Task 3: Settings diff, restart plan, engine spec

**Files:**
- Create: `crates/styx-core/src/settings.rs`, `crates/styx-core/src/engine_spec.rs`
- Test: unit tests in both files

**Interfaces:**
- Consumes: `Config`, `EngineSpec`, `Platform` (Task 2).
- Produces (`settings.rs`):
  - `enum RestartKey { Engine, Gateway }` (serde `"selkies"`/`"gateway"`);
    `struct Pending { old: Value, keys: Vec<RestartKey> }`.
  - `json_eq(a: &Value, b: &Value) -> bool` (numbers by `as_f64` value, recursive).
  - `restart_keys(old: &Value, new: &Value) -> Vec<RestartKey>` → always `[Engine, Gateway]`.
  - `must_apply_now(old, new) -> bool` over `IMMEDIATE_KEYS = ["idle_timeout_s","idle_warn_lead_s","idle_timeout_enabled"]` (missing ≠ present).
  - `merge_pending(p: Option<Pending>, old: &Value, new: &Value) -> Pending`.
  - `restart_plan(p: Option<Pending>, apply_now: bool, viewers: bool) -> (Vec<RestartKey>, Option<Pending>)`.
  - `disconnect_msg(reason: &Value) -> String`.
  - `transport_changed(old, new) -> bool` (caller deletes `<state_dir>/stream-mode`).
- Produces (`engine_spec.rs`):
  - `encoder_order(pref: Option<&str>, hw: &[String]) -> Vec<String>`; `nvenc_encoders(cc: &str) -> Vec<String>`
    (pure, used by P1c's probe).
  - `bitrate_arg(s: &Value) -> String` (`--video-bitrate=…`), `turn_env(turn: Option<&Value>) -> BTreeMap<String,String>`.
  - `read_stream_mode(state_dir: &Path) -> Option<String>`; `read_override(state_dir) -> Vec<String>`
    (`stream-override.json` `{"args":[…]}`).
  - `build_engine_spec(settings: &Value, port: u16, state_dir: &Path, platform: &dyn Platform) -> EngineSpec`:
    args/env per contract §8 (always rs-engine tail `--enable-sharing=false --raw-pointer-motion=false`,
    `--enable-basic-auth=false`, `--second-screen=false`, locked device flags, `SELKIES_RATE_CONTROL_MODE=cbr`,
    `SELKIES_AUDIO_ENABLED` left to `decorate_engine`), then `platform.decorate_engine(&mut spec)`, then
    override args appended last.

- [ ] **Step 1: Write failing tests** (one `#[test]` per vector row, named `v11_1_<n>`, `v11_3_*`, `v11_4_*`,
  `v11_5_*`, `v11_6_*`, `v11_14_builder_*`), e.g.:

```rust
#[test] fn v11_1_6() {
    let idle = merge_pending(None, &json!({}), &json!({"idle_timeout_s":5}));
    let (now, p) = restart_plan(Some(idle), true, true);
    assert_eq!(now, vec![RestartKey::Gateway]);
    assert_eq!(p.unwrap().keys, vec![RestartKey::Engine]);
}
#[test] fn v11_1_10() { assert_eq!(restart_plan(None, true, true), (vec![], None)); }
#[test] fn v11_1_11() { /* merged p.old == {"x":1}, keys unchanged */ }
#[test] fn numeric_settings_equal() { assert!(json_eq(&json!({"f":60}), &json!({"f":60.0}))); }
#[test] fn v11_3_unknown_reason() {
    assert_eq!(disconnect_msg(&json!("rm -rf")), "server requested client disconnect (unspecified); restarting gateway");
}
#[test] fn v11_4_hevc() { assert_eq!(encoder_order(Some("hevc"), &hw), ["h265enc","av1enc","h264enc"]); }
#[test] fn v11_4_nvenc() { assert_eq!(nvenc_encoders("12.0\n"), ["av1enc","h265enc"]); assert!(nvenc_encoders("").is_empty()); }
#[test] fn v11_5_low() { assert_eq!(bitrate_arg(&json!({"video_bitrate_kbps":800})), "--video-bitrate=800,800-800"); }
#[test] fn v11_5_zero_default() { assert_eq!(bitrate_arg(&json!({"bitrate_kbps":0})), "--video-bitrate=30000,1000-30000"); }
#[test] fn v11_6_empty() { let e = turn_env(None); assert_eq!(e["SELKIES_TURN_HOST"], ""); assert_eq!(e["SELKIES_TURN_SHARED_SECRET"], ""); }
#[test] fn v11_14_builder_file_overrides_portal() { /* stream-mode "webrtc", portal websockets → args contain "--mode=webrtc"; "junk" → portal value */ }
#[test] fn spec_override_appended_last() { /* stream-override.json {"args":["--framerate=30"]} → last arg */ }
#[test] fn spec_secrets_in_env_not_args() { /* turn generic secret only in env */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core settings engine_spec` → FAIL.
- [ ] **Step 3: Implement** per contract §3.4 and §8 (`_int_in` ranges: bitrate 500-200000 default 30000,
  CRF 5-50, paintover 5-50 default 12; non-numeric → default).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): settings restart plan and engine spec` (+ trailers).

---

### Task 4: Portal client, TLS pin, register helper

**Files:**
- Create: `crates/styx-core/src/portal/mod.rs`, `portal/client.rs`, `portal/types.rs`, `portal/enroll.rs`
- Test: unit tests in `enroll.rs`; `crates/styx-core/tests/portal_tls.rs`, `tests/support/mod.rs` (fake
  portal: axum app + `axum-server` rustls with an `rcgen` self-signed cert for SAN `portal.invalid`)

**Interfaces:**
- Consumes: `Config`, `Platform`, `HostInfo`.
- Produces:
  - `types.rs`: `HeartbeatRequest { status: String, last_error: Option<String>, health: Value }`;
    `HeartbeatResponse { state: String, #[serde(default)] stream_settings: Value, #[serde(default =
    "thirty")] heartbeat_interval_s: u64, #[serde(default)] disconnect_clients: bool,
    disconnect_reason: Option<String>, #[serde(default)] icon_etag: String, update: Option<UpdateTarget> }`,
    `UpdateTarget { version: String }`; `RegisterRequest { token, hostname, lan_ip, platform, display_server,
    gpu_info: Value, os_info: Value, agent_version, port: Option<u16> }`; `RegisterResponse { workstation_id,
    agent_token, subdomain, selkies_user, selkies_password, port: u16, stream_settings: Value,
    heartbeat_interval_s: u64 }`.
  - `client.rs`: `PortalClient::new(server: &str, token: &str, server_cert: Option<&Path>) -> Result<Self, PortalError>`;
    `PortalClient::from_config(cfg: &Config) -> Result<Self, PortalError>`;
    `async fn heartbeat(&self, req: &HeartbeatRequest) -> Result<HeartbeatResponse, PortalError>`;
    `async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, PortalError>`;
    `async fn get_bytes(&self, path: &str) -> Result<(Vec<u8>, String /*ctype*/, String /*etag*/), PortalError>`
    (ctype before `;`, etag without `W/` and quotes);
    `async fn download(&self, path_or_url: &str, dest: &Path, max_bytes: u64) -> Result<(), PortalError>`
    (streams to file; aborts with `PortalError::TooLarge` past `max_bytes`; absolute `http(s)://` used as-is,
    else `server + path`); `async fn deregister(&self) -> Result<(), PortalError>`.
  - `enum PortalError { Http(reqwest::Error), Status(u16), Decode(String), TooLarge, Io(io::Error), Tls(String) }`
    (thiserror). A body that fails to deserialize → `Decode`.
  - `enroll.rs`: `check_pin(cert_der: &[u8], pin: &str) -> bool` (empty pin → true; optional `sha256:` prefix,
    colons optional, case-insensitive); `lan_ip_toward(server: &str) -> String` (UDP connect to host:443, local
    addr; `""` on error); `async fn register(server: &str, server_cert: Option<&Path>, token: &str, port:
    Option<u16>, platform: &dyn Platform, agent_version: &str) -> Result<RegisterResponse, PortalError>`
    (POST `/api/enroll/register`, body `platform`/`display_server` from the trait, host info from `host_info()`).

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn pin_with_prefix_and_bare_hex() { assert!(check_pin(der, &format!("sha256:{colon_upper}"))); assert!(check_pin(der, &bare_lower)); assert!(!check_pin(der, "sha256:00")); assert!(check_pin(der, "")); }
// tests/portal_tls.rs — fake portal on https://127.0.0.1:<p>, cert SAN "portal.invalid"
#[tokio::test] async fn pinned_cert_ignores_hostname() { /* PortalClient::new(url, "t", Some(pem_path)).heartbeat(..) → Ok */ }
#[tokio::test] async fn other_cert_rejected() { /* pin a different rcgen cert → Err(PortalError::Http(_)) */ }
#[tokio::test] async fn heartbeat_headers() { /* fake records: user-agent == "styx-agent", authorization == "Bearer t", content-type json */ }
#[tokio::test] async fn heartbeat_bad_body_is_decode_error() { /* body "nope" → Decode; {"foo":1} → Decode */ }
#[tokio::test] async fn get_bytes_strips_etag() { /* ETag W/"abc" → "abc"; content-type "image/png; x" → "image/png" */ }
#[tokio::test] async fn register_sends_platform() { /* FakePlatform → body.platform == "linux", display_server == "virtual", agent_version == "0.1.0" */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util portal` → FAIL.
- [ ] **Step 3: Implement.** reqwest client per Global Constraints TLS rule, `.timeout(15 s)`,
  `.redirect(Policy::limited(10))`. If `pinned_cert_ignores_hostname` fails with an `UnknownIssuer`/
  `CaUsedAsEndEntity` webpki error, replace the pinned branch with `use_preconfigured_tls` and a
  `PinnedCertVerifier` (rustls `ServerCertVerifier`: accept iff end-entity DER == pinned DER; signatures via
  `rustls::crypto::verify_tls12_signature`/`verify_tls13_signature`) and note it in the commit body.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): portal client with CA pinning and register` (+ trailers).

---

### Task 5: Health payload, state files, favicon cache, update state

**Files:**
- Create: `crates/styx-core/src/health.rs`, `src/favicon.rs`, `src/update/mod.rs`, `src/update/state.rs`
- Test: unit tests in each

**Interfaces:**
- Consumes: `Config`, `Platform`, `fsutil`.
- Produces:
  - `health.rs`: `read_gw_state(path: &Path) -> Option<Value>`; `active_connections(gw: Option<&Value>, gateway_alive: bool) -> u64`
    (non-bool non-negative int only); `viewers_connected(gw: Option<&Value>) -> bool`;
    `idle_seconds(gw, alive, now: f64) -> Option<f64>`; `stream_starving_seconds(gw, alive, now) -> Option<f64>`;
    `struct TurnCounter { last_seen: u64 }` with `fn delta(&mut self, gw, alive) -> u64`;
    `transport(gw, settings: &Value) -> &'static str`;
    `struct HealthInput<'a> { cfg: &'a Config, agent_version: &'a str, engine_alive: bool, gateway_alive: bool, gw: Option<&'a Value>, turn_bytes: u64, update: Option<Value>, now: f64 }`;
    `health_payload(i: &HealthInput, p: &dyn Platform) -> Value` (all §3.2 keys: `mode`, `engine`=engine_id,
    `agent_version`, `dri_node:""`, `selkies_alive`, `gateway_alive`, `active_connections`, `idle_seconds`,
    `turn_bytes`, `transport`, `seat_shell`=cfg.mode, `seat_restarts:0`, `degraded:false`, `seat_x11:""`,
    `update`; then `health_extra()` entries overwrite);
    `write_state_ok(dir: &Path, state: &str)`, `write_state_err(dir, err: &str)`;
    `status_line(dir, now) -> (String, i32)` (§10 `status` texts; no-file hint says `styx-agent status`).
  - `favicon.rs`: `needs_sync(dir, etag: &str) -> bool`; `store(dir, fallback_etag: &str, fetched: Result<(Vec<u8>, String, String), String>) -> bool`
    (type allowlist, non-empty, ≤ 512 KiB, write type, bytes, etag last, atomic); `read(dir) -> Option<(Vec<u8>, String, String)>`;
    `async fn sync(client: &PortalClient, dir: &Path, etag: &str) -> bool`.
  - `update/state.rs`: `enum UpdateStatus { Updating, Ok, Failed, RolledBack }` (snake_case);
    `struct UpdateState { state, from: String, to: String, error: Option<String>, at: f64 }`;
    `UPDATE_STATE_FILE = "update-state.json"`; `read(dir) -> Option<UpdateState>`; `write(dir, &UpdateState) -> io::Result<()>`
    (error truncated to 500 chars); `report(dir) -> Option<Value>` (raw file JSON); `confirm(dir, version: &str) -> bool`.

- [ ] **Step 1: Write failing tests** — every §11.15, §11.16, §11.17 `confirm`/`report` row, e.g.:

```rust
#[test] fn v11_15_active_bool_rejected() { assert_eq!(active_connections(Some(&json!({"active_connections":true})), true), 0); }
#[test] fn v11_15_active_negative() { assert_eq!(active_connections(Some(&json!({"active_connections":-3})), true), 0); }
#[test] fn v11_15_idle_future_clamps() { assert_eq!(idle_seconds(Some(&json!({"last_input_ts": now+50.0})), true, now), Some(0.0)); }
#[test] fn v11_15_turn_sequence() { /* 500→500, 800→300, 100→100, -1/true/missing/dead→0 with last unchanged */ }
#[test] fn v11_16_store_and_read() { assert!(store(d, "e1", Ok((b"PNGDATA".to_vec(),"image/png".into(),"e1".into())))); assert_eq!(read(d).unwrap().0, b"PNGDATA"); assert!(no_tmp_files(d)); }
#[test] fn v11_16_same_etag_no_sync() { assert!(!needs_sync(d, "e1")); assert!(!needs_sync(d, "")); }
#[test] fn v11_16_reject_type_and_size() { /* text/html, 512*1024+1 → false, nothing stored */ }
#[test] fn v11_17_confirm() { /* updating to 0.9.31: confirm("0.9.30") false & unchanged; confirm("0.9.31") → state ok */ }
#[test] fn v11_17_report_none() { assert!(report(empty).is_none()); }
#[test] fn health_extra_overrides() { /* FakePlatform extra {"seat_shell":"console","privacy":"ok"} wins */ }
#[test] fn status_line_ok_and_failed() { /* (".. — ok", 0) and (".. — FAILED: boom", 1) */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util health favicon update::state` → FAIL.
- [ ] **Step 3: Implement** per contract §3.2, §4.7, §5.8, §9.3, §9.6, §10.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): health payload, favicon cache, update state` (+ trailers).

---

### Task 6: Gateway pure logic

**Files:**
- Create: `crates/styx-core/src/gateway/mod.rs` (module decls only here), `gateway/config.rs`, `gateway/auth.rs`,
  `gateway/activity.rs`, `gateway/viewers.rs`, `gateway/turn.rs`, `gateway/gw_state.rs`, `gateway/headers.rs`
- Test: unit tests in each

**Interfaces:**
- Consumes: `Config`, `fsutil`.
- Produces:
  - `config.rs`: `enum Transport { WebSockets, WebRtc }`;
    `struct Timing { busy_hold: Duration /*300 s*/, connect_quiet: Duration /*5 s*/, ws_heartbeat: Duration /*6 s*/, grace: Duration /*60 s*/, stall_rearm: Duration /*2 s*/, state_flush: Duration /*5 s*/ }` + `Default`;
    `struct GatewayConfig { listen: SocketAddr, upstream_port: u16, user: String, password: String, state_path: PathBuf, icon_dir: PathBuf, hostname: String, idle_timeout_s: u64, idle_warn_s: u64, idle_enabled: bool, transport: Transport, max_session_s: u64, webrtc_off: bool, timing: Timing }`;
    `GatewayConfig::from_settings(cfg: &Config, upstream_port: u16, hostname: &str) -> GatewayConfig`
    (listen `0.0.0.0:<cfg.port>`, state `<state_dir>/gw_state.json`, §4.1 mapping, null-hardening per Global Constraints);
    `fn idle_active(&self) -> bool`; `fn hold(&self) -> Duration` (idle timeout if active else busy_hold).
  - `auth.rs`: `check_auth(header: Option<&str>, user: &str, password: &str) -> bool` (exact `Basic `, strict
    base64, `subtle::ConstantTimeEq`); `same_origin(origin: Option<&str>, host: Option<&str>) -> bool`.
  - `activity.rs`: `enum Msg<'a> { Text(&'a str), Binary(&'a [u8]) }`; `is_activity(&Msg) -> bool`;
    `is_bare_motion(&Msg) -> bool`; `is_frame(&[u8]) -> bool` (first byte ≠ 0x01); `struct StallClock`
    (`new(now: f64)`, `tick(&mut self, m: &Msg, now: f64) -> Option<f64>`, port of `agent/viewers.py:94`).
  - `viewers.rs`: `MAX_VID = 64`; `split_vid(qs: &str, fallback: &str) -> (String, String)`;
    `split_sub(qs: &str) -> (String, Option<String>)`; `is_shared(qs: &str) -> bool`;
    `struct Viewers` with `attach(&mut self, vid: &str, sock: u64, shared: bool, now: f64)`,
    `detach(&mut self, vid: &str, sock: u64, now: f64)`, `mark_input(&mut self, vid: &str, now: f64)`,
    `busy(&self, vid: &str, now: f64, hold: f64) -> bool`, `has_live_owner(&self, owner: &str) -> bool`,
    `session_start(&mut self, vid: &str, now: f64, grace: f64) -> f64` (first-open time kept while the vid
    has sockets or left < grace ago; used for WS max-session), `mark_ended(&mut self, vid)`, `is_ended(&self, vid, now, grace) -> bool`.
  - `turn.rs`: `MAX_RELAY = 10_000_000_000_000`, `MAX_RELAY_BPS = 250e6`, `RELAY_SLACK_B = 10_000_000`;
    `parse_relay(v: &Value) -> Option<u64>`; `struct RelayCounter { last: u64, ts: f64 }`;
    `credit(total: &mut u64, c: &mut RelayCounter, relay: u64, now: f64)`.
  - `gw_state.rs`: `struct GwState { turn_bytes_total: u64, transport: String, active_connections: u64, last_input_ts: f64, stream_starving: bool, starving_since: f64, ts: f64 }`;
    `fn write(&self, path: &Path)` (atomic, errors ignored); `kill_path(state: &Path) -> PathBuf` (`.kill` appended);
    `write_stream_mode(state: &Path, mode: &str)`.
  - `headers.rs`: `HOP: [&str; 9]` (§4.4); `is_hop(name: &str) -> bool`; `relative_location(loc: &str, req_path: &str) -> String`.

- [ ] **Step 1: Write failing tests** — every row of §11.7, §11.8, §11.10, §11.11, §11.13 (unit part), plus:

```rust
#[test] fn v11_7_auth_rows() { assert!(check_auth(Some(&basic("styx:pw")), "styx", "pw")); for h in [basic("styx:wrong"), "".into(), "Bearer abc".into(), "Basic !!notb64!!".into()] { assert!(!check_auth(Some(&h), "styx", "pw")); } assert!(!check_auth(None, "styx", "pw")); }
#[test] fn v11_7_origin_rows() { assert!(same_origin(Some("https://g.example"), Some("g.example"))); assert!(!same_origin(Some("https://g.example:8080"), Some("g.example"))); /* all 7 rows */ }
#[test] fn v11_10_stall_clock() { /* exact sequence from §11.10 */ }
#[test] fn v11_11_split_sub() { assert_eq!(split_sub("x=1&styx_sub=A%201&y=2"), ("x=1&y=2".into(), Some("A 1".into()))); assert_eq!(split_sub("styx_sub="), ("".into(), Some("".into()))); }
#[test] fn v11_11_split_vid_truncates() { assert_eq!(split_vid(&format!("styx_vid={}", "a".repeat(80)), "fb").1.len(), 64); }
#[test] fn v11_13_credit_sequence() { /* 96,246,246,198,300 → totals 96,246,246,246,300 */ }
#[test] fn v11_13_cap() { /* 1e12 after 1 s → ≤ 250e6/8 + 1e7; +5_000_000 after 10 s → exactly +5_000_000 */ }
#[test] fn gateway_config_null_idle_disables() { let g = from(json!({"idle_timeout_s":null,"idle_warn_lead_s":null,"idle_timeout_enabled":true})); assert_eq!((g.idle_timeout_s, g.idle_warn_s, g.idle_active()), (0, 60, false)); }
#[test] fn gateway_config_max_session_null_is_zero() { assert_eq!(from(json!({"max_session_s":null})).max_session_s, 0); }
#[test] fn relative_location_rows() { assert_eq!(relative_location("/api/files/dir/", "/api/files/dir"), "dir/"); assert_eq!(relative_location("//x/y", "/a"), "//x/y"); assert_eq!(relative_location("https://x/", "/a"), "https://x/"); assert_eq!(relative_location("/a/x?q=1", "/a/b/c"), "../x?q=1"); }
#[test] fn busy_rules() { /* other non-shared vid with input < hold → busy; same vid never; shared never blocks; last_input 0 never blocks */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core gateway::` → FAIL.
- [ ] **Step 3: Implement** per contract §4.2, §4.4, §5.1-5.2, §5.5, §5.8, §5.10. `relative_location` is
  POSIX `relpath(path, dirname(req_path) or "/")` keeping a trailing `/` and the `?query`.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): gateway auth, viewers, activity and turn accounting` (+ trailers).

---

### Task 7: Gateway HTTP (router, proxy, index + shims, files, favicon, gamemode, switch)

**Files:**
- Create: `crates/styx-core/src/gateway/server.rs`, `gateway/proxy.rs`, `gateway/index.rs`, `gateway/files.rs`,
  `gateway/misc.rs` (favicon, gamemode, `/api/switch` hook)
- Modify: `gateway/mod.rs` (re-exports)
- Test: `crates/styx-core/tests/gateway_http.rs`; `tests/support/mod.rs` gains `fake_engine()` (axum on
  127.0.0.1:0: `/` → `<html><head></head><body>x</body></html>`, `/api/files/dir` → 301 `/api/files/dir/`,
  `/cookies` → two `Set-Cookie`, `/echo-headers` → JSON of received headers, `POST /api/switch` → status from
  a shared `AtomicU16`, `/api/websockets` WS echo that also sends binary frames `[0x00, …]` on `START_VIDEO`)

**Interfaces:**
- Consumes: Task 6 types, `Platform::files_dir`, `favicon::read`.
- Produces:
  - `struct GatewayHandle { cancel: CancellationToken, join: JoinHandle<()> }` with `fn alive(&self) -> bool`
    and `async fn stop(self)` (cancel, await join, so the port is free).
  - `async fn spawn_gateway(cfg: GatewayConfig, platform: Arc<dyn Platform>) -> io::Result<GatewayHandle>`
    (binds before returning; every connection task also watches `cancel`, so `stop` drops all sockets).
  - `struct Shared` (in `server.rs`): `cfg`, `platform`, `Mutex<GwRuntime>` (viewers, counters, `GwState`),
    `fn write_state(&self)`; used by Tasks 8-9.
  - `index.rs`: shim constants via `include_str!`; `fn inject(html: &str, cfg: &GatewayConfig, icon_etag: Option<&str>) -> String`
    applying, in order: title, favicon (if icon), idle (if `idle_active`, lead = `max(1, min(warn, T/2))`), webrtc,
    gamemode, codecpref + codec_auto, touch scroll, refit. `</head>` absent → title/favicon/idle prepended, rest skipped.
  - Routes (§4.3 order): `/api/websockets|/websockets|/websocket` (non-upgrade GET → forward to
    `/api/websockets?qs`; upgrade → Task 8 handler stub returning 501 until Task 8),
    `/api/webrtc/signaling/` (Task 9 stub 501), `POST /styx/activity` & `/styx/refit` (Task 9 stub 204),
    `POST /styx/gamemode`, `GET /`, `GET /styx-favicon`, `GET|HEAD /files`, `/files/{*path}`, fallback proxy.
    Auth middleware on every route: 401, empty body, `WWW-Authenticate: Basic realm="styx"`.

- [ ] **Step 1: Write failing tests** (`tests/gateway_http.rs`, each spins fake engine + `spawn_gateway` on port 0):

```rust
#[tokio::test] async fn unauthenticated_is_401() { assert_eq!(r.status(), 401); assert_eq!(r.headers()["www-authenticate"], "Basic realm=\"styx\""); }
#[tokio::test] async fn proxy_strips_auth_and_accept_encoding() { /* /echo-headers: no authorization, no accept-encoding, cookie passes */ }
#[tokio::test] async fn proxy_keeps_repeated_set_cookie() { assert_eq!(r.headers().get_all("set-cookie").iter().count(), 2); }
#[tokio::test] async fn redirect_location_made_relative() { assert_eq!(r.headers()["location"], "dir/"); }
#[tokio::test] async fn upstream_down_is_502() { assert_eq!((r.status(), body), (502, "stream backend unavailable")); }
#[tokio::test] async fn index_injects_refit_always() { assert!(b.contains("id=\"styx-refit\"") && b.contains("id=\"styx-webrtc\"") && !b.contains("styx-lockcursor")); }
#[tokio::test] async fn index_title_escaped() { /* hostname "h<x" → "\\u003c" present, no raw "h<x" in script */ }
#[tokio::test] async fn v11_12_idle_shim() { /* idle 900/60 enabled → contains "900" & "60"; 100/90 → LEAD 50; disabled/0 → absent */ }
#[tokio::test] async fn shims_match_python_files() { /* each embedded shim == fs::read_to_string("../../../agent/shim_x.js") */ }
#[tokio::test] async fn favicon_route() { /* none → 404; cached → 200, content-type, cache-control no-cache, nosniff, CSP */ }
#[tokio::test] async fn files_listing_and_escape() { /* listing HTML exact prefix "<!doctype html><meta charset='utf-8'><title>Files</title>"; "../" → 403 */ }
#[tokio::test] async fn files_root_without_slash_redirects() { assert_eq!((r.status(), &r.headers()["location"]), (301, "files/")); }
#[tokio::test] async fn files_subdir_without_slash_redirects() { /* /files/sub → 301 "sub/" */ }
#[tokio::test] async fn files_none_is_404() { /* FakePlatform files_dir None */ }
#[tokio::test] async fn v11_14_switch_writes_mode() { /* 200 {"mode":"webrtc"} → stream-mode == "webrtc"; 409 or "bogus" → no file */ }
#[tokio::test] async fn gamemode_bad_size_400_and_origin_403() { }
#[tokio::test] async fn stop_frees_port() { /* stop(); bind same addr succeeds */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util --test gateway_http` → FAIL.
- [ ] **Step 3: Implement** per contract §4. Proxy: hyper-util legacy client, connect timeout 10 s, no total
  timeout, raw path+query forwarded unencoded, body streamed; error after headers → abort the connection.
  Index fetch: 15 s total, upstream non-200 → same status + body + `Location` only. Files: canonicalize base
  and target, reject target outside base (403), file → serve with `Content-Type` guessed from extension
  (small built-in table: html, txt, png, jpg, gif, svg, pdf, zip, json; else `application/octet-stream`).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): gateway HTTP routes, proxy and shim injection` (+ trailers).

---

### Task 8: Gateway stream WebSocket proxy

**Files:**
- Create: `crates/styx-core/src/gateway/ws.rs`
- Modify: `gateway/server.rs` (route upgrade to `ws::handle`)
- Test: `crates/styx-core/tests/gateway_ws.rs`

**Interfaces:**
- Consumes: `Shared`, Task 6 viewers/activity/gw_state, `Platform::stream_active`.
- Produces: `async fn handle(shared: Arc<Shared>, req: …) -> Response` (axum `WebSocketUpgrade` with
  `max_message_size(usize::MAX)`, no compression); upstream via tokio-tungstenite to
  `ws://127.0.0.1:<upstream_port>/api/websockets[?qs]`. Behaviour: same-origin 403; vid/sub/shared from query
  (styx_* stripped); sub-display without live owner → 4003 `no owner session`; busy → 4003
  `superseded: in use on another device` before upstream connect; upstream fail → 502; ping every
  `ws_heartbeat`, close if nothing received for 1.5×; text/binary pumped; first non-0x01 upstream binary →
  frame; activity/starvation/stall per §5.4-5.6; idle close 4001 `idle timeout`; WS max-session per Global
  Constraints; `stream_active(true)` on 0→1 and `(false)` on 1→0 (via `spawn_blocking`); state written on
  open/close/first frame/throttled input/re-arm.

- [ ] **Step 1: Write failing tests** (Timing shortened per test via `GatewayConfig.timing`):

```rust
#[tokio::test] async fn v11_9_busy_refused_4003() { /* A sends "m2,10,10,0,0"; B new vid → close 4003 reason "superseded: in use on another device"; A still echoes */ }
#[tokio::test] async fn v11_9_viewer_role_and_same_vid_ok() { }
#[tokio::test] async fn same_vid_reconnect_not_busy() { /* A open + input; second socket same styx_vid → accepted */ }
#[tokio::test] async fn v11_9_hold_expires() { /* busy_hold 0.2 s, A quiet 0.3 s → B accepted */ }
#[tokio::test] async fn v11_9_idle_per_tab() { /* idle 1 s, A silent, B "kd,65" every 0.2 s → A 4001 "idle timeout", B open */ }
#[tokio::test] async fn v11_9_connect_quiet() { /* connect_quiet 0.5: reconnect + immediate "r,1920x1080" does not renew hold */ }
#[tokio::test] async fn v11_9_sub_without_owner_4003() { /* styx_sub=unknown → 4003 "no owner session" */ }
#[tokio::test] async fn ws_max_session_closes_4001() { /* max_session_s 1 → 4001 "max-session" ≈1 s; reconnect same vid → 4001 "session ended" */ }
#[tokio::test] async fn starvation_state() { /* open, no frame → gw_state stream_starving true; after binary [0x00] → false; [0x01] alone keeps it true */ }
#[tokio::test] async fn styx_params_not_forwarded() { /* fake engine records query: "a=1" only */ }
#[tokio::test] async fn stream_active_transitions() { /* FakePlatform stream_events == [true, false] after one open/close */ }
#[tokio::test] async fn cross_origin_403() { }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util --test gateway_ws` → FAIL.
- [ ] **Step 3: Implement** per contract §4.5, §5.1-5.6.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): gateway stream websocket proxy` (+ trailers).

---

### Task 9: Gateway WebRTC signaling, beacons, session cuts

**Files:**
- Create: `crates/styx-core/src/gateway/webrtc.rs`
- Modify: `gateway/server.rs` (signaling, `/styx/activity`, `/styx/refit` routes)
- Test: `crates/styx-core/tests/gateway_webrtc.rs`

**Interfaces:**
- Consumes: `Shared`, `turn::credit`, `viewers`, `gw_state::kill_path`.
- Produces: `struct Session { opened: f64, last_activity: f64, socks: HashSet<u64>, gone_at: Option<f64>, dead: bool, relay: RelayCounter, subs: HashMap<String, RelayCounter> }`;
  `fn expired(s: &Session, now: f64, idle_s: Option<f64>, max_s: u64) -> Option<&'static str>` (`"idle"` first,
  then `"max-session"`); handlers `signaling`, `activity`, `refit`. Signaling: 426 without upgrade, 403 origin,
  409 `WebRTC is paused (TURN budget reached)` when `webrtc_off` (upstream not contacted), dead/busy → 4003/4001
  per §5.3, raw pump to `/api/webrtc/signaling/`; watcher closes all session sockets 4001 `<why>` and writes
  `<state>.kill` = why. `/styx/activity` body ≤ 4096 B, 204 always after origin check; `/styx/refit` 400
  `bad size` unless `0 < round(w*dpr), round(h*dpr) ≤ 20000`, else 204.

- [ ] **Step 1: Write failing tests**

```rust
#[tokio::test] async fn v11_9_webrtc_idle_4001_and_kill() { /* idle 1 s, no beacon → 4001 "idle"; read <state>.kill == "idle"; reconnect same sid → 4001 */ }
#[tokio::test] async fn v11_9_webrtc_max_session() { /* idle off, max 2 → closed ≈2 s, kill == "max-session" */ }
#[tokio::test] async fn v11_9_webrtc_paused_409() { /* body "WebRTC is paused (TURN budget reached)"; fake engine saw no signaling connect */ }
#[tokio::test] async fn v11_13_beacons_credit() { /* relay_bytes 96,246,246,198,300 → gw_state turn_bytes_total 96,246,246,246,300; unknown sid, -5, "x" → stays 300 */ }
#[tokio::test] async fn beacon_keeps_session_alive() { /* idle 1 s, beacons every 0.3 s for 2 s → still open */ }
#[tokio::test] async fn non_upgrade_426() { }
#[tokio::test] async fn refit_bad_size_400() { }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util --test gateway_webrtc` → FAIL.
- [ ] **Step 3: Implement** per contract §5.3-5.4, §5.7-5.9 (GRACE purge, sessions keyed by sid).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): gateway WebRTC signaling and session cuts` (+ trailers).

---

### Task 10: Engine supervisor

**Files:**
- Create: `crates/styx-core/src/supervisor.rs`
- Test: unit tests in the file (FakePlatform)

**Interfaces:**
- Consumes: `Platform::spawn_engine`, `build_engine_spec`, `gw_state::kill_path`.
- Produces:
  - `pick_free_port() -> io::Result<u16>`; `FRAME_START_TIMEOUT: Duration = 15 s`; `TERMINATE_GRACE = 10 s`.
  - `struct Supervisor` with `new(platform: Arc<dyn Platform>, state_dir: PathBuf, port: u16) -> Self`,
    `fn ensure_running(&mut self, settings: &Value, now: Instant)` (spawn when none, or when exited and
    `now ≥ next_start`; exit observed → `next_start = now + backoff`, backoff 2→4→…→60 s; first start
    immediate; builder/spawn error → `last_error = "engine setup failed: <e>"`; logs to
    `<state_dir>/logs/selkies.log`), `fn alive(&mut self) -> bool`, `fn reset_backoff(&mut self)`,
    `async fn terminate(&mut self, grace: Duration)` (request_stop, poll `try_wait` every 100 ms up to grace,
    then kill), `async fn restart(&mut self, now: Instant)` (terminate + mark `last_restart`),
    `fn watchdog_due(&self, starving_s: Option<f64>, engine_alive: bool, now: Instant) -> bool` (§5.6 rule),
    `fn take_kill_flag(gw_state: &Path) -> Option<String>` (read + delete; any error → None),
    `fn last_error(&self) -> Option<&str>`, `fn clear_error(&mut self)`.

- [ ] **Step 1: Write failing tests**

```rust
#[tokio::test] async fn first_start_immediate() { assert_eq!(fake.spawns(), 1); }
#[tokio::test] async fn backoff_doubles_to_60() { /* kill FakeProcess repeatedly; next_start deltas 2,4,8,16,32,60,60 */ }
#[tokio::test] async fn reset_backoff_after_healthy() { }
#[test] fn watchdog_rule() { /* None → false; 14.9 → false; 15 & alive & no restart → true; within 15 s of last restart → false; engine dead → false */ }
#[test] fn kill_flag_read_and_deleted() { /* "idle" → Some("idle"), file gone; missing → None */ }
#[tokio::test] async fn spawn_error_sets_last_error() { /* FakePlatform::fail_spawn → last_error starts "engine setup failed: " */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util supervisor` → FAIL.
- [ ] **Step 3: Implement** per contract §7 (non-blocking backoff per Global Constraints). FakePlatform gains
  `fail_spawn(bool)`.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): engine supervisor with backoff and starvation watchdog` (+ trailers).

---

### Task 11: Heartbeat loop and `run`/`status` subcommands

**Files:**
- Create: `crates/styx-core/src/agent.rs` (pass logic), `crates/styx-core/src/agent_run.rs` (outer loop,
  sleep, shutdown) — split to stay < 500 lines; `bins/styx-agent/src/dev_platform.rs` (`#[cfg(not(windows))]`)
- Modify: `bins/styx-agent/src/main.rs`
- Test: `crates/styx-core/tests/agent_loop.rs` (fake portal from `tests/support`, FakePlatform, fake engine)

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `pub const EXIT_REVOKED: i32 = 3;` `pub enum RunExit { Stopped, Revoked }`;
    `pub fn exit_code(r: &anyhow::Result<RunExit>) -> i32` (Stopped 0, Revoked 3, Err 1).
  - `struct LoopTiming { poll: Duration /*0.5 s*/, default_interval: Duration /*30 s*/ }` + `Default`.
  - `struct RunOptions { config_path: PathBuf, agent_version: &'static str, timing: LoopTiming }`.
  - `struct Agent` with `async fn new(platform: Arc<dyn Platform>, opts: RunOptions) -> anyhow::Result<Agent>`
    and `async fn pass(&mut self) -> PassOutcome` where `enum PassOutcome { Sleep(Duration), Immediate, Revoked }`;
    pass order = contract §3.1 (apply pending restart plan → supervise engine → respawn gateway via
    `spawn_gateway(GatewayConfig::from_settings(..))` → last_error → watchdog (fires → `Immediate`, no heartbeat)
    → heartbeat → §3.3 handling: state.json, revoked, `favicon::sync`, update trigger
    (`!updater_running()` → `launch_updater(config_path, version)`), `update::state::confirm`, disconnect
    (stop gateway), settings diff (save config, delete `stream-mode` if transport changed, merge pending,
    → `Immediate`), else interval = `heartbeat_interval_s`, backoff reset).
    Heartbeat `Err` (network or `Decode`) → `write_state_err`, `Sleep(current interval)`.
  - `async fn run(platform: Arc<dyn Platform>, opts: RunOptions, shutdown: CancellationToken) -> anyhow::Result<RunExit>`:
    loop `pass`; `Sleep(d)` waits in `poll` steps, returning early on shutdown, kill flag present, or
    deferred-apply ready (pending && !viewers); after sleep `take_kill_flag` → engine restart. Exit: stop gateway,
    terminate engine (grace 10 s).
  - Bin: `styx-agent run [--config <path>]`, `styx-agent status [--config <path>]` (prints `status_line`, exits
    with its code), `--version`; `DevPlatform` (Linux): `platform "linux"`, `display_server "virtual"`,
    hostname from `/proc/sys/kernel/hostname`, `os_info {"pretty_name": <os-release PRETTY_NAME>}`,
    `gpu_info {}`, `hw_encoders []`, `engine_id "selkies-rs 2.3.0"`, engine program `$STYX_ENGINE` or
    `selkies`, `files_dir $HOME/Downloads`, config `~/.config/styx-agent-rs/config.json` (never the Python
    agent's), `launch_updater` = copy `current_exe` to `$XDG_RUNTIME_DIR` (else `/tmp`) and spawn
    `<copy> update --config <cfg> --target <v>` detached, `updater_running` false. Ctrl-C/SIGTERM cancel `shutdown`.

- [ ] **Step 1: Write failing tests** (`tests/agent_loop.rs`; fake portal returns scripted heartbeat bodies
  and records requests):

```rust
#[tokio::test] async fn first_pass_spawns_and_heartbeats() { /* spawns == 1; portal saw health.agent_version "0.1.0", status "online" once gateway up; state.json ok:true */ }
#[tokio::test] async fn revoked_pass_returns_revoked() { assert!(matches!(agent.pass().await, PassOutcome::Revoked)); }
#[test] fn exit_code_revoked_is_3() { assert_eq!(exit_code(&Ok(RunExit::Revoked)), 3); }
#[tokio::test] async fn malformed_heartbeat_is_failed_pass() { /* body "garbage" → Sleep(30 s); state.json ok:false, error starts "bad heartbeat response"; next pass with valid body → ok */ }
#[tokio::test] async fn http_401_keeps_retrying() { /* 401 → Sleep, no exit */ }
#[tokio::test] async fn shutdown_interrupts_sleep() { /* run(); cancel after 100 ms during 30 s interval → returns Ok(Stopped) within 1 s */ }
#[tokio::test] async fn settings_change_is_immediate_and_saved() { /* new stream_settings → Immediate; config.json updated; next pass restarts gateway (no viewers) and engine */ }
#[tokio::test] async fn idle_key_change_restarts_gateway_only_with_viewers() { /* gw_state active_connections 1, idle_timeout_s change → gateway restarted, engine spawns unchanged, pending keeps Engine */ }
#[tokio::test] async fn transport_change_deletes_stream_mode() { }
#[tokio::test] async fn disconnect_clients_restarts_gateway() { }
#[tokio::test] async fn update_trigger_launches_updater_once() { /* hb update {"version":"0.2.0"} → updater_targets == ["0.2.0"] */ }
#[tokio::test] async fn confirm_after_update() { /* update-state updating to "0.1.0" → after pass state ok */ }
#[tokio::test] async fn kill_flag_restarts_engine() { }
#[tokio::test] async fn health_uses_platform_extra() { /* FakePlatform extra privacy:"ok" appears in posted health */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util --test agent_loop` → FAIL.
- [ ] **Step 3: Implement** per contract §3 and the Interfaces above.
- [ ] **Step 4: Run** full suite + clippy + fmt → PASS. Manual smoke on Linux:
  `STYX_ENGINE=/bin/sleep cargo run -p styx-agent -- run --config /tmp/x.json` with a missing config prints
  the missing-config line and exits 1.
- [ ] **Step 5: Commit** `feat(agent-rs): heartbeat loop and run/status commands` (+ trailers).

---

### Task 12: Updater core and `update` subcommand

**Files:**
- Create: `crates/styx-core/src/update/manifest.rs`, `update/runner.rs`, `update/dirswap.rs`
- Modify: `update/mod.rs`, `bins/styx-agent/src/main.rs` (`update` subcommand)
- Test: unit tests in `manifest.rs`, `dirswap.rs`; `crates/styx-core/tests/updater.rs` (fake portal serving
  manifest + files)

**Interfaces:**
- Consumes: `PortalClient::{get_json, download}`, `update::state`.
- Produces:
  - `manifest.rs`: `struct Manifest { version: String, files: Vec<ManifestFile>, #[serde(default)] deps: BTreeMap<String, String> }`;
    `struct ManifestFile { remote: String, local: String, sha256: String, size: u64, #[serde(default)] url: Option<String> }`;
    `fn source(&self) -> String` (`url` if present else `/api/enroll/<remote>`);
    `fn validate_local(local: &str) -> Result<(), String>` (non-empty, no `/`, `\`, `..`, not absolute);
    `fn verify(path: &Path, sha256_hex: &str, size: u64) -> Result<(), String>` → error text
    `sha256/size mismatch for <remote>` at the caller.
  - `runner.rs`: `struct GateTiming { timeout: Duration /*180 s*/, poll: Duration /*2 s*/ }` + `Default`;
    `struct StagedFile { local: String, path: PathBuf }`;

```rust
pub trait Installer: Send + Sync {
    fn install(&self, staged: &[StagedFile]) -> Result<(), String>; // swap + keep rollback material (Windows: MSI major upgrade, P1c)
    fn restart_agent(&self) -> Result<(), String>;                // Windows MSI: no-op (upgrade restarts the service)
    fn rollback(&self) -> Result<(), String>;                      // then caller calls restart_agent again
    fn diagnostics(&self) -> String;                               // appended to the rolled_back error
}
```

    `async fn run_update(client: &PortalClient, state_dir: &Path, from: &str, target: &str, installer: &dyn Installer, gate: GateTiming) -> Result<(), String>`:
    write `updating` → GET `/api/agent/update-manifest` → version ≠ target → `failed "manifest version X != T"`
    → deps non-empty → `failed "manifest deps not supported: <names>"` → validate every `local` → download each
    to `<state_dir>/.update-staging/` (cleared first, `max_bytes = size`) and verify → any error before install:
    remove staging, `failed "<msg>"` → `install` → remove staging → `restart_agent` → poll state file for `ok`
    every `gate.poll` until `gate.timeout` → ok: `Ok(())`; timeout: `rollback`, `restart_agent`,
    `rolled_back "new agent not healthy in 180 s: " + diagnostics()` (truncated to 500).
  - `dirswap.rs`: `KEEP_BACKUPS = 3`; `struct DirSwapInstaller { install_dir: PathBuf, from: String, restart: Box<dyn Fn() -> Result<(), String> + Send + Sync> }`
    implementing `Installer`: backup to `<install>/backups/<YYYYmmddHHMMSS>-<from>/`, prune to newest 3 by
    name, swap keeps unix mode bits of the existing file, rollback copies backup files back via `<name>.restore`
    + rename. Used by tests and the Linux `update` subcommand.
  - Bin: `styx-agent update --config <path> --target <v>` → `run_update` with `DirSwapInstaller` over the
    directory of `current_exe` (Linux dev only); exit 0 ok, 1 otherwise.

- [ ] **Step 1: Write failing tests** (§11.17 rows adapted):

```rust
#[tokio::test] async fn v11_17_happy_path() { /* manifest 0.2.0, sha/size match; restart closure flips state to ok → file swapped, one backup "<ts>-0.1.0" with old bytes, no staging, restarts == 1, state ok */ }
#[tokio::test] async fn v11_17_sha_mismatch() { /* Err contains "sha256"; installed untouched; state failed; restarts == 0 */ }
#[tokio::test] async fn v11_17_version_mismatch() { /* failed "manifest version 0.3.0 != 0.2.0" */ }
#[tokio::test] async fn v11_17_gate_timeout_rolls_back() { /* gate 0.3 s/0.05 s, nobody confirms → bytes == old, state rolled_back, error starts "new agent not healthy in 180 s: ", len ≤ 500, restarts == 2 */ }
#[test] fn v11_17_prune_backups() { /* five dirs 2026010100000{0..4}-0.9.n → keeps …02, …03, …04 */ }
#[cfg(unix)] #[test] fn v11_17_swap_keeps_exec_bit() { }
#[tokio::test] async fn manifest_url_preferred() { /* entry with url "/api/enroll/artifacts/styx-agent-0.2.0-x64.msi" → fake portal saw that path, not /api/enroll/<remote> */ }
#[tokio::test] async fn manifest_local_path_traversal_rejected() { /* local "../evil", "a/b", "a\\b", "" → failed, nothing outside staging */ }
#[tokio::test] async fn download_over_size_aborts() { /* body larger than size → failed, staging removed */ }
#[tokio::test] async fn deps_rejected() { /* deps {"x":"1"} → failed "manifest deps not supported: x" */ }
```

- [ ] **Step 2: Run** `cargo test -p styx-core --features test-util update` and `--test updater` → FAIL.
- [ ] **Step 3: Implement** per contract §9 and Interfaces above.
- [ ] **Step 4: Run** full `cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-features` → PASS.
- [ ] **Step 5: Commit** `feat(agent-rs): updater state machine and update command` (+ trailers).

---

## Self-review notes

- Spec coverage: config §1 (T2), portal §2 (T4), heartbeat §3 (T3, T11), gateway §4-5 (T6-T9), shims §6 (T1, T7),
  supervision §7 (T10), engine args §8 (T3), updates §9 (T5, T12), CLI §10 (T2, T11; `doctor`/`uninstall` → P1c),
  vectors §11 (per task, exclusions listed), §12 fixes (Global Constraints + Review Focus). CI (T2).
- Seams for P1c: `Platform`, `EngineProcess`, `Installer`, `PortalClient`, `register`, `check_pin`, `run`,
  `run_update`, `EXIT_REVOKED`.
