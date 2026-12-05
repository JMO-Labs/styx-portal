# Selkies 2.3 (Rust server) migration plan

Status: refreshed 2026-12-05 against the **2.3.0 tag** (`17d85ae9`, released 2026-12-04).
Replaces the 2026-11-18 draft written against nightly `715df7cd`. Base code: agent 0.11.0
(`feat/seat-multi-display`, PR #452), which mini and GAME-01 both run today.

Legend: **V** = verified in 2.3.0 source/tag, **R** = release notes only, **?** = spike must answer.

## 1. What changed upstream

- One Rust executable; web client compiled in (gzip + ETag from memory). No `selkies` Python
  package, no in-process hooks. pixelflux + pcmflux live in the selkies repo and are linked in (R).
- Bare `selkies` (no args) = desktop session, not the server; exits 78 without a password (R).
- Assets: static binary, `selkies-2.3.0-x86_64-linux-gnu.tar.gz`, `py3-none-manylinux_2_17`
  wheel, .deb/.rpm. glibc floor 2.17 (ours: 2.34 gate in enroll.sh) (R).
- `enable_sharing` defaults **True** (`settings/table.rs:1087`) (V).
- Clipboard backends: X11 XFixes + wlroots data-control only. **No portal/Mutter clipboard** (V).
- All our pixelflux fork commits are in 2.3.0: #612, #631, #632, `1d4f530f` `886031d7`
  `497625c7` `634c0f8a` `94f938c0`, owner gate `33dea17a`, resize `61e05a7` `478429b` `aa412ee`
  (V, `gh compare`). Only `ec9a656` (Mutter 384x384 cursor meta) has no upstream match (?).

## 2. Breaking changes -> impact -> fix

| # | Change | Hits | Fix |
|---|---|---|---|
| B1 | No Python package / entry point | engine.py launcher, `seat_selkies_main` | exec binary with same argv; new `engine_rs.py` |
| B2 | No in-process hooks | SeatCapture clipboard, shallow_pipe owner gate, STYX-CC trace, argv override | see parity rows P-CLIP, P-GATE, P-CC, P-OVR |
| B3 | pixelflux linked in | `EXTRA_WHEELS` + `+styx8` wheel | retire fork (all upstream); verify `ec9a656` need |
| B4 | Client served from memory, gzip + ETag | gateway `</head>` injection | request `Accept-Encoding: identity` for `/`, drop ETag on rewritten page |
| B5 | Client rewritten (TS, new minified names) | 12 page shims (§3 B) | per-shim audit: drop / port / rewrite |
| B6 | Probe GET returns 204 (was 409 on mode flip) | gateway.py:393-395, gateway_webrtc.py:179-183 | re-derive mode-flip detection |
| B7 | `enable_sharing` default on, roles viewer/collaborator/controller | busy gate (4003), `role=viewer` | decision D1 |
| B8 | Packaging: binary/tarball, glibc 2.17 | wheelhouse, enroll pins, updater dist-info, doctor `venv/bin/selkies` | binary artifact + `--version` check |
| B9 | Log format `LEVEL:target:msg` (?) | `cc_report.py`, `soak.py`, stream-ab regexes | update regexes |
| B10 | `wayland_socket_index` default -1 | labwc seat | we pass it explicitly; no change (R) |
| B11 | Striped H.264 removed, turbo off by default | none used | none (R) |

Flags we pass (`engine.py` build_selkies_cmd) and `SELKIES_*` env: all present under the same
names in 2.3.0 per audit (R); spike confirms with `selkies --help` diff (step S2).

## 3. Feature parity matrix

Every row gets a test in the parity suite (§5) and must PASS on 2.3 before rollout.
Route: **same** = no Styx change expected; **port** = adapt our code; **up** = needs upstream; **D#** = decision.

### Streaming core
| ID | Feature | Today | 2.3 route | Test |
|---|---|---|---|---|
| P-WS | WebSockets stream, first frame < 3 s | selkies 2.2.1 | same | parity: connect |
| P-RTC | WebRTC + Cloudflare/generic TURN | `SELKIES_TURN_*` env | same (R) | parity: rtc (GAME-01 via TURN) |
| P-ENC | AV1→HEVC→H.264 probe, VAAPI + NVENC | `--encoder` list | same | parity: codec per box (mini VAAPI, GAME-01 NVENC) |
| P-AUTO | "Auto" encoder in sidebar + HW-first codec pref | codecpref.py shim | port | parity: sidebar Auto |
| P-BR | CBR bitrate ceiling, CRF, paint-over, fullcolor | flags/env | same | `--help` diff + stats |
| P-AUD | Audio via `styx-seat` null sink | pulsectl + flag | same | parity: audio bytes > 0 |
| P-MODE | Sidebar transport switch persists across restarts | `/api/switch` sniff | port (B6) | parity: switch + restart |

### GNOME seat
| ID | Feature | Today | 2.3 route | Test |
|---|---|---|---|---|
| P-HOST | Host capture of headless Mutter via portal | seat_portal.py | same | parity: connect |
| P-RESIZE | Seat follows browser size (refit, < 1 s, no freeze) | gateway refit + SIGKILL + standby + `resize_live` | **?** may simplify: 2.3 resize pacing + `selkies resize`; standby may go (cold start ~0.5 s R) | parity: resize ladder (the 2026-12-05 hang repro) |
| P-SCALE | HiDPI → GNOME scale, pointer mapping | `s,`/SETTINGS DPI rewrite | port (verbs present R) | parity: dpi 2 |
| P-2SCR | Second screen on virtual monitor | pixelflux styx8 | same (V) | parity: add screen + cross-drag |
| P-PTR | Absolute pointer via EIS, browser cursor | flags + styx8 | same (V) | parity: click targets |
| P-CLIP | **Clipboard both ways** | SeatCapture → seat_clipboard.py (Mutter RD API) | **up** or Xwayland route (D2) | parity: copy/paste text + image |
| P-CUR | Cursor hide CSS vs `--use-browser-cursors` | gateway_html.py:256-270 | **?** looks contradictory; re-check | visual |

### Gateway / session
| ID | Feature | Today | 2.3 route | Test |
|---|---|---|---|---|
| P-AUTH | Gateway owns Basic auth, selkies `--enable-basic-auth=false` | flag | same (V-audit) | parity: 401 without creds |
| P-OWN | One controller; 2nd tab gets 4003 busy; owner holds seat size | gateway busy gate | D1 | parity: two tabs |
| P-VIEW | Read-only viewer (`role=viewer`) | query param | port (3 roles) | parity: viewer can't input |
| P-IDLE | Idle warn/timeout, max session (4001 final) | gateway verbs classification | same if verbs unchanged; re-verify "no reconnect" on 4001 | parity: idle short timeout |
| P-STALL | Frame watchdog → selkies restart → seat restart | binary-frame sniff (0x01 audio) | port if framing changed (?) | parity: kill capture |
| P-FILES | Upload/download | gateway `/files` | same | parity: up/down 5 MB |
| P-GAME | Game mode (size pin, kbd lock, fullscreen) | `gamingModeUpdate` postMessage | port (marker present R) | manual |
| P-LOCK | Pointer-locked cursor | lockcursor shim (`webrtcInput` privates) | port/rewrite (most fragile) | parity js test |
| P-TOUCH | Two-finger scroll | touch shim → `sf,` | likely native `sf/sfe` → drop | phone manual |
| P-VIS | Hidden-tab connect fix | visibility shim | likely native `PAGE_HIDDEN/SHOWN` → drop | parity: background tab |
| P-UI | Tab title, favicon, idle overlay | gateway_html shims | port (DOM-level, low risk) | visual |
| P-GATE | Owner lag gate (100 ms budget) | shallow_pipe `_forward` patch | up (`33dea17a` in tag) → measure, drop | stream-ab A/B |
| P-CC | STYX-CC congestion trace | private method wrap | drop; use `/api/metrics` | n/a |
| P-OVR | stream-override.json flag injection | argv rewrite | port: plain extra args from agent | unit |

### Packaging / ops
| ID | Feature | Today | 2.3 route | Test |
|---|---|---|---|---|
| P-PKG | Enroll installs engine offline | wheelhouse tarball, pip `--no-index` | binary tarball artifact + SHA256 | fresh enroll on test box |
| P-UPD | Self-update | dist-info check (**bug: `+styx8` dir never matches → always full reinstall**) | `selkies --version` check | updater from 0.11 → new |
| P-DOC | Doctor checks | `venv/bin/selkies` | binary path + version | doctor run |
| P-ROLL | Rollback | n/a | per-workstation `engine` setting keeps 2.2.1 path one release | flip setting live |

## 4. Decisions (owner)

**Principle (owner, 2026-12-05):** rely on upstream as much as possible. Every gap goes
upstream first (PR, then wait/shepherd); a forked selkies binary only when no upstream route
exists, kept as one small rebased patch with a removal ticket.

**Decided 2026-12-05:** D1 keep Styx gate (`--enable-sharing=false`); D2 spike Xwayland route
first, upstream PR as fallback; D3 keep injection, prune native-covered shims; D4 fix resize hang
on 2.2.1 now (agent 0.11.1), resize ladder also a 2.3 parity gate.

- **D1 Sharing:** keep Styx busy gate + `--enable-sharing=false`, or adopt upstream roles and delete gate.
- **D2 GNOME clipboard:** (a) Xwayland route: our seat runs eager Xwayland, Mutter syncs its
  CLIPBOARD with Wayland, selkies watches X11 selections on a live Xwayland. Zero upstream work if
  its gate (`clipboard/mod.rs:323`) accepts host capture. Spike S4 decides. (b) upstream portal
  Clipboard PR. (c) small external bridge. (d) ship without clipboard (no).
- **D3 Shims:** keep `</head>` injection (fast, fragile to minified renames) or serve our own
  client build via `web_root` (stable, we own upgrades).
- **D4 Resize hang (open bug, agent 0.11.0):** fix on 2.2.1 now (repro ready), or ship only via 2.3
  if spike shows 2.3 refit path avoids it.

## 4a. Spike results (GAME-01 live, 2026-12-05)

- S1: 2.3.0 gnu tarball (sha256 OK), all libs resolve on Ubuntu 26.04; NVENC AV1 split across 2 engines on the RTX 4090.
- S2: all 19 flags + 15 `SELKIES_*` env we emit exist unchanged (`--encoder` list has a duplicate h264enc: pre-existing).
- S3: isolated seat, real gateway: connect + 9 resizes max 2.11 s (same as 2.2.1 + 0.11.1 fix). Live through portal/Traefik:
  WebRTC via Cloudflare TURN OK, WebSockets OK, `/api/switch` sniff OK, gateway shims still inject (codecpref diag fired).
  Owner: "feels snappier, especially in websockets mode".
- New 2.3 behaviour: congestion control starts at 4 Mbps and climbs to our 30 Mbps target on every connect.
- **P-RESIZE on WebRTC:** `r,` travels on the data channel, not our gateway's WebSocket: 2.3 asks 2560, seat stays 2556
  ("2560x1290 not applied"). Needs a WebRTC-side size hook.
- **D2 RESOLVED (no upstream, no fork):** no `--app-wayland-display` + `DISPLAY`/`XAUTHORITY` of the seat's Mutter Xwayland
  (`:0`, `-auth` from its argv) -> "X11 clipboard: XFixes event monitor active on :0"; owner confirmed copy/paste both ways.
  Formats: text/plain, text/html, image/png (no RTF); owner: docx bold, lists, tables survive. Cost: "Multiple candidate app-compositor sockets" warning spam.

## 5. Parity harness (built 2026-12-05, promote into repo)

Isolated seat on any GNOME box, never touching the live agent: temp install dir, private
`XDG_RUNTIME_DIR` (symlinks only to user PipeWire + bus), own dbus-run-session, `--no-x11`,
own ports. Real gateway + real selkies + supervisor copying the refit path + Playwright client.
Prototype: scratchpad `harness2.py` / `client.mjs` / `run.sh` (reproduced the 20 s freeze).

- Move to `e2e/parity/` with an `--engine={py,rs}` switch; one Playwright spec per §3 test.
- Output: `parity-<engine>-<host>.json` (row id → pass/fail/metric). Gate = all rows PASS on 2.3
  where they PASS on 2.2.1.
- Runs: mini (AMD Radeon 780M, VA-API) and GAME-01 (RTX 4090 NVENC; no node there → client runs on mini over LAN).

## 6. Phases

### S: spike on GAME-01 (isolated seat; live agent untouched)
- S1 Download 2.3.0 tarball, record `--version`, cold start ms.
- S2 Diff `selkies --help` vs every flag/env in `build_selkies_cmd`.
- S3 `engine_rs.py` builds argv; harness `--engine=rs`: connect, resize ladder, 2nd screen, audio, input.
- S4 Clipboard via Xwayland route (D2a).
- S5 Gateway: `/` gzip/ETag rewrite, probe codes, `/api/switch`, verbs sniffed.
Exit: every §3 row marked PASS / FAIL / NEEDS-WORK with notes.

### P1: engine switch (agent minor)
- `engine` setting: `py` (default) | `rs`. Old path untouched. Unit tests for argv parity.

### P2: shims + gateway
- One commit per shim: drop / port / rewrite (D3). Port node js tests (test_*_js.py) to the 2.3 client.
- B4 + B6 gateway changes. D1 implementation.

### P3: clipboard (D2), resize (D4)

### P4: packaging
- Backend serves pinned 2.3.0 tarball + SHA256 as artifact. enroll.sh: drop selkies/pixelflux/pcmflux pins,
  keep agent deps (aiohttp, pulsectl, python-xlib explicit). Updater + doctor use `--version`.
- Fix P-UPD dist-info bug now regardless (affects 0.11.0).
- Add agent/tests to CI (currently not run: ci.yml testpaths = backend only).

### P5: rollout
- GAME-01 `engine=rs` 1 week (parity suite nightly) → mini → default `rs` next minor.

### P6: cleanup
- Delete `seat_selkies_main`, SeatCapture, shallow_pipe.py, web-root pin, standby (if S3 says so),
  wheelhouse selkies entries, EXTRA_WHEELS docs, pixelflux fork branches.

## 7. Rollback
Per-workstation `engine=py` flips back without reinstall for one release (2.2.1 venv kept).
