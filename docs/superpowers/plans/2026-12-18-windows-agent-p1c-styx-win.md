# Windows platform crate, service, privacy mode and MSI (P1c-W) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** `styx-agent.exe` runs as a LocalSystem Windows service, enrolls via MSI/`enroll.ps1`, launches the selkies engine as SYSTEM in the console session, follows console-session changes, implements privacy mode with a Parsec virtual display, and self-updates via MSI major upgrade with rollback.

**Architecture:** New crate `agent-rs/crates/styx-win` (cfg(windows) body; it compiles to an empty lib elsewhere) implements `styx_core::platform::Platform`. `bins/styx-agent` selects `WinPlatform` on Windows and gains `service`, `enroll`, `deregister`, `privacy-hook` subcommands. WiX v5 MSI in `agent-rs/installer/`.

**Tech:** `windows` crate (pick the version selkies uses: grep `/home/user/vms/spike-src/selkies/Cargo.lock`), `windows-service` 0.8, WiX v5 (`dotnet tool install --global wix`).

**Spec:** `docs/superpowers/specs/2026-12-18-windows-agent-design.md` §Process model, §Virtual display and privacy mode, §Enrollment, §Updates. Contract: `docs/build/agent-contract.md`. Core seams: `agent-rs/crates/styx-core/src/platform.rs`, `update/runner.rs` (`Installer`), `portal/enroll.rs` (`register`), `config.rs`.

## Global Constraints

- Worktree `/home/user/code/remote-access-winportal`, branch `feat/windows-platform-portal`. One commit per task, never push. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` / `Claude-Session: https://claude.ai/code/session_011K7jrW2mU57FAs9deEZ82k`.
- Linux gate after each task: `cd agent-rs && cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-features` (PATH needs `$HOME/.cargo/bin`).
- Windows gate after each task, on the VM (`ssh -i ~/.ssh/id_ed25519 styx@192.168.122.141`, PowerShell; filter ssh noise with `grep -v -iE 'quantum|store now|pq.html'`): sync with `git archive HEAD agent-rs agent/shim_*.js` → scp → untar into `C:\spike\ars` (delete first), then the same three cargo commands (`$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`). CI runs `windows-latest`, so both must be clean.
- `styx-core` keeps `#![forbid(unsafe_code)]`. `styx-win` may use `unsafe` for Win32 calls; each block gets a `// SAFETY:` line.
- Files < 500 lines. Windows paths: config `%ProgramData%\Styx\config.json`, state dir `%ProgramData%\Styx` (the config's `state_dir()`), install `%ProgramFiles%\Styx\Agent\` with the engine in `engine\` and the web in the engine zip.
- Another agent edits the selkies engine and uses the VM in `C:\spike\selkies` and `C:\spike\dist`; don't touch those. The engine binary for your runtime tests: copy `C:\spike\dist\*` into `C:\spike\styx\engine\` at test time.
- Verification standard: claim only what you ran and saw. For runtime behaviour, give the command output or screenshot path (Read the image first).

## Review Focus

1. Service restart while a privacy session is active → physical topology restored and workstation locked before the engine starts.
2. Fast user switch or sign-out → engine restarts in the new console session within 5 s.
3. Engine stdout/stderr reach `%ProgramData%\Styx\logs\selkies.log` even though it runs in another session.
4. `%ProgramData%\Styx` is not readable by standard users (config holds the agent token).
5. MSI uninstall leaves no service, firewall rule or install dir and deregisters; a failed enroll aborts the install with the E-code in the MSI log.

---

### Task 1: Crate skeleton, host info, secure state dir

**Files:** `crates/styx-win/{Cargo.toml,src/lib.rs,src/host.rs,src/acl.rs}`, workspace `Cargo.toml`, `bins/styx-agent/src/main.rs`, `bins/styx-agent/tests/cli.rs` (remove the `#![cfg(not(windows))]` skip once `status`/arg parsing work on Windows; replace `/bin/sleep`-style paths with cfg'd equivalents).

- `pub struct WinPlatform { … }` implementing `Platform`. `platform()`="windows", `display_server()`="console". `default_config_path()` = `%ProgramData%\Styx\config.json` (`SHGetKnownFolderPath(FOLDERID_ProgramData)`).
- `host.rs`: `pub fn host_info() -> HostInfo`.
  - hostname: `GetComputerNameExW(ComputerNameDnsHostname)`.
  - `os_info`: from `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion` (`ProductName`, `DisplayVersion`, `CurrentBuild`, `UBR`). Keys match Linux: `pretty_name` = `"Windows 11 Pro 24H2 (build 26300.1)"`. The registry says "Windows 10" on 11, so call it 11 when build ≥ 22000; also `name`="Windows", `version_id`=DisplayVersion, `kernel`=build.
  - `gpu_info`: DXGI `EnumAdapters1` without software adapters, `{ "gpus":[{"name","vendor_id","vram_mb"}] }`. Check the Linux agent's `gpu_info` shape in `agent/` and mirror its keys.
- `hw_encoders()`: an NVIDIA adapter (vendor 0x10DE) → `["av1enc","h265enc","h264enc"]` (the engine demotes if unsupported); otherwise `[]`.
- `engine_id()`: `"rs"`.
- `acl.rs`: `pub fn secure_state_dir(dir: &Path) -> io::Result<()>`. Create the dir and apply a protected DACL via `ConvertStringSecurityDescriptorToSecurityDescriptorW("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")` + `SetNamedSecurityInfoW(…, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION)`. Call it at agent start and in `enroll`. Unit test (windows-only): create a temp dir, apply, read back with `GetNamedSecurityInfoW`, and assert the DACL is protected with 2 ACEs.
- In `fsutil.rs`, make `private=true` on non-unix rely on the dir ACL, with a doc comment (closes the security finding).
- `main.rs`: `platform()` returns `WinPlatform` on Windows. Commit `feat(agent-rs): styx-win platform skeleton, host info, secure state dir`.

### Task 2: Engine launch into the console session

**Files:** `crates/styx-win/src/launch.rs`, `src/session.rs`.

- `session.rs`: `pub fn console_session() -> Option<u32>` (`WTSGetActiveConsoleSessionId`, `0xFFFFFFFF` → None).
- `launch.rs`: `pub fn spawn_in_console(spec: &EngineSpec, log: &Path) -> io::Result<WinProcess>`.
  1. `OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS)` → `DuplicateTokenEx(…, SecurityImpersonation, TokenPrimary)`.
  2. `SetTokenInformation(TokenSessionId, console)`.
  3. Create the log file with `SECURITY_ATTRIBUTES{bInheritHandle:true}`, append mode.
  4. `STARTUPINFOW` with `lpDesktop = "winsta0\\default"`, `STARTF_USESTDHANDLES`, stdout = stderr = the log handle.
  5. Build a Unicode env block from `spec.env`, merged over the service's own env (`SystemRoot`, `PATH`, `TEMP`), sorted, double-NUL terminated.
  6. `CreateProcessAsUserW(token, program, cmdline (quote per MSVC rules), …, CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW | CREATE_SUSPENDED, env, cwd = program dir)`.
  7. Assign the process to a job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (held by `WinProcess`), so the engine dies with the service. Then resume the thread.
  - When running interactively (not as SYSTEM, i.e. `run` from a console for debugging), fall back to `std::process::Command` with the same env/stdout. Detect via the token user SID = LocalSystem.
- `WinProcess` implements `EngineProcess`. `try_wait` = `GetExitCodeProcess`, and additionally: if `console_session()` ≠ the session it was started in, `TerminateProcess` it and return `Some(-2)`. The supervisor then restarts it in the new session, so the core needs no change (doc comment says so). `request_stop`/`kill` = `TerminateProcess` (selkies has no graceful Ctrl event across sessions; `ponytail:` note).
- `decorate_engine`: `program` = `<install_dir>\engine\selkies.exe` (env override `STYX_ENGINE`), `env.SELKIES_WIN_CAPTURE="auto"`. Drop Linux-only args if `build_engine_spec` adds any (check `engine_spec.rs` for `--encode-dri`/wayland/pulse; filter them here).
- Test on VM: `PsExec64 -s -i 0` is not needed. Install a temporary service: `sc.exe create styx-test binPath= "C:\spike\styx\styx-agent.exe service --config C:\spike\styx\config.json"` after Task 3; until then test `spawn_in_console` through an `#[ignore]` integration test run with `PsExec64 -s` (session 0, like the service) that launches `cmd /c echo hi` and asserts the log contains `hi` and the child's session id (`ProcessIdToSessionId`) == console session.
- Commit `feat(styx-win): launch the engine as SYSTEM in the console session`.

### Task 3: Windows service + enroll/deregister subcommands

**Files:** `bins/styx-agent/src/service_win.rs`, `src/enroll.rs`, `main.rs`.

- `styx-agent service [--config p]`: `windows_service::service_dispatcher::start("StyxAgent", …)`. The handler maps Stop/Shutdown → cancel token. Report Running, then run the same `agent_run::run` as `run`. Log via `tracing` to `%ProgramData%\Styx\logs\agent.log` (rolling not needed; truncate at 10 MB on start, `ponytail:`).
- `styx-agent enroll --server URL --token T [--ca-pin sha256//…] [--port N]`:
  1. Secure the state dir.
  2. If `--ca-pin` is given, fetch the server's leaf cert and compare its SPKI pin. Check how `portal/pin.rs` and the Linux `enroll.sh` derive `server.crt`, and reuse the core functions.
  3. `register(…)`, then write config (`server`, `agent_token`, `install_dir` = exe dir, `port`, cert path).
  4. Exit codes and messages use the enroll.sh E-codes (E05 download, E06 register, …); mirror the table in `agent/enroll.sh`.
- `styx-agent deregister`: `POST` the agent deregister endpoint (see the backend `routers/agent.py`; Python `styx_agent.py uninstall` does the same), then delete config. Best effort: exit 0 even when the portal is unreachable (uninstall must not fail).
- VM test: `sc.exe create StyxAgent binPath= "\"C:\spike\styx\styx-agent.exe\" service" start= auto obj= LocalSystem`, start it with a config pointing at a portal.
  - Portal: the dev stack on the host. Ask nothing; run `cd /home/user/code/remote-access-winportal && docker compose up -d` only if it isn't already up (check `docker compose ps`).
  - Mint a Windows enroll token via the backend API (see `backend/tests/test_workstation_admin_api.py` for the admin flow), then run `styx-agent enroll` on the VM against `https://192.168.122.1:<port>`.
  - Assert in the portal API: the workstation is online with `platform=windows`; the engine is running in session 1 as SYSTEM (`Get-Process selkies -IncludeUserName`).
  - Through the portal stream URL in Playwright, screenshot the desktop.
  - If the portal dev stack can't be reached from the VM (firewall/Traefik host rules), document the exact blocker and fall back to the agent gateway directly (`https://<vm>:8443` via tunnel).
- Commit `feat(agent-rs): windows service, enroll and deregister commands`.

### Task 4: Parsec virtual display control

**Files:** `crates/styx-win/src/vdd.rs`.

- Protocol (verify against https://github.com/nomi-san/parsec-vdd `core/parsec-vdd.h` with a web fetch before coding):
  - Open the device via SetupDi on interface GUID `{00b41627-04c4-429e-a26e-0265cf50c8fa}`.
  - IOCTLs: ADD `0x0022e004` (out: index), REMOVE `0x0022a008` (in: index, ushort big-endian), UPDATE (keepalive) `0x0022a00c`, VERSION `0x0022e010`.
  - Displays vanish if UPDATE isn't sent at least every ~1 s.
- `pub struct Vdd` with `pub fn open() -> Result<Vdd, String>`, `add() -> Result<u32, String>`, `remove(idx)`. A keepalive thread sends UPDATE every 100 ms while any display is added. Drop removes all.
- Install on VM: `winget install --id Parsec.ParsecVDD -e --silent --accept-package-agreements --accept-source-agreements` (the engine agent may already have done it).
- Ignored integration test (VM): `add()` → within 3 s `EnumDisplayDevicesW` lists a device whose string contains `Parsec`; `remove` → gone.
- Commit `feat(styx-win): parsec virtual display control`.

### Task 5: Privacy mode

**Files:** `crates/styx-win/src/privacy.rs`, `src/topology.rs`, `bins/styx-agent/src/hook_win.rs`.

- `topology.rs`:
  - `pub fn snapshot() -> Result<Topology, String>`: `QueryDisplayConfig(QDC_ALL_PATHS)`, serde-serialisable paths+modes.
  - `pub fn virtual_only(parsec_device_substr) -> Result<(), String>`: activate only the Parsec path; `SetDisplayConfig(SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES)`.
  - `pub fn restore(&Topology)`: `SetDisplayConfig` with the saved arrays; fallback `SDC_TOPOLOGY_EXTEND`.
  - Upstream `crates/selkies-display-agent/src/win.rs` in `/home/user/vms/spike-src/selkies` has working CCD code; borrow patterns.
- `privacy.rs`: `pub struct Privacy` holds `Vdd`, the saved topology and the hook child.
  - `on_stream(active: bool)`, called from `Platform::stream_active`. Gated by the portal setting `privacy_mode` (default true; see how settings reach the platform: if they don't, add `fn apply_settings(&self, &Value)` with a default no-op to `Platform` and call it from where the agent applies settings).
  - Start:
    1. Save the topology to `%ProgramData%\Styx\privacy.json` (`fsutil` atomic write).
    2. `vdd.add()`.
    3. `virtual_only`.
    4. Spawn `styx-agent privacy-hook` in the console session via `launch::spawn_in_console` (SYSTEM).
  - End:
    1. Kill the hook.
    2. Restore the topology.
    3. `vdd.remove`.
    4. Lock: `WTSDisconnectSession` is wrong (it ends the console). Use `LockWorkStation` from a process in the user's session: spawn `rundll32.exe user32.dll,LockWorkStation` with `WTSQueryUserToken(console)` + `CreateProcessAsUserW` (`launch.rs` gets a `spawn_as_console_user` variant).
    5. Delete `privacy.json`.
  - `recover_on_start()`: if `privacy.json` exists → restore + lock + delete; called before the first engine spawn.
  - `health_extra` gets `privacy: "ok"|"degraded"|"off"`. A step failure → degraded + a `tracing::warn!`.
- `hook_win.rs` (`privacy-hook` subcommand):
  - `SetWindowsHookExW(WH_KEYBOARD_LL)` and `WH_MOUSE_LL`; return 1 (swallow) when `flags & LLKHF_INJECTED == 0` / `LLMHF_INJECTED == 0`; message loop.
  - Exits when stdin closes or the parent process dies (open the parent handle, `MsgWaitForMultipleObjects`).
- VM tests:
  1. Start a stream (Playwright to the gateway); the VM console screenshot (`vmkey.sh`) shows black/no QXL output while the stream shows the desktop on the Parsec display.
  2. `virsh send-key styx-win11 KEY_A` into Notepad does not type (physical swallowed), while Playwright typing does.
  3. Close the viewer → the console screenshot shows the lock screen, and the QXL output is back.
  4. Kill the service mid-stream (`taskkill /F /IM styx-agent.exe`), and SCM restarts it (Task 6 sets failure actions; until then `sc.exe failure StyxAgent reset= 0 actions= restart/1000`) → console shows the lock screen and QXL output.
- Commit `feat(styx-win): privacy mode with virtual display, input block and lock`.

### Task 6: MSI installer, update installer, enroll.ps1

**Files:** `agent-rs/installer/{Product.wxs,build-msi.ps1}`, `crates/styx-win/src/msi.rs`, `agent-rs/enroll.ps1`, `main.rs` (Windows `update`), `scripts/build_windows_agent.ps1`.

- `Product.wxs` (WiX v5, perMachine, x64, `UpgradeCode` fixed GUID, `<MajorUpgrade>`):
  - Files: `styx-agent.exe` → `[ProgramFiles64Folder]Styx\Agent`; engine zip contents → `…\Agent\engine`.
  - `ServiceInstall` (`StyxAgent`, LocalSystem, auto, args `service`) + `ServiceConfig` failure actions restart ×3 / 5 s (util:ServiceConfig) + `ServiceControl` start on install, stop/remove on uninstall.
  - Firewall (WixToolset.Firewall.wixext): TCP gateway port, profile private.
  - Deferred no-impersonate custom actions:
    - `styx-agent enroll --server [STYX_SERVER] --token [STYX_TOKEN] --ca-pin [STYX_CA_PIN]`, condition `NOT Installed AND STYX_TOKEN`, before `StartServices`; failure aborts.
    - `styx-agent deregister` on `REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE`.
  - The version comes from `-d Version=` at build.
- `build-msi.ps1`: `cargo build --release -p styx-agent`, expand the engine zip, then `wix build -arch x64 -ext WixToolset.Firewall.wixext -ext WixToolset.Util.wixext -d Version=$v -o styx-agent-$v-x64.msi`. Also write `styx-agent-windows.version` (check the backend for the expected version file name/location in `services/artifacts.py`).
- `msi.rs`: `pub struct MsiInstaller` implements `Installer`.
  - `install`: copy the current cached MSI to `msi-cache\previous.msi`, then run `msiexec /i <staged msi> /qn /norestart /l*v <state>\logs\msi-upgrade.log`.
  - `restart_agent` = Ok (the MSI restarts the service).
  - `rollback` = `msiexec /i previous.msi /qn` (+ a `REINSTALLMODE=amus` property so a downgrade is allowed; add `AllowDowngrades="yes"` to `MajorUpgrade` and document why).
  - `diagnostics` = last 20 lines of the msi log.
  - `launch_updater` copies the exe to `%ProgramData%\Styx\updater\` (protected dir) and spawns it with `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`, so the MSI stopping the service doesn't kill it.
- `enroll.ps1` (params `-Server -Token -CaPin -Upgrade`; served by the backend; mirror `agent/enroll.sh` steps and E-codes):
  1. Admin check.
  2. Windows 10 1809+/11 x64.
  3. `winget install` ViGEm.ViGEmBus and Parsec.ParsecVDD (best effort, warn).
  4. Fetch the manifest/MSI via `curl.exe` with the same pin.
  5. sha256 check.
  6. `msiexec /i … STYX_SERVER=… STYX_TOKEN=… STYX_CA_PIN=… /qn /l*v`.
  7. Wait for the service to run and print `styx-agent status`.
  - Check the exact param names `backend/app/services/workstations.py::_windows_command` passes.
- VM end-to-end (revert first: `virsh snapshot-revert` is not available for external snapshots; instead uninstall via MSI between runs):
  1. Build the MSI on the VM, publish it to the dev portal's artifact dir (check how `artifacts.py` finds Windows artifacts).
  2. Run the exact one-liner the portal UI shows (fetch it from the mint API).
  3. Workstation online → stream works → bump the version and publish → heartbeat triggers the update → `msi-upgrade.log` success and the new version in health.
  4. Forced rollback: publish an MSI whose service fails to start (`STYX_FAIL_START=1` env baked via a build flag, or a deliberately broken config arg) → `rolled_back`.
  5. Uninstall from `msiexec /x` → no service, no firewall rule, workstation deregistered.
- Commit `feat(agent-rs): MSI installer, MSI updater and enroll.ps1`.

### Task 7: Docs

- `docs/operate/` page for Windows hosts: requirements, one-liner, manual MSI with properties, privacy mode, drivers, troubleshooting (logs in `%ProgramData%\Styx\logs`). Match the style of the existing Linux operate pages and add it to the docs nav (check `zensical.toml`/`mkdocs.yml`).
- Commit `docs(operate): windows workstations`.
