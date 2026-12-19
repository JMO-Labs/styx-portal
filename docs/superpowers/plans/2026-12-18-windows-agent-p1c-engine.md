# Windows engine patch series (P1c-E) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** selkies (PR #758 @ `5923b3f5`) streams and controls the Windows login screen, lock-screen password prompt and UAC prompts when run as SYSTEM in the console session, and stays clean on Windows.

**Architecture:** Add a DXGI Desktop Duplication (DDA) frame source next to Windows.Graphics.Capture (WGC) in pixelflux. The capture thread and the input thread attach to the *input desktop* (`OpenInputDesktop` + `SetThreadDesktop`) and re-attach on desktop switches. WGC stays the default for non-SYSTEM runs.

**Tech:** Rust, `windows` crate (already a dep), D3D11/DXGI.

**Spec:** `docs/superpowers/specs/2026-12-18-windows-agent-design.md` (§Process model, §Engine). Spike findings: `docs/spikes/windows-agent/README.md` (on `docs/windows-agent-design`, in `/home/user/code/remote-access`).

## Global Constraints

- Source tree: `/home/user/vms/spike-src/selkies` (shallow clone of the pinned SHA). Work on a new local branch `styx/windows`; one commit per task; never push.
- Build and test only on the VM: `ssh -i ~/.ssh/id_ed25519 styx@192.168.122.141` (PowerShell). The VM tree is `C:\spike\selkies` (same SHA, env vars set machine-wide, build `cargo build --release -p selkies`; ~15 min clean, faster incremental). Sync changed files with `scp`. The runtime dir is `C:\spike\dist` (copy the new `selkies.exe` there; DLLs are already present).
- The running engine is the scheduled task `selkies-spike` (as user styx) via `C:\spike\run-selkies.cmd`, log `C:\spike\selkies.log`, port 8081, basic auth styx / `/tmp/claude-1000/s/662486940944/scratchpad/selkies-pw`. As SYSTEM: `C:\spike\PsExec64.exe -accepteula -s -i 1 -d C:\spike\run-selkies.cmd`.
- Viewer: SSH tunnel `ssh -N -L 18081:127.0.0.1:8081 styx@192.168.122.141`, then Playwright. Copy scripts into `/home/user/code/remote-access/e2e/.spike-*.mjs` (playwright resolves there), run them, and delete them afterwards. Example scripts: `/tmp/claude-1000/s/662486940944/scratchpad/shot.mjs`. VM console screenshot: `/tmp/claude-1000/s/662486940944/scratchpad/vmkey.sh <name>` (writes `<name>.png` in the scratchpad). The VM admin password is in `~/vms/win11/admin-password`; never print it.
- Keep each new file under 500 lines. Keep MPL-2.0 headers on new files. Upstream style: `[Windows] …` log lines, `Result<_, String>` errors.
- Run the existing pixelflux unit tests that run on the VM (`cargo test -p pixelflux --release windows::` and those that don't need a GPU) after each task.

## Review Focus

1. Lock → password screen must stream (not black) and typed password must unlock; regression vs spike `lock1.png`.
2. Desktop switch while streaming (Win+L, UAC, Ctrl+Alt+Del) must not end the stream: the client keeps receiving frames within 2 s.
3. Running as normal user must behave exactly as before (WGC path unchanged).
4. Display mode change (resize) under DDA recreates duplication without crashing.
5. No CPU spin when the screen is static (DDA `WAIT_TIMEOUT` is idle, not a busy loop).

---

### Task 1: DDA frame source

**Files:** Create `crates/pixelflux/src/windows/dda.rs`, `crates/pixelflux/src/windows/desktop.rs`; modify `crates/pixelflux/src/windows/mod.rs`.

- `desktop.rs`: `pub fn follow_input_desktop() -> Result<bool, String>`. It does `OpenInputDesktop(0, false, GENERIC_ALL)`; if the desktop differs from the thread's current one (compare names via `GetUserObjectInformationW(UOI_NAME)`), it calls `SetThreadDesktop` and returns `Ok(true)` (switched). Keep the opened `HDESK` in a thread-local so it stays alive; close the previous one.
- `dda.rs`: `pub struct Dda { dup: IDXGIOutputDuplication, copy: ID3D11Texture2D, size: Size }` with:
  - `pub fn open(device: &ID3D11Device, output: &IDXGIOutput1, ) -> Result<Self, String>`: calls `follow_input_desktop()` first, then `IDXGIOutput5::DuplicateOutput1` (format `DXGI_FORMAT_B8G8R8A8_UNORM`), falling back to `IDXGIOutput1::DuplicateOutput`. Creates the `copy` texture (default usage, same size/format, `D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET`).
  - `pub fn next(&mut self, ctx: &ID3D11DeviceContext, timeout_ms: u32) -> Result<DdaFrame, String>`, where `enum DdaFrame { New, Unchanged, Lost }`. It calls `AcquireNextFrame`. `DXGI_ERROR_WAIT_TIMEOUT` returns `Unchanged`. `DXGI_ERROR_ACCESS_LOST` or `DXGI_ERROR_INVALID_CALL` returns `Lost`. A frame with `LastPresentTime == 0` (pointer-only update) is released and returns `Unchanged`. Otherwise it does `CopyResource(copy, frame)`, then `ReleaseFrame`, and returns `New`.
  - `pub fn texture(&self) -> &ID3D11Texture2D`; `pub fn size(&self) -> Size`.
- Device/adapter: DDA must use the D3D11 device on the adapter that owns the target monitor's output. Add `fn output_for_monitor(factory, hmonitor) -> Result<(IDXGIAdapter1, IDXGIOutput1), String>` (iterate `EnumAdapters1`/`EnumOutputs`, match `DXGI_OUTPUT_DESC.Monitor`).
- `mod.rs`: introduce `enum Source { Wgc{…existing pool/session…}, Dda(Dda) }` and select with `fn capture_backend() -> Backend` from env `SELKIES_WIN_CAPTURE` = `wgc|dda|auto` (default `auto`). `auto` = `dda` when the process token is LocalSystem (`IsWellKnownSid(WinLocalSystemSid)` on the token user), else `wgc`. Also: when `wgc` fails to create its item/session in `auto`, log and fall back to `dda`. Refactor `run_capture` so the encode/pace/geometry code is shared and only frame acquisition differs:
  - For `Unchanged` with DDA, sleep `IDLE_POLL` (reuse the existing constant) and continue. Use `AcquireNextFrame` timeout = `min(period_ms, 16)`, so there is no busy spin.
  - For `Lost`: drop `Dda`, loop `follow_input_desktop()` + `Dda::open` every 100 ms until it succeeds or stop is set, then force IDR (`first = true`). If the new size differs, go through the same encoder re-open path WGC uses for mode changes (extract that block into a fn and call it from both).
  - Log once at start: `[Windows] Capture backend: DDA (desktop duplication)` or `… WGC`.
- Steps: (1) implement; (2) build on VM; (3) start as SYSTEM via PsExec, connect viewer, screenshot → desktop visible (not "Waiting for stream"); (4) start as user → log says WGC, stream works; (5) `SELKIES_WIN_CAPTURE=dda` as user → also works; (6) static screen: `Get-Process selkies | % CPU` sampled twice 10 s apart, delta < 1 s CPU; (7) commit `feat(pixelflux): DXGI desktop duplication capture for the secure desktop`.

If DDA fails on the VM's QXL adapter (`DuplicateOutput` → `E_ACCESSDENIED`/`DXGI_ERROR_UNSUPPORTED`): shut the VM down (`virsh -c qemu:///system shutdown styx-win11` via `sg libvirt -c`), switch video to `vga` (`virt-xml styx-win11 --edit --video model.type=vga`, run with `sg libvirt -c`), start it, and retest. Record the result in the report.

### Task 2: Input follows the input desktop

**Files:** modify `crates/selkies/src/input/windows_link.rs` (and any thread that calls `SendInput`/`SetCursorPos`/cursor-shape `GetCursorInfo`).

- Before each injected batch, call `pixelflux::windows::desktop::follow_input_desktop()` (export it; or duplicate a small copy into selkies if crate visibility makes that cleaner). Cost: `OpenInputDesktop` per batch is cheap, but cache it: re-check at most every 250 ms *or* whenever `SendInput` returns fewer events than sent.
- The cursor-shape poller (if any; grep `GetCursorInfo|CopyIcon`) does the same.
- Verify on VM as SYSTEM: Win+L via the stream (send key combo through Playwright: `Meta+l`), screenshot shows the lock screen; press Space, then type the password from `~/vms/win11/admin-password` + Enter via Playwright; a later screenshot shows the desktop (unlocked). Then a UAC test: via schtask as styx `/IT`, run `powershell Start-Process cmd -Verb RunAs`; the screenshot through the stream shows the UAC dialog; click "Yes" through the stream; an elevated cmd window appears.
- Commit `feat(selkies): inject input on the active input desktop`.

### Task 3: Windows clipboard monitor loop

- The spike log shows `X11 clipboard monitor thread exited; respawning` repeating ~5/s, and `native X11 clipboard read failed, using xclip` on Windows. Find where the clipboard backend is chosen (`crates/selkies/src/clipboard/`, `input/x11_stub.rs`). On Windows, use `clipboard/win32.rs` only: no X11 monitor thread and no xclip fallback. The Win32 monitor must also tolerate the secure desktop (clipboard unavailable → retry quietly with backoff, one log line).
- Verify: the log has no respawn spam over 60 s, and clipboard Windows→browser still arrives (the websocket `clipboard,<b64>` frame, as in the spike) and browser→Windows (send `cw,<b64>` text frame? Check the client protocol in `crates/selkies/src/` for the inbound clipboard message name, then verify with `Get-Clipboard` on the VM via schtask `/IT`).
- Commit `fix(selkies): use the Win32 clipboard monitor on Windows`.

### Task 4: Resize on a Parsec virtual display

- Parsec VDD (`winget install Parsec.ParsecVDD`, Microsoft-signed) will be the virtual display. Read `crates/selkies/src/display/win32_display.rs` and `crates/selkies-display-agent/src/lib.rs` `find_virtual_display`: how does the engine pick and resize the output it streams? Make the matcher also accept the Parsec adapter (device string contains `Parsec Virtual Display`). Resizing should set the nearest supported mode with `ChangeDisplaySettingsExW` on that output. Parsec exposes many standard modes; custom ones come from registry `HKLM\SOFTWARE\Parsec\vdd` (document, don't implement).
- Install Parsec VDD on the VM (`winget install --id Parsec.ParsecVDD -e --silent --accept-package-agreements --accept-source-agreements`). The display only appears while a controller holds it open (IOCTL add + keepalive ping). If no display appears, write a minimal test helper (in the report only, not in the patch) or skip the runtime test and keep the matcher change with a unit test on the name match.
- Commit `feat(selkies): treat the Parsec virtual display as a virtual output`.

### Task 5: Export the patch series

- `git format-patch 5923b3f5..styx/windows -o /home/user/code/remote-access-winportal/docs/upstream/windows/` and write `docs/upstream/04-windows-secure-desktop.md` (what each patch does, the upstream PR candidate, verification done). Also add `scripts/build_selkies_windows.ps1` in the winportal worktree. It reproduces the VM build: clone `https://github.com/contiora-dev/selkies` at the pinned SHA, `git am docs/upstream/windows/*.patch`, use vcpkg deps as in `/home/user/vms/win11/bootstrap-build.ps1`, run `cargo build --release -p selkies`, and zip `selkies.exe` + the runtime DLLs list from the spike README into `selkies-<sha7>-styx<N>-x86_64-pc-windows-msvc.zip`.
- Commit in the winportal worktree (branch `feat/windows-platform-portal`): `build(engine): windows selkies patch series and build script`, with trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_011K7jrW2mU57FAs9deEZ82k`.
