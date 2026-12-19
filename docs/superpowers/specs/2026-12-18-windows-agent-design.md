# Windows workstation agent (Rust): design

Status: approved 2026-12-18 (MSI installer and VM testing added at approval)
Scope: Windows agent, phase 1. macOS and the Linux migration are follow-up projects.

## Intent

Stream a Windows gaming PC (first target: `game01`, RTX 4090, dual-booted
beside its current Linux install) from a browser through Styx, with the same
selkies-class performance and features as the Linux agent: hardware AV1/HEVC/
H.264, audio + mic, two-way clipboard, file transfer, gamepads. The power comes
from selkies, not RDP. The primary use is **games**.

The Windows agent is written in **Rust** as the first OS module of a
cross-platform agent core. Targets cannot be expected to have Python. Later,
macOS gets its own module and the Linux agent migrates onto the same core
(separate projects).

## Goals

1. One-command enroll of a Windows 10/11 x64 machine to an existing portal; it
   shows up and behaves like a Linux workstation (status, health, takeover lock,
   idle cut, updates, settings push, per-user access).
2. Performance parity with the Linux agent on the same hardware (game01 dual
   boot is the A/B rig):
   - up to 120 fps (144 where the client display allows), NVENC AV1/HEVC/H.264;
   - LAN glass-to-glass latency 30-40 ms, measured with a repeatable test
     (see Verification), and no worse than Linux on game01 by more than 10%.
3. Feature parity: audio out (WASAPI loopback), mic in, clipboard both ways,
   file download from the gateway's files dir, keyboard/mouse incl. pointer lock
   and relative motion, XInput gamepads, websockets and WebRTC transports, TURN.
4. Works across lock screen, login screen, UAC prompts and reboots (agent runs
   as a SYSTEM service and follows the secure desktop).
5. **Privacy mode** during a stream: physical monitors dark, local keyboard and
   mouse ignored; on stream end, restore displays and lock the workstation.
6. Virtual monitor so a headless box streams, and the stream resolution can
   match the browser.

## Non-goals (phase 1)

- A second concurrent interactive session (RDP-style). Windows client editions
  allow one; Server/RDS sessions use the remote display adapter, not the GPU,
  and many games/anti-cheat refuse them. Privacy mode covers the real need.
- AMD AMF hardware encode. No AMD hardware to verify on; AMD machines stream
  with software encode until a phase 2 with borrowed/rented hardware.
- Intel QuickSync, ARM64 Windows.
- Blocking local game controllers (needs a filter driver). Ctrl+Alt+Del cannot
  be blocked by design; the agent follows the secure desktop instead.
- Code signing (MSI and binaries ship unsigned in phase 1).
- macOS, and migrating the Linux agent to Rust.

## Anti-goals (failure even if it works)

- Any regression for Linux workstations or the portal's Linux paths.
- Requiring Python or any runtime on the target.
- Owning a long-lived fork of selkies. Engine work goes upstream.
- Privacy mode that silently fails open: if displays cannot be blanked or input
  cannot be blocked, the viewer is told and the state is in health.
- Leaving the physical screen showing the desktop after a stream ends.

## Constraints and facts found

- **Upstream selkies 2.3 is Rust** (monorepo: `selkies`, `pixelflux`,
  `pcmflux`, `selkies-rtc`), MPL-2.0; x264/x265 behind the `gpl` feature.
  Styx already launches the 2.3 binary on Linux (`agent/engine_rs.py`).
- **Upstream Windows backend exists as open PR #758**
  (selkies-project/selkies, branch `contiora-dev/selkies@windows-streaming`):
  Windows.Graphics.Capture + D3D11 → NVENC zero-copy, software fallback,
  WASAPI loopback + mic, SendInput, Win32 clipboard, ViGEm gamepads,
  virtual-display/pen/USB drivers; reports the stock web client works. It has
  merge conflicts and is unverified by us. Maintainer's OS-neutral capturer
  design: issue #57.
- The browser↔engine wire protocol is OS-neutral (`crates/selkies/src/ws/protocol.rs`).
- Portal contract (from the Python agent; the Rust agent must match):
  - Enroll: `POST /api/enroll/register` with `token, hostname, lan_ip,
    display_server, gpu_info, os_info, agent_version, port`; returns
    `workstation_id, agent_token, subdomain, selkies_user, selkies_password,
    port, stream_settings, heartbeat_interval_s`. Trust via CA pin (sha256 of
    portal LAN cert), then only that cert is trusted, hostname check off.
  - Agent API, `Authorization: Bearer`, `User-Agent: styx-agent`, 15 s timeout:
    `POST /api/agent/heartbeat` (every `heartbeat_interval_s`, default 30),
    `GET /api/agent/icon`, `POST /api/agent/thumbnail`,
    `GET /api/agent/update-manifest`, `POST /api/agent/deregister`.
  - Health fields the backend uses: `agent_version, update, turn_bytes,
    active_connections, idle_seconds`. Other fields are informational.
  - Gateway on `0.0.0.0:<port>` (default 8443), plain HTTP, Basic auth
    (`styx:<selkies_password>`, constant-time compare) on every route,
    same-origin check on websocket upgrades. Routes: `/api/websockets`,
    `/websockets`, `/websocket`, `/api/webrtc/signaling/`, `/styx/activity`,
    `/styx/refit`, `/styx/gamemode`, `/` (index + injected JS shims),
    `/styx-favicon`, `/files[/*]`, catch-all proxy to the engine on a loopback
    port. Busy (4000-range) / idle (4001) close codes, viewer role, starvation
    restart after 15 s, `disconnect_clients` from heartbeat drops sockets.
  - Settings pushed in heartbeat `stream_settings` (encoder, framerate, bitrate,
    CRF, transport, TURN, idle, max session, …); stream keys restart the engine
    deferred until no viewers; idle keys restart only the gateway.
  - Updates: heartbeat returns `update:{version}`; manifest lists files with
    sha256 + size; swap, restart, confirm within 180 s or roll back; report
    `updating|ok|rolled_back|failed`.
- Backend Linux coupling to change: `curl | bash` enroll command,
  `AGENT_UPDATE_FILES` (Python file list), artifact names (`x86_64-linux-gnu`),
  `display_server ∈ {virtual,x11,wayland}`, `seat_*` settings not OS-gated,
  version parsed from `styx_agent.py`.
- Styx is GPL-2.0; shipping selkies (MPL-2.0) and x264 (GPL) binaries is compatible.

## Approaches considered

**Engine**
- (a) **Build on upstream PR #758**, contribute fixes upstream, pin Styx to a
  known-good commit until it merges. **Chosen.** Fastest path to parity; stays
  on upstream's road.
- (b) Own Windows engine fork inside Styx. Rejected: large codebase to maintain
  alone, contradicts the anti-goal.
- (c) Wait for upstream. Rejected: no control over timeline.

**Agent shell**
- (a) Python + pywin32. Rejected: targets cannot be expected to have Python.
- (b) Rust shell + Python shared code. Rejected for the same reason.
- (c) **Full Rust, cross-platform core + per-OS module. Chosen.** One binary,
  first-class Win32 access; Linux and macOS later reuse the core.

**Session model**
- (a) Separate RDP-style session. Rejected (see Non-goals).
- (b) **Console session + virtual monitor + privacy mode. Chosen.** The model
  Parsec/Sunshine use; full GPU, games and anti-cheat behave.

## Design

### Repository layout

New Cargo workspace `agent-rs/` in this repo (Python `agent/` untouched):

- `crates/styx-core` (OS-neutral): config, portal API client with CA pinning,
  heartbeat loop, settings diff → restart plan, health payload, gateway
  (HTTP + websocket proxy, auth, busy/idle/viewer logic, files, injected
  shims), updater state machine, engine supervisor (spawn, port file,
  starvation restart, kill flag).
- `crates/styx-win` (Windows-only): service, session/desktop following,
  engine launch into the console session, virtual display, privacy mode,
  GPU probe, OS info, installer helpers.
- `bins/styx-agent`: one executable; subcommands `service`, `run`
  (foreground debug), `status`, `doctor`, `uninstall`.

The injected JS shims currently embedded in `agent/gateway_html.py` move to
plain files shared by both agents, so there is one copy.

### Process model on Windows

1. `styx-agent service` runs as a Windows service (LocalSystem, auto start,
   restart on failure). It owns heartbeat, gateway, updater and supervision.
2. The selkies engine must run in the **active console session** to capture
   it. The service duplicates its SYSTEM token, sets the token's session id to
   the console session (`WTSGetActiveConsoleSessionId`), and starts the engine
   with `CreateProcessAsUser` on `winsta0\default`. Running as SYSTEM in the
   user's session lets the engine switch to the Winlogon/secure desktop.
3. Session changes (`WTS_SESSION_LOGON/LOGOFF/CONSOLE_CONNECT/LOCK/UNLOCK`)
   and desktop switches restart or retarget capture. Login screen, lock screen
   and UAC prompts are streamable and clickable.
4. The gateway stays in the service (session 0) and proxies to the engine's
   loopback port, the same as Linux.

### Engine

- Build selkies from the pinned PR #758 commit for
  `x86_64-pc-windows-msvc` in CI on a Windows runner; publish as portal
  artifact `selkies-<ver>-x86_64-pc-windows-msvc.zip` with sha256.
- Encoder order: NVENC AV1 → HEVC → H.264, then software. Probe NVENC on the
  GPU at start (same `encoder_order` rules as Linux: portal pick moves to the
  front only if the GPU supports it). AMD/Intel get software encode in phase 1.
- Same CLI/env contract as Linux 2.3 (`--port`, `--mode`, `--framerate`,
  `--encoder`, `--video-bitrate`, `SELKIES_*` env, TURN env). Linux-only flags
  (`--encode-dri`, `--wayland*`, pulse device) are not passed.
- Fixes needed to get there are made as PRs against upstream (rebase of
  #758 included if its author agrees). Styx carries at most a small patch
  series on top of a pinned commit, listed in `docs/upstream/`.

### Virtual display and privacy mode

- Virtual monitor: an indirect-display driver (from PR #758's bundle, or an
  already-signed community IDD driver; builder picks the one that installs
  without test-signing). Created at the browser's resolution on refit.
- Privacy mode (on by default, portal setting to disable):
  - Stream start: set display topology to virtual-only with
    `SetDisplayConfig` (physical outputs off); install a low-level
    keyboard/mouse hook that drops events without the injected flag.
  - Stream end (last viewer leaves, idle cut, disconnect, or agent crash
    recovery): restore the saved topology, remove the hook, `LockWorkStation`.
  - Failure to apply either part is reported to the viewer (toast via the
    existing shim channel) and in health (`privacy: ok|degraded|off`).
  - If the service restarts with a saved topology on disk, it restores it
    and locks before anything else.

### Gateway

Rust port of `agent/gateway*.py` behavior with the same routes, auth, close
codes, state file semantics and env-driven settings. The files route serves
the console user's `Downloads` folder (resolved per session). HTTP stack:
builder's call (tokio-based).

### Enrollment

- **MSI installer** (`styx-agent-<ver>-x64.msi`, WiX v5, built in CI) is the
  install unit: agent exe, engine, web client, drivers (ViGEm, virtual
  display), service (LocalSystem, auto start, restart on failure), firewall
  rule for the gateway port on private networks only, Add/Remove Programs
  entry whose uninstall deregisters. Install dir `%ProgramFiles%\Styx\Agent`,
  config `%ProgramData%\Styx\config.json` (ACL: SYSTEM + Administrators).
  Major-upgrade enabled, so a newer MSI replaces an older one in place.
- Enroll parameters are MSI properties: `msiexec /i styx-agent.msi
  STYX_SERVER=… STYX_TOKEN=… STYX_CA_PIN=… /qn`. A custom action runs
  `styx-agent enroll` (pin check, register, write config) before the service
  starts; failure aborts the install with the E-code in the MSI log.
- Portal serves `GET /api/enroll/script.ps1` and `GET /api/enroll/artifacts/
  styx-agent-<ver>-x64.msi`; the portal UI shows a PowerShell one-liner
  (elevated) for Windows next to the bash one for Linux. The script pins the
  CA, downloads the MSI, verifies its sha256, and runs msiexec with the
  properties above.
  The one-liner itself fetches `enroll.ps1` with the built-in `curl.exe`
  (Schannel) and `--pinnedpubkey`, the same pin as Linux. A PowerShell
  `ServerCertificateValidationCallback` scriptblock cannot be used: Windows
  PowerShell 5.1 runs it on a thread without a runspace (verified on Win 11). Admins can also download the MSI and run it by hand or
  push it with Intune/GPO using the same properties.
- Steps and error codes mirror `enroll.sh` (E01…), adapted.
- Unsigned in phase 1: document the SmartScreen/Defender prompt.

### Updates

- Same heartbeat trigger and manifest. The manifest becomes per-platform:
  the Windows entry is the MSI with sha256 + size.
- The service spawns a copied updater (`styx-agent update --target V` run
  from a temp copy), which downloads and verifies the new MSI, keeps the
  current MSI in `%ProgramData%\Styx\msi-cache`, runs the major upgrade
  silently, and waits 180 s for `ok`; otherwise it reinstalls the cached
  previous MSI and reports `rolled_back`. Config survives (lives in
  ProgramData, not the install dir).

### Portal / backend changes

- Add `platform` (`linux|windows`, default `linux`) to register request and
  workstation model (migration); allow `display_server = "console"` for
  Windows.
- Enroll command builder: per platform (bash or PowerShell).
- Artifacts and update manifest keyed by platform; Windows version read from
  a version file published with the Windows build, not `styx_agent.py`.
- OS-gate `seat_*` and `engine` (rs/py) settings to Linux; add `privacy_mode`
  setting for Windows. Frontend hides seat settings for Windows workstations
  and shows Windows OS info (`os_info.pretty_name` etc., same keys).
- Linux behavior unchanged; existing tests stay green.

## Phases

0. **Spike (throwaway, gate).** Install Windows on game01 (dual boot). Build
   PR #758, run it directly, connect the stock client on LAN, measure fps and
   latency vs the Linux agent on the same machine. Gate: within the Q8 bar or
   a clear path to it. If not, stop and re-plan before writing the agent.
1. **Windows agent.** Core + Windows module, enroll, portal changes, engine
   artifact build, MSI installer, secure desktop, virtual display, privacy mode, gamepads,
   audio/mic, clipboard, files, updates. Ships when the Verification list passes.
2. **Later.** AMF (needs AMD hardware), code signing, thumbnails from
   Windows, local controller blocking.
3. **Separate projects.** macOS module (ScreenCaptureKit → VideoToolbox,
   upstream along issue #57), Linux migration onto `styx-core`.

## Test machines

- **Windows VM** (Windows 11 x64): functional work and CI-like checks:
  MSI install/upgrade/uninstall, enroll, service, session following, lock/
  UAC, privacy-mode logic, updates/rollback, settings, gateway. Software
  encode unless the VM has GPU passthrough. Snapshots make clean-install
  runs repeatable.
- **game01** (dual boot, RTX 4090): NVENC, performance and latency gate,
  privacy mode on real monitors, games and gamepads.

## Verification (phase 1 done when)

- Latency: the existing `e2e/stream-ab` harness (`latency.mjs` input-to-
  presented-frame, `latstats.py`, `workload.html` shown on the host), n=100
  per input kind, ≥3 reps, Windows vs Linux (rs 2.3) on game01, same codec/
  fps/bitrate/LAN; baseline `RESULTS-2026-12-05-rs.md`. Its `/proc` CPU/RSS
  sampling needs a Windows equivalent. Results in `RESULTS-<date>-win.md`.
- 120 fps sustained for 10 min in a GPU-heavy game with no stream starving.
- Enroll from a clean Windows 11 install with the one-liner and with a
  hand-run MSI; both appear online. Uninstall from Add/Remove Programs
  deregisters and leaves no service, driver or firewall rule behind.
- Reboot → login screen streams; UAC prompt is clickable remotely.
- Privacy mode: physical monitors dark during stream; local keyboard/mouse
  ignored; workstation locked after disconnect; service kill mid-stream →
  restored and locked on restart.
- Settings push, takeover lock, idle cut, update + forced rollback all work.
- `agent-rs` passes `cargo fmt`, `clippy -D warnings`, and tests in CI
  (Windows runner); existing Linux CI unchanged and green.

## Calls made in writing this up (reviewer questions, settled)

- **Versioning:** the Windows agent has its own semver stream starting at
  `0.1.0`, set in `bins/styx-agent/Cargo.toml` and baked into the binary
  (`styx-agent --version`). CI publishes `styx-agent-windows.version` next to
  the artifact; the backend reads that. Update manifest is keyed by the
  heartbeating workstation's `platform`: same response shape, Windows `files`
  are `styx-agent-<ver>-x86_64-pc-windows-msvc.zip` and the engine zip.
- **Enroll script:** static `agent-rs/enroll.ps1` in the repo; backend adds
  `GET /api/enroll/script.ps1` serving it (same pattern as `enroll.sh`) and
  `build_enroll_command(platform)`. Portal enroll dialog gets a Linux/Windows
  toggle.
- **Toolchain:** `windows` crate (windows-rs) for Win32, `windows-service` for
  the service, MSVC stable Rust, GitHub `windows-latest` runner. Minimum OS:
  Windows 10 22H2 / Windows 11 x64 (needed by Windows.Graphics.Capture paths
  in PR #758).
- **Session following:** the service tracks the console session id
  (`WTSGetActiveConsoleSessionId`, re-read on every WTS notification).
  `CONSOLE_CONNECT/DISCONNECT`, `LOGON`, `LOGOFF` → restart the engine in the
  new console session. `LOCK/UNLOCK` and UAC → no restart: the engine runs as
  SYSTEM in that session and switches its capture/input thread to the input
  desktop (`OpenInputDesktop` + `SetThreadDesktop`) when it changes (polled per
  frame batch or on capture failure). If upstream #758 does not do this, it is
  our first upstream PR. If the console session id is `0xFFFFFFFF` (none, e.g.
  mid-switch), wait and retry each second; health reports `degraded`.
- **Privacy state persistence:** `%ProgramData%\Styx\privacy.json` (SYSTEM +
  Administrators ACL), written atomically (temp file + `MoveFileEx` replace)
  before topology changes, holding the saved display config. On service start:
  if present → restore it and `LockWorkStation`; if unreadable/corrupt → call
  `SetDisplayConfig(SDC_TOPOLOGY_EXTEND | SDC_APPLY)` / database default,
  lock, delete the file, log. Always fail to "locked", never to "showing".
- **Gateway stack:** tokio + axum + hyper (proxy) + tokio-tungstenite.
- **Virtual display:** prefer the signed `VirtualDrivers/Virtual-Display-Driver`
  (IddCx) if it installs without test-signing on Win 11; else PR #758's driver.
  Verified in phase 0.

## Left to the builder

- Rust crates (HTTP/WS stack, Win32 bindings, service framework).
- Which signed virtual-display driver.
- WiX authoring details (custom action ordering, driver install method).
- CI layout for the Windows runner and artifact publishing.
- Exact enroll error codes and messages.
- How shim JS files are packaged for both agents.
