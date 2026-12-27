# Workstation agent

The agent turns an ordinary Linux box into a streamable workstation. It is a
small Python supervisor (`agent/styx_agent.py`) that runs three things: the
**seat** (the desktop being streamed), **selkies** (capture + encode), and the
**gateway** (auth + proxy in front of selkies). Operator tasks (enroll, update,
troubleshoot) are in the Operate section.

## Modules

| File | Role |
|------|------|
| `enroll.sh` | Enrollment and `--upgrade` installer (8 steps, preflight codes E01-E08) |
| `styx_agent.py` | Supervisor: heartbeat, config, restarts, `run`/`status`/`doctor`/`rollback`/`uninstall` |
| `agent_procs.py` | Child-process helpers, restart planning, gateway command/env |
| `engine.py` | Pure builders for the selkies command, encoder probe, audio/sink helpers |
| `engine_rs.py` | selkies 2.3.0 (Rust) launcher: engine decision, binary check, 2.3 argv/env, private runtime dir |
| `stream_override.py` | Dev/harness flag override for both engines |
| `gateway.py`, `gateway_html.py`, `gateway_ws.py`, `gateway_webrtc.py`, `viewers.py`, `refit.py` | The gateway, WebSocket pass-through, WebRTC session tracking, per-tab bookkeeping |
| `gamemode.py`, `codecpref.py` | Game-mode size pin (`POST /styx/gamemode`); WebRTC hardware-codec-first page shim |
| `xwl_eager.c`, `xwl_eager.py` | LD_PRELOAD shim (built by `scripts/build_xwl_eager.sh`, shipped base64) that makes mutter start Xwayland eagerly |
| `seat_gnome.py`, `seat_portal.py`, `seat_monitor.py`, `seat_hold.py`, `seat_input.py`, `seat_systemd.py`, `seat_scale.py`, `seat_clipboard.py`, `seat_thumb*.py` | Headless GNOME seat |
| `seat_labwc.py`, `clipboard_bridge.py` | labwc fallback seat |
| `shallow_pipe.py` | Runtime patches applied to selkies 2.2 |
| `health.py`, `portal_api.py`, `favicon.py` | Health readers, portal HTTP helpers, favicon relay |
| `uninstall.sh` | Standalone removal |

## Capture modes

| Mode | Captures | Used when |
|------|----------|-----------|
| **mirror** | A live X11 display via XShm; resolution locked to the physical screen | X11 session present and mirror not disabled |
| **seat** | A private Wayland desktop beside the login session; the physical screen is untouched | Wayland, headless, or mirror disabled |

!!! note "Why mirror is X11-only"
    Mirror attaches to an existing X server. Wayland has no standard way to
    capture another session, so Wayland hosts always use seat mode.

Within seat mode the shell is `gnome` (default, needs GNOME Shell 46 or newer) or
`labwc` (automatic fallback when GNOME is missing or too old). The choice is
`stream_settings.seat_shell`; changing it makes the agent exit so systemd
(`Restart=always`) relaunches it on the new shell.

## Enrollment (`enroll.sh`)

One-liner minted by an admin. Eight steps with failure codes shown on error:

| Step | Check | Code |
|------|-------|------|
| 1 | curl, tar, openssl (if pinning), python3 >= 3.10 with venv, free disk, glibc >= 2.34 | E01 |
| 2 | Choose mirror or seat (mirror needs an X display) | E02 |
| 3 | Server reachable; TLS fingerprint matches `--ca-pin` | E05 / E06 |
| 4 | PipeWire or PulseAudio present | E04 |
| 5 | Install desktop and GPU packages one at a time (a missing name must not abort the rest) | E03 |
| 6 | Selkies port free, `systemd --user` available | E07 / E08 |
| 7 | Download agent files and artifacts, create venv, install wheels | E01 / E03 / E05 |
| 8 | Register with the portal (one-time enroll token), write config and the systemd user unit | E05 |

`--upgrade` reuses the existing config, moves the old install to `<install>.prev`
and restores it on any failure. `styx_agent.py rollback` swaps the two
directories and restarts the service.

### Self-update file list

The backend serves agent files from `AGENT_DIR` (`/app/agent`, the repo's
`agent/` mounted read-only). The list of files the installer fetches is
`AGENT_UPDATE_FILES` in `backend/app/services/workstations.py`, mirrored by the
`for pair in ...` loop in `enroll.sh`.

!!! warning "Adding an agent module"
    A new `agent/*.py` module must be added to **both** `AGENT_UPDATE_FILES` and
    the `enroll.sh` file loop, or upgraded workstations will crash with
    `ImportError`. `agent/tests/test_packaging.py` guards this.

The agent version (`AGENT_VERSION` in `styx_agent.py`) is an independent stream
from the repo release; the backend compares it to enrolled agents to show an
"update available" badge.

## Supervision loop (`styx_agent.run`)

![Agent supervisor loop: start the seat, selkies and gateway, restart selkies when a viewer sees no frames, then heartbeat to the portal](../assets/diagrams/build-agent-1-light.svg#only-light)
![Agent supervisor loop: start the seat, selkies and gateway, restart selkies when a viewer sees no frames, then heartbeat to the portal](../assets/diagrams/build-agent-1-dark.svg#only-dark)

Key behaviours:

* **Heartbeat** (`POST /api/agent/heartbeat`, bearer token, ~10 s): reports status, last error, health (connections, idle, GPU/host tuning) and receives resolved `stream_settings`, `heartbeat_interval_s`, a `disconnect_clients` one-shot and a `revoked` state (agent stops and prints the uninstall command).
* **stream_settings** are resolved server-side (`ws_settings.resolve_stream_settings`): per-workstation override over system default, plus idle timeout, seat shell and seat size. Config is rewritten to `~/.config/styx-agent/config.json`.
* **Deferred apply** (`agent_procs.settings_restart_keys`, `restart_plan`, `merge_pending`): a settings push restarts the affected processes only when no viewer is connected, so a change never kills a live session. Idle-timeout keys (`IMMEDIATE_KEYS`) apply immediately. A framerate change relaunches only the capture helper (`portal`); seat shell or size changes restart the seat. The supervisor's wait also ends as soon as settings are pending and the viewer count reaches zero (`deferred_apply_stop`, `sleep_or_kill(stop=)`), so deferred changes apply within about a second of the last viewer leaving instead of waiting for the next heartbeat.
* **Watchdog**: a viewer connected with no video for `FRAME_START_TIMEOUT_S` (15 s) restarts selkies. `Escalation` (3 restarts in 10 minutes) restarts the whole GNOME seat only if it no longer answers D-Bus.
* **Standby selkies**: on the GNOME seat a second, idle selkies is kept booted; a refit promotes it to avoid a process start inside the viewer's hold.
* **Sidebar transport**: the selkies sidebar can switch a viewer to WebRTC in place (`POST /api/switch`). The gateway records a successful switch in the `stream-mode` file, the engine starts selkies in that mode, and the agent respawns the standby when the file changes (the live selkies is untouched). A portal transport change clears the file.

* **Stale standby** (agent 0.9.41): the refit wakes the loop before `sync_stream_mode` runs, so a warm standby started in the old transport could be promoted and kill a freshly switched WebRTC selkies. The supervisor now calls `sync_stream_mode` right before the standby is promoted, so a stale standby is dropped first.
* **Backoff**: selkies crash restarts back off 2 s doubling to 60 s.
* `doctor` prints pass/fail checks (config, venv, selkies, GPU node, audio monitor, service, gateway port, TLS pin, server reachability) plus advisory host tuning.

### Heartbeat exchange

![Sequence: the agent supervisor reads gateway state and posts heartbeats to the backend every 30 seconds](../assets/diagrams/build-agent-2-light.svg#only-light)
![Sequence: the agent supervisor reads gateway state and posts heartbeats to the backend every 30 seconds](../assets/diagrams/build-agent-2-dark.svg#only-dark)

## Page shims and WebRTC

Besides the shims listed under the gateway, both transports get:

* **`styx-lockcursor`** (`gateway_html.py`): selkies' embedded-cursor switch (`SET_NATIVE_CURSOR_RENDERING`) is dropped, because GNOME's portal then draws no cursor on the headless monitor. While the pointer is locked the shim draws selkies' own cursor sprite client-side, positioned from selkies' **pointer echo** (the server's true pointer) plus the relative moves sent after the echo's sequence number; without an echo it sums deltas. The echo needs the patched pixelflux ([Upstream](upstream.md#patched-wheels-extra_wheels)).
* **Game mode** (`gamemode.py`, `POST /styx/gamemode`): pins the seat at screen resolution, swallows `r,` resizes and WebRTC `/styx/refit` so entering fullscreen does not refit and restart selkies mid pointer-lock. The pin clears when game mode ends or the last viewer leaves. Keyboard Lock state and Esc/pointer-lock/fullscreen transitions are logged as `gamemode diag:`.
* **`codecpref.py`** (`CODECPREF_JS`): wraps `RTCPeerConnection.createAnswer`, probes each offered video codec with `mediaCapabilities.decodingInfo` (`powerEfficient` = hardware) and calls `setCodecPreferences` so hardware-decoded codecs come first. Without it a browser lacking AV1 hardware decode answers AV1 (software listed) and stutters. selkies then moves the display to the answer's first codec. One encoder per display: with two different browsers the last to connect picks the codec.
* **`codecpref.py`** (`CODEC_AUTO_JS`, 0.10.2): adds **Auto** to the sidebar's native `#encoderSelect`, the default. Auto drops stored encoder picks before selkies reads them and leaves the answer to `CODECPREF_JS`. Any other pick sets `styx_codec_manual` in `localStorage`, and `CODECPREF_JS` then leaves answers alone so the pick holds across reconnects. Going back to Auto moves the server to the menu's top codec, then reloads.

**Transport rules.** The portal transport is the default; the sidebar may override it per browser. The gateway answers 409 on WebRTC signalling only while the TURN budget is reached (selkies' own "server serves WebSockets" signal, so the client flips back once). The WebRTC shim arms when a signalling socket opens and gives sidebar sessions refit, idle and max-session cuts and relay metering. TURN is offered on any transport while under budget, and selkies' public demo relay is blanked in every mode.

## Gateway (`gateway.py`)

An aiohttp reverse proxy bound to the LAN port, forwarding to selkies on loopback
(`selkies-port` file is re-read per request, so standby promotion is seamless).

| Concern | Behaviour |
|---------|-----------|
| **Auth** | HTTP Basic on every request (`STYX_GW_USER`/`STYX_GW_PASSWORD`, passed by env, not argv). Traefik injects it for portal users. |
| **Idle enforcement** | Authoritative: closes a tab's socket with code `4001` after `idle_timeout_s` without input from that tab. Config from `STYX_GW_IDLE_*` env; a page-side watchdog shim shows the "pausing soon" countdown `idle_warn_lead_s` earlier. |
| **Viewers / busy** | Each tab has a stable `styx_vid` (stripped before reaching selkies). A new controller tab is refused with close code `4003` while another had input within the idle timeout (300 s when idle enforcement is off); the first seconds of a socket (`CONNECT_QUIET_S`) do not count as input. `role=viewer` shared connections are exempt. |
| **Size owner** | `SizeOwner` in `refit.py`: the controller owns the seat size; released when it leaves. |
| **Refit** | See [below](#refit-and-scale-chain). |
| **State file** | `gw_state.json`: active connections, last input, `stream_starving`; read by the supervisor each pass. |
| **Keep-alive** | WebSocket pings every 30 s keep hidden tabs alive through proxies. |

### Request routing

![Gateway request flow: Basic auth check, routing, WebSocket upgrade handling and forwarding to selkies](../assets/diagrams/build-agent-3-light.svg#only-light)
![Gateway request flow: Basic auth check, routing, WebSocket upgrade handling and forwarding to selkies](../assets/diagrams/build-agent-3-dark.svg#only-dark)

### Injected shims (`gateway_html.py`)

The gateway rewrites selkies' HTML to add:

* `inject_title` / `inject_favicon`: hostname title and the workstation icon;
* `inject_idle_watchdog`: idle countdown and "I'm here" handling; includes a **visibility shim** so a hidden iframe does not send STOP_VIDEO (which caused black "Waiting for stream" screens; `VIS_GRACE_MS`);
* `inject_cursor_hide`: hides the server-drawn cursor on the seat (browser draws it);
* `inject_touch_scroll`: touch scrolling for mobile browsers;
* `refit.inject_reload`: per-tab id plus reload on refit.

## Engine (`engine.py`)

`build_selkies_cmd(cfg, internal_port, seat)` returns `(argv, env)`. Secrets travel
by env, never argv. Highlights:

* `--mode=websockets`, `--enable-basic-auth=false` (gateway owns auth), `--second-screen=false` (`true` only for the GNOME seat, see [Two screens](#two-screens-gnome-seat)); printing, microphone, webcam, gamepad and 10-bit are disabled and locked.
* **Encoder list**: `--encoder=<hw encoders...>,h264enc`. selkies tries them in order and steps down to the first the browser can decode: AV1 -> HEVC -> H.264.
* **Probe** (`hw_encoders`, cached per render node): `vainfo --display drm --device <node>` lists VA-API encode profiles (`VAProfileAV1` -> `av1enc`, `VAProfileHEVC` -> `h265enc`). If VA-API shows neither, NVIDIA is probed by `nvidia-smi --query-gpu=compute_cap`: AV1 from compute capability 8.9 (Ada), HEVC from 5.2 (Maxwell 2). With no GPU node only H.264 is offered; software AV1/HEVC are never advertised because they would pin the CPU.
* DRI node flags and `SELKIES_USE_CPU=false|locked` keep the GPU encoder on.
* **Bitrate**: `--video-bitrate=<kbps>,<lo>-<kbps>`; the admin value is default and ceiling (default 50 Mbps, floor 1 Mbps). Rate control is CBR; paint-over re-sharpens text when the screen settles. 4:4:4 chroma is opt-in.
* **Audio**: the seat uses a null sink `styx-seat` so seat audio never reaches host speakers; its monitor is the capture device.
* **Stream override hook**: `stream_override.apply_stream_override()` appends flags from `<install>/stream-override.json` (`{"args": [...]}`) to selkies' argv, on both engines and in every mode; the last value wins. The A/B harness uses it to swap encoder and bitrate without touching the seat. Dev only; production settings still come from the portal.
* `seat_selkies_main()` (`python engine.py <selkies args>`) wraps selkies for the GNOME seat: routes clipboard calls to `seat_clipboard`, and installs the `shallow_pipe` patches (owner lag gate, congestion tracing) when `selkies.__version__` is the one they were written for.

### selkies 2.3 engine (`engine_rs.py`)

`stream_settings.engine` picks `rs` (default, selkies 2.3.0 binary in
`<install>/engines/selkies-2.3.0`) or `py` (selkies 2.2.1 in the venv).
`effective_engine()` is the single decision: `rs` only when selected **and** the
binary answers `selkies 2.3.0`; otherwise 2.2.1 runs and the log says why. The
launcher, the gateway (`STYX_GW_ENGINE`), health and `doctor` all use it.

* **App compositor pinning**: selkies 2.3 adopts the single other live
  `wayland-*` socket in `XDG_RUNTIME_DIR` as the "app compositor" and sends input
  and clipboard there. The GNOME seat therefore runs rs with a private runtime dir
  (`$XDG_RUNTIME_DIR/styx-rs/<random>`, links to `bus` and PipeWire only, Pulse via `PULSE_SERVER`,
  the seat socket passed as an absolute `--wayland-host-display`); dead dirs are
  pruned at the next launch. The labwc seat pins `--app-wayland-display` to
  selkies' own socket. Mirror mode has no Wayland compositor.
* **Clipboard on the GNOME seat needs seat X11 on**: rs syncs the clipboard
  through the seat's own Xwayland (`DISPLAY`/`XAUTHORITY`). With seat X11 `off`,
  or Xwayland in `fallback`, rs has **no clipboard**; 2.2.1 (`py`) still bridges it
  through Mutter's RemoteDesktop API.
* **Engine flips** wait, like other settings, until the last viewer leaves; until
  then crash restarts, the standby and refit promotions stay on the running
  engine, so the page, gateway shims and selkies always match.
* **Web carrier** `selkies-web-2.3.0-styx1` (upstream 2.3.0 client + PR #694,
  the reconnect cursor relock) is optional: without it rs serves its built-in
  client and `doctor` says so. Remove once a selkies release contains #694.

## Seats

### Xwayland on the GNOME 50 seat

Mutter 50 starts Xwayland **on demand** whenever `sd_pid_get_user_unit()` succeeds, and the seat always runs inside `styx-agent.service`. On-demand Xwayland deadlocks gnome-shell (seen at startup and when a Steam game launched), after which selkies blocks on the full Wayland accept queue and never answers.

* **Eager Xwayland**: `xwl_eager` is an `LD_PRELOAD` shim that makes that call return `-ENODATA` for the seat's gnome-shell, so mutter takes the standard mandatory path. It unsets `LD_PRELOAD` in a constructor so apps do not inherit it.
* **Detection** (`seat_gnome.py`): the shell probe is `Properties.Get org.gnome.Shell ShellVersion`, which the main loop must dispatch (`Peer.Ping` is answered by a GDBus thread even when the loop is dead). With Xwayland on, `STRIKES` (3) consecutive failed probes, or a ready-timeout after bus and socket are up, count as the deadlock.
* **Fallback**: write the `seat-no-x11` marker under the install dir (`<gnome-shell --version>|eager`, so a GNOME upgrade or a switch from on-demand retries X11 once) and restart the seat with `--no-x11`. `stop()` always SIGKILLs the process group because a hung shell ignores SIGTERM (stuck-shell kill after 5 s).
* **Setting**: `seat_x11` (`auto` | `off`) in workstation stream settings ("X11 apps (Xwayland)"); health reports `seat_x11: on | off | fallback`.

* **Helper strikes** (agent 0.9.40): probes only catch a shell that stops answering. If the shell is up but the seat helper never reports its monitor (ScreenCast `CreateSession` fails), `ready()` returned False and the seat restarted every ~10.6 s (`HELPER_READY_S`) forever, never starting selkies. `GnomeSeat._helper_up()` now counts: with Xwayland on, `HELPER_STRIKES` (3) seat starts in a row whose helper fails write the `seat-no-x11` marker ("seat helper never came up"); the count resets when a helper comes up.

### GNOME seat (default)

![Seat stack from browser through selkies, xdg-desktop-portal and Mutter to headless GNOME and Wayland apps](../assets/diagrams/build-agent-4-light.svg#only-light)
![Seat stack from browser through selkies, xdg-desktop-portal and Mutter to headless GNOME and Wayland apps](../assets/diagrams/build-agent-4-dark.svg#only-dark)

* `seat_gnome.GnomeSeat` runs `dbus-run-session -- gnome-seat.sh`, starting `gnome-shell --headless` on socket `wayland-70` (snap AppArmor only allows `wayland-[0-9]*`) with a private session bus. `ready()` waits for the bus file, the socket and a D-Bus Ping.
* `seat_portal.py` runs under the **system** python (needs dbus-python, PyGObject, GStreamer `pipewiresrc`). It implements a portal backend `org.freedesktop.impl.portal.desktop.styx` for ScreenCast and RemoteDesktop on Mutter's own APIs, so **no consent dialog** appears. The cursor travels as metadata and the browser draws it. It also holds the seat's virtual monitor at WxH inside one RemoteDesktop + paired ScreenCast session that lives as long as the seat (`Monitor`). Every portal session borrows that session: screen 1 is the virtual monitor's **own** stream (source type virtual), and input (libei or Notify) and clipboard use its RemoteDesktop half. A size change reconnects the size-holding consumer with new caps (Mutter resizes the same monitor in ~100 ms).
* **Live resize** (agent 1.2.0): Mutter sizes a virtual monitor by the format its reader asks for, so an engine built with `docs/upstream/windows/0011` (shared by both engines) resizes the monitor over the stream it already reads: no second reader, no engine restart, the page's socket stays.
  * `engine_rs.resizes_live()` looks for `PIXELFLUX_SIZE_HOST_MONITOR` in the binary; `rs_cmd` sets it to `1` and the gateway gets `STYX_GW_LIVE_RESIZE=1`. The gateway then passes the owner's `r,WxH` on, fitted to the scale's step (`refit.grid_for`: 6 px at 1.5x and 3x, else 2).
  * The helper takes over the size it finds on `MonitorsChanged` (`Monitor.adopt`), re-applies the scale and writes `seat-size`.
  * If `seat-size` has not followed after `LIVE_CHECK_S` the old refit runs. An engine without the patch, and 2.2.1, always refit.
* **Size holder off the main loop** (agent 0.11.1, `seat_hold.py`): the holder's `pipewiresrc` state changes run on one worker thread, never on the GLib main loop. A blocking `set_state` there froze the helper for 20 s per refit (portal `Close`/`Start` and SIGTERM unanswered; `resize_live` 10 s + SIGTERM 10 s). A resize waits for the killed capture's `Close` before holding again (forced after 1 s), Start answers only once the holder let go, and a holder step stuck > 3 s exits the helper so the agent rebuilds the monitor.
  * Why not `RecordMonitor`: Mutter closes a monitor recording whenever the monitor's rectangle changes, position included, and keeps a RemoteDesktop session open around the dead stream, so the capture froze silently.
  * Two readers of one virtual stream fight over its format and size, so the size holder lets go while a portal session reads the monitor and holds it again when that session closes. The capture reads it at exactly the current mode (pixelflux `consume_size`), and the agent stops selkies before every resize.
  * Mutter's virtual stream `Parameters` carry only a `mapping-id`; the helper adds the logical size (pixels / seat scale). A 0x0 size would map every pointer point to 0,0 (the Activities hot corner).
* `seat_systemd.py` answers `org.freedesktop.systemd1` for gnome-shell and relays `snap.*.scope` units only.
* **Clipboard**: Mutter has no wlr/ext data-control, so `seat_clipboard.py` serves the seat clipboard (all flavours, capped 64 MiB each) from the RemoteDesktop session over a unix socket; `engine` points selkies' clipboard calls there.
* **Thumbnails** (`seat_thumb.py` + `seat_thumb_grab.py`): once a minute a long-lived system-python helper grabs one frame via Mutter ScreenCast/PipeWire, and the agent uploads a 1280-wide JPEG to `/api/agent/thumbnail`. The ScreenCast session is never stopped per grab because ending one froze gnome-shell 25-75 s on GNOME 50. The agent gives up (logged once) if the helper keeps failing.
* The seat needs GNOME Shell 46 or newer, `xdg-desktop-portal(-gnome)`, `dbus-run-session`, `gdbus`; `enroll.sh` does not install them. If missing the agent falls back to labwc.

### Two screens (GNOME seat)

* **Virtual source** (`seat_portal.py`): the ScreenCast portal serves the virtual source type (`AvailableSourceTypes` 5). A session selecting types bit 4 gets a Mutter `RecordVirtual` monitor recorded inside the seat's ScreenCast session, so Mutter gives it an EIS input region; Close stops just that stream and GNOME moves its windows back. `NotifyPointerMotionAbsolute` is routed per stream node.
* **pixelflux side** (`2.2.2+styx7`): offers one extra display when the portal serves virtual sources and Mutter's `DisplayConfig` is on the bus, grows it on a virtual portal session, and arranges Mutter's monitors where Selkies laid the displays out (temporary config; an unchanged layout is not re-applied, since every apply pauses the streams). Mutter gives each stream its own EIS absolute device, so pointer motion goes to the device whose region holds the point, aimed by each output's live position.
* **Scaled seats**: pixelflux offers no extra display when any host output's scale is above 1 (the arranger places a new monitor at scale 1, and a grown display's pointer goes by union-layout points). Follow-up work.
* **Placement**: a screen above or left moves screen 1 (Mutter refuses negative positions); screen 1 survives because it is captured from its own virtual stream.
* **Sub-display windows** (gateway): a page whose fragment starts `#display` reads the owner tab's id from sessionStorage key `styx_owner` (copied into the `window.open`ed window) and tags its socket `styx_sub=<owner>`. The gateway admits it only beside that live owner session: WebRTC, live (not dead or expired); WebSockets, a live controller (not a shared viewer). A sub has no seat hold, viewer record or idle clock of its own, and its input counts as the owner's activity. On WebSockets, sub frames have DPI rewritten to the seat's and `r,` is swallowed under game-mode pin. WebRTC sub relay bytes are metered separately. Subs close with their owner.
* **Engine**: `--second-screen=true` is passed only for the GNOME seat.

### labwc seat (fallback)

```
pixelflux (outer compositor, captured)
  └── seat Wayland socket
        └── labwc (nested WM; config generated into <install>/labwc)
              ├── swaybg (generated wallpaper), waybar top + bottom dock
              ├── nwg-drawer (app grid), xdg-desktop-portal(+gtk)
              └── host apps join the seat socket
```

Config generators are pure functions in `seat_labwc.py`
(`build_waybar_config`, `build_waybar_dock`, `build_root_menu`, `build_labwc_rc`,
`build_labwc_environment`, `build_autostart`, `wallpaper_convert_cmd`), each unit
tested. `clipboard_bridge.py` mirrors the clipboard between pixelflux's socket and
labwc's by polling.

Design decisions that still matter:

* **Config isolation**: the seat runs as the user, so `XDG_CONFIG_HOME` is never set; labwc gets `-C <install>/labwc` and waybar gets explicit `-c/-s`.
* **Server-built artifacts**: workstations never compile or add third-party apt sources. `scripts/build_agent_artifacts.sh` (needs only Docker, run on the portal host) builds `wheelhouse-x86_64.tar.gz` (selkies, pixelflux, pcmflux wheels for cp310-cp314 in a manylinux container; `EXTRA_WHEELS=<dir>` makes pip prefer patched local wheels over PyPI's, see [Upstream](upstream.md#patched-wheels-extra_wheels)) and `nwg-shell-x86_64.tar.gz` (`nwg-drawer`, via a golang + GTK3 container). They are registered in `services/artifacts.py::ARTIFACTS`, served at `/api/enroll/artifacts/{name}` and extracted by `enroll.sh`. `<install>/bin` is prepended to `PATH` by the agent.
* **nwg-drawer pinned to v0.5.2**: v0.6+ is GTK4, whose layer-shell libs are missing on Ubuntu 24.04. `fuzzel` is the fallback launcher, then the labwc root menu.
* **Bottom waybar dock instead of nwg-dock**: nwg-dock speaks sway IPC and fatals under labwc.
* **Dark mode three ways**: `GTK_THEME=Adwaita-dark`, `gsettings color-scheme prefer-dark`, and `xdg-desktop-portal(+gtk)` launched from `/usr/libexec` so browsers read `color-scheme`.
* **No Exit button** (it tore down the UI while the agent kept supervising) and **no desktop icons** (wlroots has no desktop-icon manager).
* **Wallpaper**: ImageMagick renders hostname, IP and OS over a sine-wave field; flat colour if ImageMagick is missing.
* **Per-package installs**: `SEAT_PKG` list installed one by one.

Refresh artifacts after changing the build script:

```bash
scripts/build_agent_artifacts.sh   # writes ./data/artifacts
docker cp data/artifacts/nwg-shell-x86_64.tar.gz <backend-container>:/app/data/artifacts/
```

## Refit and scale chain

The browser tells selkies its size with `r,WxH[,display]` messages. The seat
follows the controlling tab:

1. The gateway watches `r,` messages (clamped to 642x480 - 4096x2304 on a 6 px grid so Mutter offers the 1.5x and 3x seat scales, 16 px tolerance). Once a size has held `SETTLE_S` and differs from `<install>/seat-size`, it writes `<install>/refit-request` and aborts every client socket (browser sees 1006). A minimum interval (3 s) prevents thrash and `REFIT_HOLD_S` blocks handoffs right after a refit.
2. The supervisor wakes on the request, kills selkies (SIGKILL; it has nothing to flush), resizes the virtual monitor in place (`resize_live`) or rebuilds it (`refit`), promotes the standby selkies, and clears the request. The gateway holds new upgrades until then (`REFIT_WAIT_S`).
3. selkies reconnects in place (2.1+); a full page reload is covered by a hold page.
4. **Scale** (`seat_scale.py`): HiDPI browsers send device pixels, and DPI maps to a shared scale from `SCALES = (1.0, 1.5, 2.0, 3.0)` (ties round up). The scale is applied to GNOME through Mutter DisplayConfig (`apply_scale`), and selkies uses the same value so pointer mapping (`_abs` x scale) agrees. Since agent 0.10.0 libei is used on a scaled seat too: pixelflux 2.2.2 maps libei absolute motion into the stream's logical region (pixelflux#55). The portal `Notify*` path keeps its x scale. A scale change restarts selkies once panel clicks settle (`SCALE_SETTLE_S`). WebRTC settings ride the data channel, invisible to the gateway, so the page shim sniffs the DPI from `SETTINGS,`/`s,` sends and reports it on `styx/refit`; without that a phone's scale outlives it on the seat (agent 0.10.1).

Agent 0.10.0 removed `bundle_patch.py` and `engine.cap_still_raise` (both fixed upstream in selkies 2.2.0) and keeps `shallow_pipe.owner_gate`, guarded to 2.2.0.

![Sequence: a browser tab resize request flows through the gateway and agent to the seat and selkies](../assets/diagrams/build-agent-5-light.svg#only-light)
![Sequence: a browser tab resize request flows through the gateway and agent to the seat and selkies](../assets/diagrams/build-agent-5-dark.svg#only-dark)

!!! tip "Controller handoff"
    selkies keeps one controller and kills the previous one on a new connect.
    Without the `4003` busy gate a stale tab on another machine would
    ping-pong with the active session and trigger seat restarts.

## Uninstall

`styx_agent.py uninstall` (or standalone `uninstall.sh`) disables the service,
deregisters from the portal (best effort), and removes the unit, config, install
directory and the `.prev` upgrade backup. A `revoked` heartbeat tells the agent
to stop and print this command.

## Tests

`agent/tests/` (pytest; modules `importorskip` aiohttp/dbus so they run on a
bare box). Run with the backend venv; see [Testing](testing.md).
