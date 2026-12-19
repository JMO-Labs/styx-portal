# Windows: stream and control the secure desktop (DXGI desktop duplication)

Four patches on selkies-project/selkies PR #758 (`contiora-dev/selkies@windows-streaming`, base `5923b3f5`), in `docs/upstream/windows/`. Apply with `git am`. `scripts/build_selkies_windows.ps1` does that and builds.

## Problem

PR #758 streams the user's desktop through Windows.Graphics.Capture (WGC). WGC refuses SYSTEM (`CreateForMonitor` 0x80070424) and shows the Winlogon, lock-screen password and UAC desktops black, so the engine cannot show or control a login, an unlock, or an elevation prompt in any process model (spike: `docs/spikes/windows-agent/README.md`). On Windows the clipboard monitor also respawned about five times a second.

## Patches

| Patch | What it does | Upstream PR candidate |
|---|---|---|
| `0001` pixelflux DXGI desktop duplication | `windows/dda.rs` (duplication of the output on the adapter that drives it, copied into one persistent texture), `windows/desktop.rs` (`follow_input_desktop`, `running_as_system`), and `run_capture` takes frames from WGC or DDA behind one encode/pace/geometry path. `SELKIES_WIN_CAPTURE=wgc\|dda\|auto`: `auto` is DDA as LocalSystem, WGC otherwise, and WGC falls back to DDA when it cannot start. The capture waits in `AcquireNextFrame` at most one frame period (16 ms cap), so a static screen costs no CPU. Access loss or a desktop switch reopens the duplication on the new input desktop (100 ms retry) and forces a key frame; a mode change takes the same encoder re-open path as WGC. | Yes: the main PR. Independent of the rest. |
| `0002` input on the input desktop | `SendInput` and `GetCursorInfo` act on the calling thread's desktop. Each injected batch and cursor read re-attaches to the input desktop at most every 250 ms, and at once when `SendInput` delivers fewer events than sent (then retries once). | Yes, with 0001. |
| `0003` Win32 clipboard monitor | The Win32 monitor's `alive` flag was set by its own thread after spawn, so the loop saw it dead and respawned it. It is set at construction now. On Windows the xclip fallback is gone, and an unavailable clipboard (secure desktop, busy) logs one warning and retries quietly. | Yes: a bug fix, independent. |
| `0004` Parsec virtual display | `is_dynamic_output` and the display agent also accept the Parsec Virtual Display adapter (`Root\Parsec\VDA`, or a description containing "Parsec Virtual Display"). Parsec offers many standard modes; custom ones come from `HKLM\SOFTWARE\Parsec\vdd` (not written by Selkies). | Optional. |

## Verification (Windows 11 build 26300 VM, software x264 on WARP, selkies run as SYSTEM in session 1 through PsExec `-s -i 1`)

- DDA needs an output whose adapter can host a D3D11 device. The VM's QXL and then its Microsoft Basic Display adapter (display-only) both fail `DuplicateOutput` with `E_INVALIDARG`. Making the Virtual Display Driver (MttVDD, an indirect display driver) the primary output works, so a headless host needs a virtual display, as the design already assumes.
- SYSTEM desktop streams (log `Capture backend: DDA`); a normal user run still logs `WGC` and streams; `SELKIES_WIN_CAPTURE=dda` as a user streams too.
- Static screen: 0.016 s CPU over 10 s with a client connected.
- Lock screen streams; Space brings the password prompt; the typed password and Enter unlock to the desktop. UAC consent streams and a click on Yes through the stream starts the elevated process. A desktop switch (lock) reaches the connected client within about one second (frame-difference timeline in the task report).
- Display mode changes 800x600 -> 1366x768 -> 1920x1080 -> 800x600 on the output while streaming: the capture restarts at each new size and the process keeps running.
- Clipboard: no respawn lines in 394 s; Windows -> browser (`clipboard,<b64>` frame) and browser -> Windows (`cw,<b64>`, read back with `Get-Clipboard`) both work; the lock screen logs one warning, no errors.
- Unit tests that run on the VM pass: `cargo test -p pixelflux --lib windows::` (15 passed, 11 ignored for an interactive desktop or an NVIDIA GPU), the display-agent tests, and `win32_display` in selkies (including the Parsec name test). `cargo clippy -D warnings` on the touched crates reports no new finding.

## Not verified

- Win+L sent through the stream does not lock (Windows does not act on a synthetic Win+L); Ctrl+Alt+Del needs `SendSAS` from a service. The lock screen was reached with `LockWorkStation`.
- NVENC with DDA (no GPU in the VM): the zero-copy path registers the persistent copy texture, as WGC registers its pool textures. Needs the RTX host.
- The Parsec display: its driver reports monitor creation success, but the monitor disappears about three seconds after the add IOCTL in this VM even with the keepalive ping running, so no resize was run on it.
- A browser viewport resize did not change the VDD mode in these runs; resizing was tested by changing the mode directly.
