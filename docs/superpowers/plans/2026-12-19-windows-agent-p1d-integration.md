# Windows agent integration and polish (P1d) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Close the gaps between "each piece works" and "a Windows host works like a Linux host": reproducible artifacts, reboot/login over the stream, resolution follows the browser, Parsec VDD under the service, user switching, gamepads, and a clean end-to-end run from the final MSI.

**Spec:** `docs/superpowers/specs/2026-12-18-windows-agent-design.md` (Verification list). Previous plans: `…p1c-engine.md`, `…p1c-styx-win.md` (same Global Constraints apply: worktree, VM access, both gates, trailers, verification standard, fixed paths under the secured state dir for anything SYSTEM reads/writes).

Engine source: `/home/user/vms/spike-src/selkies` branch `styx/windows`. Every engine change must be re-exported to `docs/upstream/windows/` (`git format-patch 5923b3f5..styx/windows`, replace the old files) and the `docs/upstream/04-windows-secure-desktop.md` table updated.

VM state: video model vga; MttVDD is installed and was promoted to primary by the engine agent (`C:\spike\dist\selkies-display-agent.exe restore` with `C:\spike\da-state.txt` undoes it); Parsec VDD 0.45 installed; no Styx agent installed.

## Review Focus

1. After a reboot with no auto-logon, the login screen streams through the portal and a password typed through the stream logs in.
2. Resizing the browser window changes the remote desktop resolution (within 2 s, nearest mode), and the stream continues.
3. The final MSI built only from scripts (no hand-copied binaries) installs, streams, updates, uninstalls.
4. Parsec virtual display persists for a whole privacy session under the service (no 3 s vanish).
5. A second user taking over the console moves the engine to the new session within 5 s.

---

### Task 1: Reproducible engine and MSI artifacts

- Run `scripts/build_selkies_windows.ps1` on the VM in a fresh dir (`C:\build\engine`), fix it until it produces the zip. Then run `agent-rs/installer/build-msi.ps1` consuming that zip (no `C:\spike\dist` copies). Record wall time.
- Add `scripts/build_windows_release.ps1` that runs both and leaves `styx-agent-<v>-x64.msi`, `styx-agent-windows.version` and the engine zip in one output dir, with sha256 lines printed.
- Add `.github/workflows/windows-release.yml`: `workflow_dispatch` only, `runs-on: windows-latest`, checks out, installs WiX (`dotnet tool install --global wix`), sets up vcpkg cache (`actions/cache` on `C:\vcpkg\installed`), runs the release script, uploads the output dir as an artifact. Validate the YAML with `python -c "import yaml,sys; yaml.safe_load(open(sys.argv[1]))"`; it cannot be run locally: say so.
- Commit `build(windows): reproducible engine + MSI release script and workflow`.

### Task 2: Resolution follows the browser

- Find how the Linux engine handles client resize (`crates/selkies/src/display/` and the `r,` / resize message in the websocket protocol) and why `win32_display.rs` did not change the mode when the Playwright viewport changed (the engine agent saw no mode change). Fix in the engine: on a client resize request, set the nearest supported mode on the streamed output (prefer the virtual display) with `ChangeDisplaySettingsExW`; when the exact mode isn't listed on Parsec, add it via the Parsec custom-mode registry (`HKLM\SOFTWARE\Parsec\vdd`) only if that is documented in nomi-san/parsec-vdd, otherwise nearest.
- Verify with Playwright: viewport 1280x800 → 1600x900 → 1024x768; after each, `Get-CimInstance Win32_VideoController` (or EnumDisplaySettings via a helper) shows the new mode and the screenshot fills the canvas.
- Commit in the engine branch, re-export patches, commit `feat(engine): windows resolution follows the browser`.

### Task 3: Parsec VDD under the service

- With the Styx agent installed as a service (MSI from Task 1), start a stream with privacy on; check with `Get-PnpDevice`/`EnumDisplayDevices` every second for 60 s that the Parsec display stays. If it vanishes, fix `vdd.rs` (handle lifetime, overlapped I/O, keepalive cadence from the service context) until it stays. If impossible, make privacy prefer MttVDD when present and report Parsec as BLOCKED with evidence.
- Commit `fix(styx-win): …` as needed.

### Task 4: Reboot, login and user switching

- Disable auto-logon on the VM (`Winlogon` `AutoAdminLogon=0`; remember to restore at the end), reboot, and with the service only: connect through the portal, screenshot the login screen, type the password via Playwright, screenshot the desktop.
- User switch: create local user `styx2` (random password stored in the scratchpad file `styx2-pw`, never printed), sign in as styx2 through the stream via "Switch user" or `tsdiscon` from an admin shell, then confirm `Get-Process selkies` moved to the new session id within 5 s and the stream shows styx2's desktop. Remove `styx2` afterwards.
- Restore auto-logon. Commit any fixes.

### Task 5: Gamepad, audio, mic smoke under the service

- Gamepad: find the client message that creates a virtual pad (selkies web client `js` gamepad handling → engine `gamepad/`); send it from Playwright (`page.evaluate` with the client's own send function, or a raw websocket message in the same format) and confirm a ViGEm Xbox 360 controller appears (`Get-PnpDevice -FriendlyName '*Xbox 360*'`) and disappears on disconnect.
- Audio out: count opus frames as in the spike. Mic: Playwright with `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`, enable mic in the client, confirm the engine logs mic capture start and a WASAPI render to the virtual mic device (or report what's missing).
- Commit fixes if any.

### Task 6: Final end-to-end from clean, and docs

- Uninstall everything (`msiexec /x`, delete `%ProgramData%\Styx`), then run the exact portal one-liner with the Task 1 MSI. Check: online; stream; privacy on/off; settings push (change bitrate in the portal → engine restarted with the new arg); idle cut; update to a +1 build; uninstall clean.
- Update `docs/operate/windows-workstations.md` with anything learned; update `docs/spikes/windows-agent/README.md`? No: that's on another branch; put a short "Windows verification log" section in the operate doc's troubleshooting instead.
- Commit `docs(operate): windows verification notes`.
