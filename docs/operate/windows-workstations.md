# Windows workstations

You will enroll a Windows PC with the Styx agent, check that it is healthy, and learn how privacy mode, updates and removal behave. Viewers should read [Use: Workstations](../use/workstations.md). Linux machines are covered in [Enroll workstations](workstations-enroll.md).

**Prerequisites:** a running portal reachable from the PC's LAN ([Install](install.md)), admin rights on the portal and local administrator rights on the PC. Windows is a preview: the MSI is unsigned, so SmartScreen may warn (*More info → Run anyway*).

## Requirements

- **Windows 10 1809 (build 17763) or newer, or Windows 11, x64**, a console session (someone signed in or at the lock screen; headless without a display driver is not supported).
- **Network:** the PC reaches the portal's LAN address (`SERVER_LAN_URL`) and the portal reaches **TCP 8443** on the PC. The installer opens 8443 for the **Private** network profile only; set the network to Private or add your own rule.
- **Drivers (optional, best effort):** the enroll script tries `winget` for **ViGEm Bus** (virtual gamepad) and **Parsec VDD** (virtual display, needed for privacy mode). It also installs the **VB-Audio Virtual Cable** (virtual microphone) from the vendor's zip, pinned by sha256 with a signature check. A failure is a warning (`E03`); the agent still installs. Install them by hand if `winget` is unavailable. VB-Cable is donationware from VB-Audio. Uninstalling the agent leaves all three drivers in place.
- Port 8443 free on the PC.

## Enroll (one-liner)

1. **Admin → Infrastructure → Workstations → Enroll workstation**, pick the **Windows** tab, copy the command.
2. Paste it into an **elevated PowerShell** on the PC.

The script runs eight steps and prints the error code of any failure (same codes as `enroll.sh`):

| Code | Meaning |
|---|---|
| `E00` | bad arguments |
| `E01` | not admin / unsupported Windows |
| `E03` | optional driver install failed (warning only) |
| `E05` | portal unreachable, download or register failed |
| `E06` | TLS pin mismatch (wrong `-CaPin`, or the portal certificate changed) |
| `E07` | `msiexec` failed; the message names the enroll step or the MSI log |

It downloads `styx-agent-<version>-x64.msi`, checks its SHA-256 against `styx-agent-windows.version`, installs it, waits for the service and prints `status`. The one-time token travels through a file in the protected state directory, never a command line, so it does not appear in the MSI log.

## Manual MSI install

Download the MSI from `https://<portal>/api/enroll/artifacts/styx-agent-<version>-x64.msi`, then:

```powershell
msiexec /i styx-agent-0.1.0-x64.msi /qn STYX_SERVER=https://10.0.0.10 STYX_TOKEN=<token> STYX_CA_PIN=sha256:<fp> STYX_PORT=8443 /l*v install.log
```

`STYX_TOKEN` is a hidden property (masked in the log). `STYX_PORT` defaults to 8443. Omit `STYX_TOKEN` to install without enrolling.

## What gets installed

- `C:\Program Files\Styx\Agent\` — `styx-agent.exe` and the streaming engine (`engine\`).
- Windows service **StyxAgent** (LocalSystem, automatic, restarts after 5 s on failure). It launches the engine into the signed-in console session.
- Firewall rule **Styx Agent gateway** (TCP, Private profile).
- State in `%ProgramData%\Styx` (config, certificate pin, logs). Only SYSTEM and Administrators can read it.

## StyxVDA virtual display driver

If the MSI includes the driver (parameter `-DriverDir` to build-msi.ps1), the agent installs it on the first service start. The driver is unsigned; at install the agent creates a self-signed code-signing certificate, trusts it in the Local Machine root and trusted publisher stores, signs the driver package, and deletes the private key so nothing else can be signed with it. Secure Boot stays enabled. The driver is installed per machine and is persistent across reboots. To remove the driver: `styx-agent driver remove`, or uninstall the MSI.

## Check health

```powershell
Get-Service StyxAgent
& "C:\Program Files\Styx\Agent\styx-agent.exe" status
& "C:\Program Files\Styx\Agent\styx-agent.exe" doctor
```

`status` prints the last heartbeat. `doctor` (agent 0.4.4 and later, in a PowerShell opened as administrator) also checks the engine, the hardware encoders and the gateway, and exits 1 when something that matters fails. The workstation shows **online** in the portal within ~30 s.

## Privacy mode

On by default (toggle per workstation under *Stream settings*). While someone streams:

1. The agent adds a virtual display (Parsec VDD, or an already-present virtual display such as MttVDD) and makes it the **only** active display. Physical monitors go dark.
2. A low-level hook swallows local keyboard and mouse input. Input injected by the stream still works.
3. When the last viewer leaves, the agent holds the session for a while (screens still dark, input still blocked) so a viewer who comes back, such as a phone that switched apps, finds the desktop unlocked. The hold is **Settings → Streaming → Privacy hold after disconnect** (seconds, default 120; 0 locks at once).
4. Once the hold passes with nobody back, the agent **locks the console first**, then removes the hook, restores the original display layout and removes the virtual display. A local takeover or an agent stop ends the session at once.

**Fails to locked.** If anything goes wrong (agent crash, service stop, restore error) the console ends locked, never open. The input hook runs as its own process, locks the console if the agent dies, and exits once the console is locked. On restart the agent finishes any interrupted privacy session before doing anything else.

### Privacy mode limits

- **Touch and pen input is not blocked.** Low-level hooks do not see `WM_POINTER` input. Planned for a later phase.
- **Other software that injects input is not blocked** (remote tools, macro software). Only genuine local input is swallowed.
- **If blanking fails**, the stream continues with `privacy=degraded` and the viewer sees a toast. The console is still locked at the end.

### Taking the workstation back

Someone at the machine presses **Ctrl+Alt+Del** (it cannot be blocked, and a viewer's Ctrl+Alt+Del is injected so it never counts). Within about a second the agent:

1. ends every stream (viewers see *taken over at the workstation* and do not reconnect),
2. locks the console and puts the physical monitors back,
3. refuses new streams.

The person at the machine signs in as usual. Remote streams are allowed again once they lock the console or sign out (the console has been unlocked and then locked again).

An administrator can do the same from **Settings → Workstations**: *Release to local* on a Windows workstation in privacy mode. The row then shows *Held for local use* and an *Allow remote* button, which lets streams back in at once. The order reaches the agent with its next heartbeat. The hold lives in the agent's memory: restarting the agent clears it (the restart locks the console first).

## Game mode and native modes

- **Game mode and native modes:** the Parsec virtual display offers 27 preset sizes (4096x2160 down to 1280x720). When a client goes fullscreen at a size not in that list, the agent remembers it as a Parsec custom mode (the 5 most recent sizes are kept). The driver reads them only when its adapter starts, so the new size applies from the next stream, when the agent restarts the adapter before plugging the display; the current stream keeps the nearest mode. To clear the learned sizes, delete `HKLM\SOFTWARE\Parsec\vdd`.

## Updates

The portal's **Update** button (or *Auto-update workstation agents*) tells the agent to fetch the newest MSI. The agent copies itself to `%ProgramData%\Styx\updater\`, runs `msiexec /i` on the downloaded MSI (log: `logs\msi-upgrade.log`) and waits up to 3 minutes for the new agent to report healthy. If it does not, the previous MSI (cached in `msi-cache\previous.msi`) is reinstalled (`logs\msi-rollback.log`) and the workstation shows **rolled back** with the log tail. The portal does not retry a version that rolled back.

### Going back to an older version {#go-back}

A failed update goes back by itself. To go back by hand, install the MSI of the version you want over the newer one, in a PowerShell opened as administrator:

```powershell
msiexec /i styx-agent-<version>-x64.msi /qn
```

The enrollment is kept, and an open stream ends. Turn off *Auto-update workstation agents* first, or the portal installs the newest version again. Do not reach for `msi-cache\previous.msi`: it is from the last update the portal made, so after an MSI installed by hand it can be many versions old.

### Build from source

Build everything from source in two steps:

1. On Linux, `scripts/build_selkies_windows.sh <dir>` fetches the pinned selkies commit, applies `docs/upstream/windows/*.patch` and cross-builds the engine in a container into one zip. The engine is a single `selkies.exe` with no DLLs beside it. Needs git, Node and Docker.
2. On Windows, `scripts/build_windows_release.ps1 -EngineZip <zip> -Out <dir>` builds the driver, the agent and the MSI, and prints sha256 lines. Needs Rust, WiX v5 with the Firewall and Util extensions, and VS Build Tools with the WDK for the driver.

Copy `styx-agent-<v>-x64.msi` and `styx-agent-windows.version` into `ARTIFACT_CACHE_DIR`. The manual `windows-release` GitHub workflow runs both steps (not exercised since the split). Where the driver cannot be built, the script warns and the MSI comes without it.

## Uninstall

```powershell
msiexec /x {<product code>} /qn      # or Settings → Apps → Styx Agent
```

Uninstall deregisters the workstation, stops and removes the service, the firewall rule and `Program Files\Styx`. `%ProgramData%\Styx` keeps only logs and the cached MSI (config and pin are deleted); remove it by hand if you want it gone. A plain upgrade never deregisters.

## Troubleshooting

Logs are in `%ProgramData%\Styx\logs`:

| File | Content |
|---|---|
| `agent.log` | service, heartbeats, privacy transitions |
| `selkies.log` | streaming engine |
| `enroll.log` | failed enroll steps with their `E` code |
| `privacy-hook.log`, `privacy-display.log` | input hook and display helper |
| `updater.log`, `msi-upgrade.log`, `msi-rollback.log` | updates |

- **Workstation stays offline:** check the firewall rule and that the network profile is Private; confirm `SERVER_LAN_URL` is reachable from the PC.
- **`E06`:** the portal certificate changed; mint a new command.
- **Black screen after a stream:** the console is locked on purpose; sign in again.
- **Gamepad or clipboard dead at the start of a stream:** the previous stream ended with privacy mode on, so the console is at the lock screen. Windows keeps pads and the clipboard from the lock screen. Sign in through the stream first.
- **Dashboard Files dialog on Windows:** it shows the signed-in user's **Downloads** (the agent answers the listing and downloads, with the same path and permission checks as `/files/`). New folder, rename, delete and folder zips are not offered there: uploads are the one way in. An upload appears within about a second, once the agent has moved it out of staging; refresh if the list was read first.
- **Privacy `degraded`:** install Parsec VDD and check `privacy-display.log`.

### Windows verification log

Run on a Windows 11 VM (build 26300, software x264, MttVDD + Parsec VDD) with the final MSI, installed with the portal one-liner:

- **Browser resize** follows the window within about 0.5 s. The output snaps to the nearest mode the driver advertises: MttVDD offers only what is in `C:\VirtualDisplayDriver\vdd_settings.xml` (add the sizes you want), Parsec offers many and applied 1600x900 exactly. (An old bug hid the virtual display from the engine whenever Parsec's 16 detached devices were present.)
- **Login and user switch.** After a reboot with auto-logon off, the login screen streams and a password typed through the stream signs in. `tsdiscon` of the active session moved the engine to the new console session in under 3 s, and a user who reconnects to a disconnected session moved it back in about 1 s. Signing in as a second user from the login screen reuses that console session, so the engine does not restart.
- **Parsec under the service** stayed attached for 75 s of one-second samples during a privacy stream; no `vdd.rs` change was needed. Privacy off left Parsec unused; after the last viewer left the physical layout came back and the console was locked.
- **Agent 0.1.4 (patches 0007-0009) on the VM:** desktop audio is non-silent on both transports (analyser RMS 0.435; Opus packets around 490 B). The mic reaches **CABLE Output** (peak 0.62) and stays off the speakers and the desktop stream. Uploads land in the user's Downloads owned by the user, with `name (1).ext` on a clash. At the login screen the engine runs with `--file-transfers=none` and restarts after sign-in. UI scaling at 150% set the virtual display's scale and 100% restored it. A game-mode size of 3024x1964 was stored in a Parsec slot, the adapter restarted at the next stream, and the mode realized exactly. Physical-monitor scaling is untested (the VM cannot stream its basic display).
- **Gamepad and microphone:** on Windows the agent unlocks both. Linux needs [our engine build](agent-parity.md) for either. Gamepads are on: ViGEm plugs four virtual pads when the engine starts (not one per client) and a client pad press reached XInput (A button, left stick). The microphone is the viewer's toggle, off until they turn it on. The voice plays into the VB-Audio Virtual Cable, so apps choose **CABLE Output** as their microphone. Without the cable the voice plays on the default speakers. A cable that is the default playback device is skipped, so the voice never loops back into the stream. Audio out streams under the service.
- **File transfer:** the engine runs as SYSTEM, so it never writes into a folder the user controls. Dashboard uploads land in the SYSTEM-only `%ProgramData%\Styx\uploads`. Within a second, the agent moves each finished file into the console user's Downloads while impersonating that user, so the user's own rights apply. Names already taken get ` (1)`, ` (2)`… and existing files are never overwritten. Downloads are served by the gateway's `/files` from the same folder, after an access check against the user's token. At the login screen nobody is signed in, so file transfer is off and staged files wait. Signing in or out restarts the engine.
- **Settings push** (bitrate 30000 to 8000) restarted the engine with the new argument within 20 s; the idle cut closed the stream at the configured 60 s with "Session timed out due to inactivity"; an update from 0.1.0 to 0.1.1 completed in 18 s.
- **Uninstall** removed the service, firewall rule, install directory and engine; `%ProgramData%\Styx` keeps logs and the MSI cache. The portal keeps the workstation as offline. No agent token or engine password appeared in any log or process command line.
- The agent gateway speaks plain HTTP; the web client needs a secure context, so reach it through the portal's TLS proxy (or `localhost`) when testing by hand.
- Once, `shutdown /r` left the VM hung at about 20% CPU with no disk activity and no network, and the first hard reset hung the same way; a power off and on booted normally. The cause is unknown (not seen on later boots).
