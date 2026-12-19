# Windows: stream and control the secure desktop (DXGI desktop duplication)

Seventeen patches on selkies-project/selkies PR #758 (`contiora-dev/selkies@windows-streaming`, base `5923b3f5`), in `docs/upstream/windows/`. Apply with `git am`. `scripts/build_selkies_windows.ps1` does that and builds.

## Problem

PR #758 streams the user's desktop through Windows.Graphics.Capture (WGC). WGC refuses SYSTEM (`CreateForMonitor` 0x80070424) and shows the Winlogon, lock-screen password and UAC desktops black, so the engine cannot show or control a login, an unlock, or an elevation prompt in any process model (spike: `docs/spikes/windows-agent/README.md`). On Windows the clipboard monitor also respawned about five times a second.

## Patches

| Patch | What it does | Upstream PR candidate |
|---|---|---|
| `0001` pixelflux DXGI desktop duplication | `windows/dda.rs` (duplication of the output on the adapter that drives it, copied into one persistent texture), `windows/desktop.rs` (`follow_input_desktop`, `running_as_system`), and `run_capture` takes frames from WGC or DDA behind one encode/pace/geometry path. `SELKIES_WIN_CAPTURE=wgc\|dda\|auto`: `auto` is DDA as LocalSystem, WGC otherwise, and WGC falls back to DDA when it cannot start. The capture waits in `AcquireNextFrame` at most one frame period (16 ms cap), so a static screen costs no CPU. Access loss or a desktop switch reopens the duplication on the new input desktop (100 ms retry) and forces a key frame; a mode change takes the same encoder re-open path as WGC. | Yes: the main PR. Independent of the rest. |
| `0002` input on the input desktop | `SendInput` and `GetCursorInfo` act on the calling thread's desktop. Each injected batch and cursor read re-attaches to the input desktop at most every 250 ms, and at once when `SendInput` delivers fewer events than sent (then retries once). | Yes, with 0001. |
| `0003` Win32 clipboard monitor | The Win32 monitor's `alive` flag was set by its own thread after spawn, so the loop saw it dead and respawned it. It is set at construction now. On Windows the xclip fallback is gone, and an unavailable clipboard (secure desktop, busy) logs one warning and retries quietly. | Yes: a bug fix, independent. |
| `0004` Parsec virtual display | `is_dynamic_output` and the display agent also accept the Parsec Virtual Display adapter (`Root\Parsec\VDA`, or a description containing "Parsec Virtual Display"). Parsec offers many standard modes; custom ones come from `HKLM\SOFTWARE\Parsec\vdd` (not written by Selkies). | Optional. |
| `0005` browser resize reaches virtual displays | `win32_display::outputs()` and the adapter lookup walked only 16 `EnumDisplayDevices` indices. The Parsec driver registers up to 16 detached `\\.\DISPLAYn` devices first, so the Virtual Display Driver output (and the primary) were never seen and a browser resize silently kept the old mode. Walk 256. `fit_mode` now picks the advertised mode nearest the request in log space (`ln(w/W)^2 + ln(h/H)^2`) instead of the largest that fits (which gave 800x600 for a 1280x800 window). | Yes, with 0004. |
| `0006` microphone into VB-Cable | Windows has no virtual microphone, so the client's voice played on the host's default speakers and no app could record it. When no `audio_device_name` is set and the VB-Audio Virtual Cable is installed and is not the default render endpoint, pcmflux plays into the cable and apps record `CABLE Output`. The default-endpoint check stops the voice from being looped back into the stream by desktop-audio capture. Without the cable nothing changes. | Yes. |
| `0007` desktop audio + mic routing | **Fixes PR #758 itself:** Windows desktop audio was silent on both transports. WASAPI loopback asked for 16-bit PCM, but the encoder reads `f32`, so the samples were garbage that Opus encoded as near-silence. Capture now asks for IEEE float32. The mic also treats a non-WASAPI `audio_device_name` (the shared default is PulseAudio's `output.monitor`) as unset, so the VB-Cable from `0006` is actually chosen. | Yes, high priority. |
| `0008` WebRTC mic on Windows | Skip the sound-server mic provisioning on Windows. It logged an error on every WebRTC mic start; WASAPI needs no provisioning. | Yes. |
| `0009` UI scaling on Windows | `set_dpi` sets the Windows display scale (100–500% ladder) of virtual-display outputs through the DisplayConfig DPI calls. Before, the density was only recorded. Physical monitors are never changed. | Yes. |
| `0010` NVENC H.264 width | **Fixes PR #758 itself:** a desktop wider than 4096 (a 5120x1440 super-ultrawide) opened NVENC H.264 at native width, which the driver refuses, so capture fell back to x264. The fitted output now stays within 4096 for H.264 and 8192 for HEVC/AV1. Verified on an RTX 4090. | Yes. |
| `0011` AV1/HEVC on NVENC | **Fixes PR #758 itself:** Windows `start_capture` forced every codec but H.264 to software, and `active_codec` always reported h264, so the reconciler demoted AV1 to H.264. NVENC now serves AV1 and HEVC, and the reported codec is the real one. Verified on an RTX 4090 at 5120x1440. | Yes, high priority. |
| `0012` NVENC frame headers | **Fixes PR #758 itself:** the Windows NVENC path labelled every frame H.264 in the wire header, so a browser that negotiated AV1 or HEVC refused the stream ("A key frame is required"). Headers now carry the real codec; the capture smoke test checks it. | Yes, with 0011. |
| `0013` Stream settings log | The Windows `Stream settings active` line said `Mode: H264` (and `Software H264`) whatever the codec; it now names the session's codec. Cosmetic. | Yes. |
| `0014` HDR desktops | **Fixes PR #758 itself:** on an output with HDR on, 8-bit desktop duplication streamed SDR midtones too bright (grey 85 as 143, 170 as 255 at a 240-nit SDR white). HDR outputs now duplicate in FP16 and a pixel shader divides by the SDR white level and sRGB-encodes. Verified on an Odyssey G9 with HDR on: greys stream as 0/85/170/255. | Yes. |
| `0015` Scale smoke test | The Windows scale test assumed a 16:9 desktop; it now fits the box to the desktop's aspect (failed on a 32:9 monitor). | Yes. |
| `0016` VNC test lint | `chunks_exact_to_as_chunks` clippy lint in a VNC test. | Yes. |
| `0017` Fallback log once | The 8-bit duplication fallback line prints only when that fallback opens, not on every retry of a lost output. | Yes. |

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
- Resize on the Parsec display (see the P1d task 3 notes in `docs/operate/windows-workstations.md`). Parsec reads custom modes from `HKLM\SOFTWARE\Parsec\vdd` (slots 0-4, `w`/`h`/`hz` DWORDs, nomi-san/parsec-vdd) only when the adapter initialises, so they cannot be added per resize; the engine snaps to the nearest advertised mode instead.
- (superseded, kept for history) The Parsec display: its driver reports monitor creation success, but the monitor disappears about three seconds after the add IOCTL in this VM even with the keepalive ping running, so no resize was run on it.

## Browser resize (patch 0005)

Playwright viewport 1920x1080 -> 800x600 -> 1280x800 -> 1600x900 -> 1024x768 against the engine as the console user (MttVDD primary, modes 800x600, 1366x768, 1920x1080, 2560x1440, 3840x2160). Two seconds after each change the canvas and the VDD mode (`Win32_VideoController`) were 1920x1080, 800x600, 1366x768 (nearest to 1280x800), 1366x768, 1366x768. The change lands in about 0.5 s (a polling run saw the canvas switch 508-608 ms after the viewport change), the capture restarts at the new size and the stream continues. A mode the driver does not advertise cannot be applied exactly: `ChangeDisplaySettingsExW` refuses it, so the output snaps. Add sizes to `C:\VirtualDisplayDriver\vdd_settings.xml` for more exact fits. `cargo test -p selkies --lib win32_display fit_tests` passes on the VM.
