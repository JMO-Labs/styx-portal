# Styx agent behaviour contract (for `styx-core`, Rust)

Scope: the OS-neutral behaviour of the Python workstation agent (`AGENT_VERSION = "1.1.0"`, `agent/styx_agent.py:20`).
`styx-core` must match it observably so the same backend, browser page and selkies engine work unchanged.
Source of truth is the code; every row cites `file:line` under `agent/` unless it starts with `backend/`.
Linux-only parts (GNOME/labwc seats, Xwayland, systemd, dbus, PipeWire, VA-API, xwl_eager) are excluded; where they
shape the contract only the **hook point** is named (marked `HOOK`). `§12` lists ambiguities/inconsistencies found.

Conventions: "install dir" = `cfg["install_dir"]`. All state files live in it. "atomic write" = write `<name>.tmp`,
then rename over `<name>` (`os.replace`). Times are Unix seconds (float) unless `monotonic` is stated.
JSON is written with Python `json.dumps` defaults (separators `", "`/`": "`) unless noted; readers must be tolerant.

---

## 1. Config file

Path `~/.config/styx-agent/config.json` (`styx_agent.py:23`). Loaded by `load_config` (`:30`) = `json.loads(read_text())`;
missing file: `uninstall` proceeds with `cfg=None`, `rollback` ignores it, every other command prints
`Config missing at <path> — re-run enrollment.` and exits 1 (`:557-576`). A malformed file is an uncaught exception.

| Key | Type | Writer / when | Notes |
|---|---|---|---|
| `server` | str (base URL, no trailing `/` needed) | enroll (`enroll.sh:421`) | `rstrip("/")` before use (`portal_api.py:39`) |
| `agent_token` | str | enroll, from `register` response | Bearer secret |
| `workstation_id` | str | enroll | not read by the agent |
| `port` | int | enroll (`register.port`, default `WORKSTATION_DEFAULT_PORT`) | gateway listen port (`agent_procs.py:55`) |
| `selkies_user` | str | enroll | gateway Basic-auth user (`SELKIES_USER` constant in backend) |
| `selkies_password` | str | enroll (`token_urlsafe(16)`) | gateway Basic-auth password |
| `mode` | str `"mirror"`\|`"seat"` | enroll (`$MODE`) | Linux; echoed in health `mode` and `seat_shell` fallback |
| `display` | str | enroll (`--force-display` or `""`) | Linux X11; `HOOK` capture target |
| `stream_settings` | object | enroll (initial), then **agent rewrites** on every heartbeat whose `stream_settings` differs (`styx_agent.py:402-406`) | §3.4; whole file rewritten with `json.dumps(cfg, indent=2)` (non-atomic `write_text`, perms unchanged) |
| `install_dir` | str | enroll | `~/.local/share/styx-agent` on Linux |
| `ca_pin` | str `"sha256:AA:BB:…"` or `""` | enroll | cert fingerprint, colon hex, optional `sha256:` prefix (`portal_api.py:31`) |
| `server_cert` | str path or `""` | enroll: `<config dir>/server-cert.pem` iff `ca_pin` set | PEM of the pinned server cert (§2.2) |
| `seat_socket_index` | int | agent, labwc seat only (`styx_agent.py:261-263`) | HOOK/Linux-only; preserve unknown keys on rewrite |
| `xauthority` | str | never written | optional, read by `engine._find_xauthority` (`engine.py:30`) |

Rules for `styx-core`: preserve unknown keys on rewrite; write atomically and keep owner-only perms (Python relies on
the file already being `chmod 600`, `enroll.sh:432`); enroll `--upgrade` keeps the file and reuses `ca_pin`/`server_cert` (`enroll.sh:45`).
`install_dir/state.json` (`styx_agent.py:25`) is separate: last heartbeat result, see §10.

Backend side of enroll: `POST /api/enroll/register` body `{token, hostname, lan_ip, platform, display_server, gpu_info,
os_info, agent_version, port?}` → 201 `{workstation_id, agent_token, subdomain, selkies_user, selkies_password, port,
stream_settings, heartbeat_interval_s}` (`backend/app/schemas.py:405-441`, `routers/enroll.py:77-122`); bad/used token → 401.
`platform` ∈ `linux|windows`; windows requires `display_server == "console"`.

---

## 2. Portal API client (`portal_api.py`)

### 2.1 Requests

| Fn | Method / path | Headers | Body | Returns | Timeout |
|---|---|---|---|---|---|
| `api(cfg, path, payload=None)` `:38` | `POST` if payload not None else `GET`; URL = `server.rstrip("/") + path` | `Authorization: Bearer <agent_token>`, `Content-Type: application/json`, `User-Agent: styx-agent` | `json.dumps(payload)` | `json.loads(body or "{}")` | **15 s** (`urlopen(timeout=15)`, total-ish per socket op) |
| `api_bytes(cfg, path)` `:50` | `GET` | `Authorization`, `User-Agent` only | – | `(bytes, content-type before ";" stripped, ETag with leading "W/" removed and `"` stripped)` | 15 s |
| `api_post_bytes(cfg, path, data, ctype)` `:61` | `POST` | `Authorization`, `Content-Type: <ctype>`, `User-Agent` | raw bytes | reply ignored (204) | 15 s |

`User-Agent` must be exactly `styx-agent` (Cloudflare 403s the default urllib UA, `portal_api.py:8`).
No redirect handling beyond urllib defaults (follows 3xx for GET/POST per urllib). No retry inside the client.

Agent endpoints used (backend `routers/agent.py`, mounted at `/api/agent`):

| Endpoint | Caller | Backend behaviour |
|---|---|---|
| `POST /api/agent/heartbeat` | main loop `styx_agent.py:380`, doctor `:512` (`{"status":"online"}`) | §3 |
| `GET /api/agent/icon` | `favicon.sync` `favicon.py:42` | image bytes + ETag (§4.7) |
| `GET /api/agent/update-manifest` | `agent_updater.main` `:146` | §9 |
| `GET /api/enroll/<remote>` and `/api/enroll/script` | updater download / full upgrade | §9 |
| `POST /api/agent/thumbnail` | seat_thumb (Linux seat, `HOOK`); `styx_core::thumb` after a heartbeat (Rust agent: the picture `/styx/thumb` kept) | JPEG only (`FFD8FF`), ≤ `ws_thumb.MAX_BYTES`, 204 |
| `POST /api/agent/deregister` | `uninstall` `styx_agent.py:541` `{}` | deletes workstation; `{"ok":true}` |

### 2.2 TLS trust (`_ssl_context` `:19`)

* `https` URL only (`url.startswith("https")`); plain `http` uses no context.
* If `cfg.server_cert` is non-empty **and** the file exists: `create_default_context(cafile=server_cert)` — the pinned cert is
  the **only** trust anchor (system store not loaded) — with `check_hostname = False` (hostname/SAN not checked; LAN IP
  certs). Chain verification (`CERT_REQUIRED`) stays on. Otherwise: default system trust **with** hostname checking.
* `check_pin(cert_file, ca_pin)` `:28` (doctor only): empty pin or cert path → `True`; else
  `sha256(DER(PEM cert)).hexdigest() == ca_pin.split(":",1)[1].replace(":","").lower()`. (Note: `split(":",1)[1]` requires the
  `sha256:` prefix; a bare hex pin raises IndexError — §12.)

### 2.3 Error handling

| Condition | Python behaviour | Where |
|---|---|---|
| Network/TLS/timeout/HTTP≥400 (`URLError` incl. `HTTPError`, `OSError`, `TimeoutError`) | heartbeat loop catches: writes `state.json` `{"ts","ok":false,"error":str(e)}`, prints `heartbeat failed: <e>`, then waits the **previous** `interval` (30 initially) and tries again. **No backoff, no jitter, no retry inside the pass.** | `styx_agent.py:417-420` |
| HTTP 401 unknown token | same as above (an `HTTPError`) – agent keeps retrying forever; there is no "unauthorized" handling | `backend/app/routers/agent.py:36-40` |
| Revoked | HTTP **200** with `state == "revoked"`, `stream_settings == {}`: see §3.5 | `routers/agent.py:49-52` |
| Non-JSON body / missing `state` key | uncaught `ValueError`/`KeyError` → agent crashes (supervisor restart) – do **not** replicate; treat as failed heartbeat (§12) | `styx_agent.py:388` |
| `favicon`/`agent_update` hooks | exceptions inside favicon sync are swallowed; `agent_update.on_heartbeat` is not guarded | `favicon.py:52` |

---

## 3. Heartbeat loop

### 3.1 Loop skeleton (`run`, `styx_agent.py:86-446`; one iteration = "pass")

1. (If pending deferred restart and (`apply_now` or no viewers)) apply restart plan (§3.4). `:264-291`
2. Engine supervise: restart dead engine (§7). Standby/gateway respawn: gateway respawn if `None` or exited (`:324-330`).
3. `selkies_ok`/`gateway_ok` = process exists and `poll() is None` (`:332,351`).
4. `last_error` bookkeeping: both ok → clear unless it starts with `"labwc"`; engine not ok and `last_error is None` →
   `"selkies not running — see logs/selkies.log"` (`:349-352`).
5. Stream-start watchdog (§7.4); if it fires the pass ends with `continue` (no heartbeat, no sleep).
6. Heartbeat POST (§3.2), response handling (§3.3–3.6).
7. Sleep `interval` seconds, interruptible (§3.7), then `cut_stream` (§5.9).

Initial: `interval = 30`, `backoff = 2`, first heartbeat happens in pass 1 **after** the engine/gateway have been spawned.
`interval = hb.get("heartbeat_interval_s", 30)` is applied only when the heartbeat succeeded **and** `stream_settings` did not change
(`:415`); `backoff` resets to 2 at the same point. Backend value: `WORKSTATION_HEARTBEAT_S` (`routers/agent.py:52,123`).

### 3.2 Request payload (`styx_agent.py:380-387`, `health_payload :57-78`)

```json
{"status": "online|error", "last_error": null|str,
 "health": { …fields below… }}
```
`status` = `"online"` iff `selkies_ok and gateway_ok` else `"error"`. The agent **never sends** `lan_ip` or `relay_reason`
(backend schema has both, `schemas.py:446,449`; §12). The backend ignores `status` (always sets `online`).

| `health` key | Type | Computation | Backend consumer |
|---|---|---|---|
| `mode` | str | `cfg.get("mode","mirror")` | – |
| `engine` | str | `"selkies-rs 2.3.0"` if effective engine is rs else `"pixelflux"` (`:61`). `HOOK`: Windows engine id string | – |
| `agent_version` | str | `AGENT_VERSION` | persisted as `ws.agent_version` if non-empty str (`routers/agent.py:67-70`) |
| `dri_node` | str | first sorted `/dev/dri/renderD*` or `""` (`engine.py:55`). `HOOK` | – |
| `selkies_alive` | bool | engine proc alive | – |
| `gateway_alive` | bool | gateway proc alive | – |
| `active_connections` | int ≥0 | `health.active_connections` `health.py:29`: `0` if gateway dead; else `gw_state.json["active_connections"]` if `int` and `≥0` else `0` (bool is NOT excluded here: `True` → counts as int 1; Rust: accept only non-bool ints) | occupancy; `0` clears `occupied_by/at` + `idle_disconnect_sent` |
| `idle_seconds` | float\|null | `health.py:69`: `null` if gateway dead, file unreadable, or `last_input_ts` not int/float; else `max(0.0, now − last_input_ts)` | idle backstop: `idle_enabled && conns>0 && idle_timeout>0 && idle_s ≥ idle_timeout && !idle_disconnect_sent` ⇒ sets `disconnect_pending`, reason `"idle"`, latch (`routers/agent.py:106-120`) |
| `turn_bytes` | int ≥0 | delta since previous call (§5.8) | `record_turn_usage`; `>0` ⇒ `mark_relayed` |
| `transport` | `"webrtc"`\|`"websockets"` | `health.py:62`: gw_state `transport` if truthy else `cfg.stream_settings.transport`; `"webrtc"` iff equals that string | – |
| `seat_shell` | str | `seat_shell or cfg.mode` | – (`HOOK`: Windows send `"console"` or mode) |
| `seat_restarts` | int | GNOME seat restarts, else 0 | – |
| `degraded` | bool | GNOME escalation flag, else false | – |
| `seat_x11` | str | GNOME seat info else `""` | – |
| `update` | object\|null | `agent_update.report()`: parsed `update-state.json` or `null` (§9) | `_apply_update_report` (§9.7) |

`health_payload` is called with `run_cfg()` = cfg with `stream_settings.engine = live_engine` forced (`styx_agent.py:127-130`).

### 3.3 Response (`WorkstationHeartbeatResponse`, `schemas.py:459-470`)

`{state: "ok"|"revoked", stream_settings: {…}, heartbeat_interval_s: int, disconnect_clients: bool=false,
disconnect_reason: "idle"|"logout"|"access"|null, icon_etag: str="", update: {"version": str}|null}`.

Handling order after a successful POST (`styx_agent.py:388-415`):

1. Write `state.json` `{"ts": now, "ok": true, "state": hb["state"]}`.
2. `state == "revoked"` → print the revoked message, `break` out of the main loop (§3.5).
3. `favicon.on_heartbeat(cfg, hb)` — uses `hb.get("icon_etag","")` (§4.7).
4. `agent_update.on_heartbeat(cfg, hb)` — `hb.get("update")` truthy ⇒ launch updater (§9.2).
5. If engine+gateway ok: `agent_update.confirm(AGENT_VERSION)` (§9.6).
6. `disconnect_clients` truthy → print `disconnect_msg(hb)` and `drop_clients` = terminate gateway (10 s grace, then kill), set
   `procs["gateway"]=None` so the next pass respawns it. Reason is shown only if in `{"idle","logout","access"}`, else
   `"unspecified"`: `server requested client disconnect (<r>); restarting gateway` (`agent_procs.py:118-130`).
7. `hb["stream_settings"] != cfg["stream_settings"]` (§3.4) ⇒ settings flow, then `continue` (skips `interval` update and the sleep, so the next pass,
   hence next heartbeat, is immediate).
8. Else `interval = hb.get("heartbeat_interval_s", 30)`; `backoff = 2`.

### 3.4 Settings diff → restart plan

Comparison is deep JSON equality (Python: `60 == 60.0` is equal; Rust must compare numbers by value, not representation).
On difference (`:402-413`):

```
old = cfg.stream_settings; cfg.stream_settings = hb.stream_settings
clear_stream_mode_on_portal_change(gw_state, old, new)      # unlink `stream-mode` iff old.transport != new.transport
write config.json
if pick_seat_shell(cfg) != shell_kind: pending_exit = True   # HOOK (Linux seat shell): agent exits 1 once applyable
pending   = merge_pending(pending, old, new)
apply_now = apply_now or must_apply_now(old, new)
if not apply_now and viewers_connected: print "settings changed; applying when the last viewer disconnects"
continue
```

| Item | Exact definition | Ref |
|---|---|---|
| `settings_restart_keys(old,new)` | base tuple `("selkies","standby","shell","clipboard","gateway")`. Add `"seat"` if any of `seat_shell`(default `"gnome"`), `seat_width`(2560), `seat_height`(1440), `seat_x11`(`"auto"`) differs after `(v or default)` normalisation. Else add `"portal"` iff `(new.seat_shell or "gnome")=="gnome"` and `parse_fps(old.framerate) != parse_fps(new.framerate)`. `seat`/`portal`/`standby`/`shell`/`clipboard` are Linux `HOOK`s; **portable minimum = `selkies` + `gateway`** | `agent_procs.py:142-159` |
| `IMMEDIATE_KEYS` | `("idle_timeout_s","idle_warn_lead_s","idle_timeout_enabled")`; `must_apply_now` = any differs (`old.get(k) != new.get(k)`) | `:173-177` |
| `merge_pending(p, old, new)` | `keys = settings_restart_keys(old,new)`; `p is None` → `{"old": old, "keys": keys}`; else `{"old": p["old"], "keys": ordered-unique(p.keys + keys)}` (earliest `old` kept) | `:199-206` |
| `restart_plan(pending, apply_now, viewers)` → `(keys_now, pending')` | no pending → `((), None)`; no viewers → `(all pending keys, None)`; viewers & !apply_now → `((), pending)`; viewers & apply_now → `(("gateway",), {"old":…, "keys": keys minus "gateway"} or None if empty)` | `:180-191` |
| `viewers_connected(state_path)` | gw_state `active_connections` is `int` and `> 0`; any read/parse error → `False` | `:162-170` |
| Apply condition (top of pass) | `(pending or pending_exit) and (apply_now or not viewers_connected)`; then `keys_now,pending = restart_plan(...)`; `selkies ∈ keys_now` ⇒ `live_engine = selected(cfg)` (engine flip only on full restart); each key in `procs` is `_terminate`d and set `None` (respawned by the normal pass); `apply_now=False` afterwards | `styx_agent.py:264-291` |
| Early wake | sleep wait stops when `(pending or pending_exit) and not viewers_connected` | `agent_procs.py:194-196` |

`gateway` is always in the restart set because idle/transport/TURN-pause config reaches the gateway only through its **launch env** (§4.1).

### 3.5 Revoked

`state == "revoked"`: print
`Revoked by server. Stopping. To remove this agent run:\n  python3 <install>/styx_agent.py uninstall`, leave loop, terminate all
children, exit 0 (`styx_agent.py:389-393,448-452`). Backend returns `stream_settings: {}` so the diff step is never reached.

### 3.6 Disconnect / icon / update triggers

* `disconnect_clients` — one-shot (backend clears after delivery, `routers/agent.py:122-127`); handled in 3.3 step 6.
* `icon_etag` — §4.7. `update` — `{"version": "x.y.z"}` only when backend `update_state == "requested"` and agent version ≠ target.

### 3.7 Sleep

`sleep_or_kill(gw_state, interval, step=0.5, stop=idle_apply)` (`agent_procs.py:111`) polls every 0.5 s and returns early when
`gw_state.json.kill` exists (§5.9) or the deferred-apply predicate fires (§3.4). SIGTERM/SIGINT only set `stopping`; the loop
exits after the current sleep (≤ `interval`) — not interruptible (§12).

---

## 4. Gateway HTTP (`gateway.py`)

Process: `python gateway.py <listen_port> <upstream_port>`; binds `0.0.0.0:<listen_port>` (`gateway.py:718-744`). aiohttp app with
`client_max_size=0` (unlimited request bodies, `:704`). Reconstruct from env (set by `build_gateway_cmd`, `agent_procs.py:33-57`):

### 4.1 Launch env (agent → gateway). Child env is **only** these keys (no inheritance)

| Env | Value from `stream_settings` / cfg | Gateway default when unset |
|---|---|---|
| `PATH` | agent's `PATH` or `/usr/bin:/bin` | – |
| `STYX_GW_USER` / `STYX_GW_PASSWORD` | `cfg.selkies_user` / `cfg.selkies_password` | required (KeyError) |
| `STYX_GW_STATE` | `<install>/gw_state.json` | `""` (no state file) |
| `STYX_GW_IDLE_TIMEOUT_S` | `str(ss.get("idle_timeout_s", 0))` | 0 (`int(x or "0")`) |
| `STYX_GW_IDLE_WARN_S` | `str(ss.get("idle_warn_lead_s", 60))` | 60 |
| `STYX_GW_IDLE_ENABLED` | `"1"` if `ss.idle_timeout_enabled` truthy else `""` | disabled; only `== "1"` enables |
| `STYX_GW_TRANSPORT` | `"webrtc"` iff `ss.transport=="webrtc"` else `"websockets"` | `""`⇒ treated `websockets` |
| `STYX_GW_MAX_SESSION_S` | `str(ss.get("max_session_s") or 0)` | 0 |
| `STYX_GW_WEBRTC_OFF` | `"1"` iff `ss.turn_budget_paused` truthy | off |
| `STYX_GW_SEAT_DIR` | install dir **only for the GNOME seat**, else `""` | `""` |
| `STYX_GW_ICON_DIR` | install dir | `""` (no favicon) |
| `STYX_GW_ENGINE` | `"rs"`/`"py"` effective engine | `""` |
| `STYX_FILES_DIR` | not set by agent | `~/Downloads` (expanduser) |

Hardening required in Rust: `idle_timeout_s`/`idle_warn_lead_s` may be JSON `null` (backend copies sys-setting values that can be
`None`, `ws_settings.py:107-112`); Python would stringify `"None"` and crash the gateway on `int()`. Treat null/invalid as default.
Gateway log line format: `YYYY-MM-DD HH:MM:SS gateway: <msg>` (`gateway.py:87`).

### 4.2 Auth (`gateway.py:94-102, 320-325`)

Middleware on **every** route (including WS upgrades and `/styx/*`): header `Authorization` must start with the exact, case-sensitive
`Basic `; remainder base64 decoded strictly (`validate=True`), UTF-8 decoded; compared to `"<user>:<password>"` with a
constant-time compare over bytes (`hmac.compare_digest`). Any failure → `401`, empty body, header `WWW-Authenticate: Basic realm="styx"`.
(Traefik injects the header for portal users; direct LAN visits get a browser prompt.)

### 4.3 Route table (`create_app`, registered `:704-716`; first match wins, aiohttp order)

| Route | Method | Handler | Notes |
|---|---|---|---|
| `/api/websockets`, `/websockets`, `/websocket` | GET | `ws_proxy` `:395` | WS upgrade → §4.5/§5; non-upgrade GET → `forward("/api/websockets"+("?"+qs if qs))` (selkies 2.0 mode probe; 409 passes through) |
| `/api/webrtc/signaling/` | GET | `WebRTCGateway.signaling` `gateway_webrtc.py:174` | `426 websocket upgrade required` if no `Upgrade: websocket`; `403 forbidden origin`; `409 WebRTC is paused (TURN budget reached)` when `STYX_GW_WEBRTC_OFF`; then §5.7 |
| `/styx/activity` | POST | `WebRTCGateway.activity` | §5.7 beacon |
| `/styx/refit` | POST | `WebRTCGateway.refit` | seat-only effect; always `204`/`400`/`403` |
| `/styx/opened` | POST | `WebRTCGateway.opened` / `misc::opened` | `{ms,page_ms,webrtc}`: how long a page took to show its first picture and to load, logged and nothing else; not sent by a tab that was hidden meanwhile; `204`/`403` |
| `/styx/gamemode` | POST | `GameMode.handle` `gamemode.py:16` | body ≤ 4096 B read; `403 forbidden origin`; `{diag:{…}}` → log `gamemode diag: <json[:400]>` + `204`; `{active,w,h,dpr?}` with `0<w*dpr,h*dpr≤20000` (round) else `400 bad size`; `204`. Pin stored only for size logic (seat); log `gamemode on: seat pinned at WxH` / `off: seat released to WxH` |
| `/styx/thumb` | POST | Rust gateway only (`misc::thumb`) | same origin rule as `/styx/gamemode`; `?styx_vid=` of the page in control, or in control until 5 s ago with nobody since, else `403`; body a JPEG (`FFD8FF`) ≤ 512 KiB, else `400`/`413`; `204`. Kept with the portal's `X-Styx-Uid` (whose stream it is) as `thumb.jpg` in the state directory until the agent sends both to the portal |
| `/styx/viewport` | POST | Rust gateway only (`misc::viewport`); the Python agent answers 404 | same body/origin rules as `/styx/gamemode`; `{w,h}` physical px, `0<w,h≤20000` else `400 bad size`; `204`. Reports the page's `r,WxH` stream request to `Platform::viewport` (Windows keeps it as a Parsec custom mode). `opening:true` (sent once as the stream page loads) is ignored while a viewer is connected, else it also calls `Platform::stream_opening`: Windows starts privacy mode then, so the displays switch while the page connects, and ends it with a lock if no stream follows within 20 s |
| `/` | GET | `index` `:554` | §4.6 |
| `/styx-favicon` | GET | `styx_favicon` `:585` | §4.7 |
| `/files`, `/files/{path:.*}` | GET (and HEAD) | `files` `:661` | **only registered if `files_dir` exists as a directory at startup** (§4.8) |
| `/{tail:.*}` | any | `http_proxy` `:640` | reverse proxy (§4.4); `POST *…/api/switch` with 2xx upstream also stores stream mode (§4.9) |

### 4.4 HTTP proxy semantics (`forward :605-638`)

* Upstream URL `http://127.0.0.1:<live_port>` + the **raw** (still percent-encoded) path+query (`yarl.URL(…, encoded=True)`); no re-encoding.
* Request headers forwarded except (case-insensitive) `HOP = {host, connection, keep-alive, transfer-encoding, upgrade, authorization, origin, content-length, accept-encoding}` (`:125`); the Rust gateway forwards `accept-encoding`, so scripts leave the PC compressed, and marks a `200` under `/assets/` (content-hashed names) `Cache-Control: private, max-age=31536000, immutable`. So the gateway's Basic credential is never forwarded, and `Accept-Encoding` is stripped (upstream replies uncompressed). Cookies and everything else pass. Body: whole request body read first if present (`request.read()`); method passed as-is.
* Upstream session: `auto_decompress=False`, `ClientTimeout(total=None, sock_connect=10)` (`:91`): 10 s connect, **no total/read cap** (long downloads). `allow_redirects=False`.
* Response: status as-is; headers as-is minus the same `HOP` set (so `Content-Length`/`Transfer-Encoding` dropped; body streamed in **64 KiB** chunks via a `StreamResponse`); repeated headers (e.g. `Set-Cookie`) preserved (multidict).
* `Location` rewrite (`_relative_location :594`): if it starts with `/` and not `//` → made **relative to the request path** (`posixpath.relpath(path, dirname(request.path) or "/")`, keeping a trailing `/` and the `?query`) so a `/w/<slug>` portal prefix survives; absolute/`//` URLs untouched.
* Errors: connect failure/`ClientError` before headers → `502` text `stream backend unavailable`; `asyncio.TimeoutError` → `504` text `stream backend timed out`; failure **after** headers were sent → force-close the connection (never a second response).

### 4.5 WebSocket proxy semantics (stream socket `ws_proxy :395-552`, signaling `gateway_ws.raw_ws_proxy`)

| Aspect | Value |
|---|---|
| Upgrade check | `Upgrade` header lower-cased `== "websocket"`; else plain-HTTP forward (above). Raw proxy: `426 websocket upgrade required` |
| Same-origin (WS upgrades, beacons, gamemode, signaling) | `same_origin` `gateway_ws.py:14`: no `Origin` header ⇒ allowed (non-browser; auth still applies). Else `Origin` host == `request.host` host **and** explicit ports equal (explicit only: `https://x` vs Host `x` match; `https://x:8080` vs `x` do not; `http://127.0.0.1:18444` vs `127.0.0.1:18444` match). Fail ⇒ `403` text `forbidden origin` (log `ws reject: origin <o!r> != host <h!r>`). Not applied to plain HTTP proxy routes |
| Query handling | `styx_vid=<v>` and `styx_sub=<v>` params are removed from the upstream query (raw split on `&`, empty parts dropped, order kept); the rest forwarded verbatim as `?qs` (§5.1) |
| Upstream URL | `ws://127.0.0.1:<live_port>/api/websockets[?qs]` (always this path, even for the `/websockets` aliases); signaling: `/api/webrtc/signaling/` |
| Upstream connect failure | `502` text `stream backend unavailable` (HTTP response, before the client handshake completes) |
| Client-facing WS | stream socket: `max_msg_size=0` (no limit), `compress=False` (no permessage-deflate: frames are H.264), `heartbeat=6.0 s` (`WS_HEARTBEAT_S`; aiohttp closes ≈ 1.5×heartbeat after last frame; keeps proxies from idling the socket). Signaling/raw/sub: `max_msg_size=0`, heartbeat 6.0 (signaling) / none (raw), compression left at library default |
| Upstream-facing WS | `ws_connect(..., max_msg_size=0)`, no extra headers/subprotocols forwarded |
| Message types | `TEXT` and `BINARY` forwarded unchanged (except rewrites below); any other type (close/error) ends that direction and closes the opposite socket (default close code 1000, **peer close codes are not mirrored**) |
| Pumps | two directions + `idle_closer`, run under `gather(return_exceptions=True)`; finally block: `conns -= 1`, log, detach viewer, close sub-windows if the vid has no socket left, write state, close upstream |
| Client IP for logs | `CF-Connecting-IP`, else first of `X-Forwarded-For`, else socket peer |
| Live upstream port | `live_port()` re-reads `<seat_dir>/selkies-port` **on every request/connect** (`gateway.py:117-123`): `int(text.strip())`, any `OSError`/`ValueError` ⇒ the CLI `upstream_port`. Only active when `STYX_GW_SEAT_DIR` is non-empty (file path = `<seat_dir>/selkies-port`). Agent writes it atomically (`styx_agent.py:134-148`: tmp + replace, only if value changed, log `selkies port published: <p> (was <old|unset>; <why>)`) |

Stream-socket client→upstream rewrites exist only with `seat_dir` set (`HOOK`, Linux seat): `s,<dpi>[,disp]` and `SETTINGS,{json}`
`scaling_dpi` are rewritten to the seat DPI; `r,WxH[,…]` is swallowed (refit). Without `seat_dir` (Windows/mirror) the stream is a pure pass-through
apart from activity/frame tracking.

### 4.6 `GET /` (index) (`:554-583`)

1. If `refit_file` (`<seat_dir>/refit-request`) exists (seat only) → `200` hold page (`HOLD_HTML`, `Cache-Control: no-store`, `X-Styx-Hold: 1`) **without** contacting upstream.
2. `GET http://127.0.0.1:<live_port>/` with **no headers**, no redirects, total timeout **15 s**.
3. Upstream status ≠ 200 → same status, upstream body, and only `Location` copied (no other headers, no injection).
4. `ClientError` → seat: hold page (200); else `502 stream backend unavailable`. `TimeoutError` → `504 stream backend timed out`.
5. Else inject (§6) and return `200 text/html` (aiohttp adds `charset=utf-8`).

### 4.7 Favicon (`favicon.py`, `gateway.py:585-592`)

* Cache dir = install dir: files `favicon` (bytes), `favicon.type`, `favicon.etag`; each written atomically (`.tmp`+replace); order: type, bytes, **etag last** (marks complete) (`favicon.py:42-47`).
* `sync(cfg, install, etag)`: `etag` empty or equal to cached `favicon.etag` ⇒ no-op (`False`). Else `GET /api/agent/icon` via `api_bytes`; accept only content-type ∈ `{image/png, image/svg+xml, image/x-icon, image/webp}`, non-empty, `len ≤ 512*1024`; store etag = response ETag (fallback to the heartbeat's). Any exception ⇒ print `favicon sync failed: <e>`, return `False`, retry next heartbeat; old cache kept.
* `read(install)` → `(bytes, type, etag)` or `None` if any of the three files unreadable.
* `GET /styx-favicon`: `404` if no icon; else `200` body, `Content-Type` = stored type, headers `Cache-Control: no-cache`, `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox`.
* Index injects `<link rel=icon href="styx-favicon?v=<etag>">` shim (§6) when an icon is cached (relative URL: pages live under `/w/<sub>/`).

### 4.8 Files listing (`:661-692`)

`base = Path(files_dir).resolve()`; `target = (base / rel).resolve()` (symlinks resolved) where `rel` = `{path}` (decoded by aiohttp).
* `target` not `base` and not inside `base` (`is_relative_to`) → `403`. File → `FileResponse` (aiohttp: Range/ETag/`Content-Type` by extension). Not a dir → `404`.
* Directory requested without trailing `/` → `301` with **relative** `Location: <quote(target.name)>/`.
* Listing: entries sorted dirs first then `name.lower()`; HTML exactly:
  `<!doctype html><meta charset='utf-8'><title>Files</title><style>body{font:14px sans-serif;background:#fff;color:#222;padding:1.5em}li{margin:.25em 0}</style><h2>{html.escape(str(target))}</h2><ul>{up}{rows}</ul>`;
  row `<li><a href="{quote(name)}{"/" if dir}">{escape(name)}{"/" if dir}</a></li>`; empty ⇒ `<li><em>empty</em></li>`; `up` = `<li><a href="../">../</a></li>` unless target is base. Links are relative (survive `/w/<sub>` prefix). `Content-Type: text/html; charset=utf-8`.
* Quirk: `GET /files` (no slash) redirects to `<basename>/`, which resolves to `/<basename>/` not `/files/` (§12).

### 4.9 Stream-mode persistence (`:640-660`)

After a **2xx** upstream response to `POST <anything>/api/switch`: parse request JSON `{"mode": …}`; if `mode ∈ {"webrtc","websockets"}` and `STYX_GW_STATE` set ⇒ atomic write of the bare string (no newline) to `<dirname(state_file)>/stream-mode` (`stream-mode.tmp` then replace); log `viewer switched transport to <m> (kept for restarts)`. Parse failure/invalid/non-2xx ⇒ nothing. A body with `"auto": true` (the page's own fallback) is forwarded but never stored.
Reader `health.read_stream_mode` `:20`: `strip()`ped content must be in the same set else `None`.

---

## 5. Gateway viewer logic

### 5.1 Identity (`viewers.py`)

* `styx_vid` query param = per-browser-tab id (`MAX_VID = 64` chars, truncated; **raw, not URL-decoded**; first occurrence replaced last wins since loop overwrites). Missing ⇒ `ws<uuid4 hex>` (stream) / `wr<uuid4 hex>` (signaling). `split_vid(raw_qs, fallback) -> (qs_without_vid, vid)`.
* `styx_sub=<owner>` (`split_sub`): **URL-decoded** (`unquote`), truncated to 64. Present (even empty) ⇒ the socket is a **sub-display window** bound to owner tab `<owner>`; absent ⇒ `None`.
* Where the tag comes from: stream sockets only get `styx_vid` from the `styx-refit` shim (§6) which is injected **only when `seat_dir` is set**; the WebRTC shim always tags signaling. Without the refit shim every WS gets a random vid (§12).
* Viewer record: `{vid, socks:set, size, dpi, timer, gone, shared:bool, last_input:float=0.0}`; `Viewers.by_vid` insertion order = connect order; `live()` = records with ≥1 socket.

### 5.2 Role and busy rule (`gateway.py:408-421`, `viewers.py:78`)

* `shared` = the string `role=viewer` is an element of `qs.split("&")` (exact match, after removing styx_* params). Shared ⇒ never busy-checked, never owns size/scale, never counted as busy-holder.
* `hold` = `idle_timeout_s` if `idle_enabled and idle_timeout_s > 0` else `BUSY_HOLD_S = 300.0`.
* `busy(vid, now, hold)` = ∃ record `r` in `live()` with `not r.shared and r.vid != vid and now - r.last_input < hold`. `last_input` defaults 0 ⇒ a tab that never sent real input never blocks.
* Busy & not shared ⇒ **before** connecting upstream: accept the WS handshake, log `ws reject vid=<8> from=<ip>: seat in use by another tab`, close with code **4003**, reason `superseded: in use on another device`. Same vid reconnecting is never busy (refit/network reconnect).
* Signaling uses the same `viewers.busy(sid, now, hold_s)` with identical `hold_s`; refusal also 4003 with the same reason.
* **Take-over (both gateways)**: query `styx_takeover=1` skips the busy check (ignored for `role=viewer`); `styx_dev=<label>` (percent-decoded, ASCII letters/digits/space/`-`/`.`, ≤ 32) names the device, else it is derived from `User-Agent` (iPhone, iPad, Android, Windows, Mac, Linux, `another device`). Both are stripped before the upstream URL. After the hold/ended checks and **before** connecting upstream the other non-shared vids' sockets are closed `4004 moved:<label>`; a `Handover` guard keeps the connection count from reaching 0 (privacy mode) until the new socket is counted. A take-over < 1.5 s after the previous one (when another device is connected) is refused `4003 busy:<label>`. Signaling exempts `role=viewer` from the busy check like the stream socket.
* Seat-pending wait: if `refit_file` exists, poll every `REFIT_POLL_S = 0.02` up to `REFIT_WAIT_S = 5.0` before proceeding (seat only).

### 5.3 Close codes (exact)

| Code | Reason bytes | Where / meaning | Client behaviour |
|---|---|---|---|
| **4003** (`refit.BUSY_CODE`, `refit.py:14`) | `busy:<label of the active device>`, or from the Python gateway `superseded: in use on another device` to a page that sends no `styx_dev` (label ≤ 32 chars) | busy refusal (stream and signaling); also a take-over refused by the 1.5 s guard | do not auto-take-over; Rust page shim offers Take over / Watch |
| **4004** (Rust gateway) | `moved:<label of the new device>` | sent to every socket of the other non-shared vids when a connection with `styx_takeover=1` takes the stream over (stream and signaling); `role=viewer` sockets stay. On signaling, a new `role=viewer` vid closes the other viewers' sockets the same way (the engine keeps one WebRTC viewer) | page shim shows "Moved to X" + Take back; no reconnect |
| 4003 | `no owner session` | sub-display (`styx_sub`) whose owner vid has no live non-shared socket (`gateway.py:356-361`; webrtc: owner missing/dead/no socks/expired, `gateway_webrtc.py:235-239`) | – |
| 4003 | `owner closed` | sub sockets closed when owner's last socket closes | – |
| **4001** (`FINAL_CODE`, `gateway_webrtc.py:23`; literal in `gateway.py:476`) | `idle timeout` | stream idle close (§5.4) | final: client must not reconnect |
| 4001 | `idle` / `max-session` | WebRTC session cut (`why` string) | final |
| 4001 | `session ended` | reconnect of an already cut (`dead`) WebRTC session id | final |
| 1006 (abnormal, no close frame) | – | seat refit abort of client TCP transports (Linux `HOOK`) | selkies reconnects in place |
| 1000 | – | normal close when the other side ended | – |
| HTTP 409 | `WebRTC is paused (TURN budget reached)` | signaling refused when TURN budget paused (selkies' own "serves websockets" status; a 403 caused reload loops) | flips to websockets once |
| HTTP 403 `forbidden origin`, 426 `websocket upgrade required`, 502 `stream backend unavailable`, 401 | | see above | |

### 5.4 Idle timeout / warn / max session

Idle enforcement active iff `idle_enabled and idle_timeout_s > 0` (`STYX_GW_IDLE_ENABLED=="1"`).

| Mode | Clock | Enforcement |
|---|---|---|
| WebSockets (`idle_closer :466-478`) | per tab: `idle = now − max(opened, rec.last_input)`; `rec.last_input` updated by real input only (`is_activity`, §5.5), ignoring input within the first `CONNECT_QUIET_S = 5.0` s of that socket (the connect burst) | when `idle ≥ idle_timeout_s` close **4001** `idle timeout`; loop sleeps `min(1.0, idle_timeout_s)`; log `ws idle-close vid=<8> after <n>s`. Applies to shared viewers too. Another tab's input does not reset this tab |
| WebRTC (`expired :78`, `_watch :265`) | per session id: `max(opened, last_activity)` where `last_activity` set by `/styx/activity` beacons with `active != false` (initial 0). Fail-safe: no beacons ⇒ idle | `idle_s` set only if `idle_enabled and idle_s>0`: `now − max(opened,last_activity) ≥ idle_s` ⇒ `"idle"`. `max_s>0 and now − opened ≥ max_s` ⇒ `"max-session"` (checked second; independent of idle toggle). Check loop sleep `min(1.0, idle_s or 1.0)`. On expiry: mark session `dead`, close all its sockets 4001 with `why` as reason, write kill flag `<state>.kill` = `why` (§5.9) |
| Max session (WebSockets) | – | `max_session_s` is **not enforced** on the WebSocket path (only WebRTC `expired`) |

Session age/idle clocks survive a signaling reconnect for `GRACE_S = 60.0` s (`_purge :84`: sessions with no sockets are dropped when `now − gone_at > 60`).

Warn UI: `inject_idle_watchdog` shim (§6) counts down locally from the same last-input moment; lead = `max(1, min(lead_s, timeout_s // 2))`.
Server `last_input_ts` (global, used by backend backstop) is set at gateway start, reset to `now` on each new stream socket, on each signaling attach, and on each qualifying input/beacon.

### 5.5 What counts as activity / frame

`is_activity(data)` (`gateway_html.py:308`): non-`str` (binary) ⇒ true. Else `cmd = data.split(",",1)[0]`; false iff `cmd.isupper()` (ASCII/Unicode uppercase, e.g. `CLIENT_FRAME_ACK`, `START_VIDEO`, `SETTINGS`) or `cmd.startswith("_")` or `cmd == "pong"`. Everything else counts (`m2`, `kd`, `cw`, `r`, `s`, …). Empty string: `"".isupper()` is false ⇒ counts.
`is_bare_motion(data)` (`:330`): `str`, `t=data.split(",")`, `t[0] ∈ {"m","m2"}`, `len(t) ≥ 5`, `t[3]=="0"` and `t[4]=="0"`.
`mark_input(data, rec)` (`gateway.py:294`):
1. not activity ⇒ return.
2. `last_input.ts = now`; `rec.last_input = now` if `rec` given (not given in the 5 s connect-quiet window; sub frames always credit the **owner** record).
3. Re-arm starvation: if `got_frame and now − last_frame > STALL_REARM_S (2.0) and not is_bare_motion(data)` ⇒ `got_frame=False`, `starve_start=now`, flush state, return.
4. Else throttle: write state if `now − flushed ≥ 5` s.

### 5.6 Starvation detection (watchdog input)

* **Frame** = a `BINARY` message **upstream→client** whose first byte ≠ `0x01` (`0x01` = pcmflux audio, flows while video is dead) — `gateway.py:455-460`. Text messages and client→upstream binary never count. `mark_frame` sets `last_frame = now` and, if `got_frame` was false, sets it true and writes state immediately.
* Arming: when `conns` goes 0→1 on a stream socket: `got_frame=False; starve_start=now; last_frame=now` (`:437-441`). WebRTC sessions don't arm it (no frames visible).
* State: `stream_starving = conns["n"] > 0 and not got_frame`; `starving_since = starve_start`.
* Agent side (`health.stream_starving_seconds :85`): gateway dead ⇒ `None`; `stream_starving` falsy ⇒ `None`; `starving_since` not number ⇒ `None`; else `max(0, now − starving_since)`.
* Watchdog rule (`styx_agent.py:347-379`, `FRAME_START_TIMEOUT_S = 15`, `agent_procs.py:140`): fire iff engine alive **and** `starving is not None` **and** `time.monotonic() − last_engine_restart ≥ 15` **and** `starving ≥ 15`. `last_engine_restart` starts at `-inf`; set to `monotonic()` on firing and after `cut_stream`. Action (non-seat): log `watchdog: viewer frameless <int>s — restarting selkies`, `_restart_engine` (terminate engine [+shell, clipboard], set None), `continue` (no heartbeat this pass). While still starving it re-fires every ≥15 s.
* A healthy static screen never trips it: starvation re-arms only on non-bare-motion input with no frame for >2 s.

### 5.7 WebRTC session tracking (`gateway_webrtc.py`)

* `POST /styx/activity` body ≤4096 B JSON `{sid, active?, relay_bytes?, sub?}`: origin check (403); invalid JSON/non-object ⇒ treated as `{}`; unknown/dead/no-socket `sid` ⇒ `204` no-op; `active is not False` ⇒ `last_activity = now`, viewer `last_input = now`, global `last_input_ts = now`; then relay credit (§5.8); always `write_state()`; `204`.
* `POST /styx/refit` `{sid,w,h,dpr?,dpi?}`: `400 bad size` unless `0 < round(w*dpr), round(h*dpr) ≤ 20000`; seat only effect (HOOK); `204`.
* Signaling WS: purge stale, refuse (§5.2) if dead/busy, connect upstream, `Session` created on first attach, `n` (added to `active_connections`) = Σ session sockets; log `webrtc open sid=<8> (n=<n>)`/`webrtc close …`.

### 5.8 TURN byte accounting

* Page reports cumulative per-session `relay_bytes` (client-observed bytes on selected relay candidate pairs). Accepted only if `int` (not bool) and `0 ≤ r ≤ MAX_RELAY = 10**13`.
* `credit(session, relay, now)`: if `relay > session.relay_last`: `cap = max(0, now − session.relay_ts) * 250e6 / 8 + 10**7` (`MAX_RELAY_BPS = 250e6`, `RELAY_SLACK_B = 10**7`); `turn_bytes += int(min(relay − relay_last, cap))`; `relay_last = relay; relay_ts = now`. Non-increasing values change nothing (counter resets are ignored). Sub-window counters (`sub` sid) live as long as their owner session.
* `gw_state.turn_bytes_total` = running total since gateway start. Agent: `health.turn_bytes` `:52`: total from state only if gateway alive and `int`, not bool, `≥0`, else `0`; returns `total − last_seen` if `total ≥ last_seen` else `total` (gateway restarted); `last_seen` is process-global in the agent (starts 0).

### 5.9 Kill flag

File `<STYX_GW_STATE>.kill` (i.e. `gw_state.json.kill`; `KILL_SUFFIX = ".kill"` in both `gateway_webrtc.py:31` and `agent_procs.py:86`), content = reason (`idle`|`max-session`). Written by gateway (`Path.write_text`, errors ignored). Agent: `kill_requested` = file exists (wakes the sleep); `cut_stream` reads text, deletes file (either error ⇒ no-op), logs `gateway cut a WebRTC session (<why>); restarting selkies`, then restarts the engine (non-seat: `_restart_engine`) and sets `last_engine_restart`.

### 5.10 `gw_state.json` (written by gateway; read by agent)

Path `<install>/gw_state.json`; atomic (`gw_state.json.tmp` + replace); I/O errors silently ignored. Written at gateway start (resets stale counts), on each socket open/close, on first frame, on throttled input (≥5 s), on re-arm, on each activity beacon, on signaling attach/detach.

```json
{"turn_bytes_total": 0, "transport": "websockets",
 "active_connections": 0, "last_input_ts": 1760000000.123,
 "stream_starving": false, "starving_since": 0.0, "ts": 1760000000.5}
```
| Key | Type | Meaning |
|---|---|---|
| `turn_bytes_total` | int | §5.8 total since gateway start |
| `transport` | `"webrtc"`\|`"websockets"` | gateway launch transport (`WebRTCGateway.transport`) |
| `active_connections` | int | stream sockets + signaling sockets (sub-window sockets excluded) |
| `last_input_ts` | float | §5.5; initialised to gateway start time |
| `stream_starving` | bool | `conns>0 and not got_frame` (WebSocket sockets only) |
| `starving_since` | float | `starve_start` (0.0 before first arm) |
| `ts` | float | write time |

Other files in the install dir shared with the gateway: `stream-mode` (§4.9), `selkies-port` (§4.5), `gw_state.json.kill` (§5.9), `favicon{,.type,.etag}` (§4.7); seat-only `seat-size`, `refit-request`, `seat-scale` (`HOOK`).

---

## 6. Injected HTML/JS shims (move to shared files unchanged)

Injection point: the **first** `</head>` of the selkies index HTML (`html.replace("</head>", X + "</head>", 1)`), so each later shim lands after earlier ones.
Fallback when `</head>` is absent: shims 1–3 are **prepended** to the document (`script + html`); shims 4–9 are no-ops. Order of calls in `index` (`gateway.py:572-581`):

| # | Shim (element id) | Source (file:lines) | Condition | What it does |
|---|---|---|---|---|
| 1 | title+visibility `<script>` (no id) | `gateway_html.py:12-47` (`%`-template: hostname JSON-escaped with `<`→`\u003c`, `VIS_GRACE_MS=12000`) | always | pins `document.title` = hostname (1 s poll); forces `document.hidden=false`/`visibilityState='visible'` for 12 s so START_VIDEO flows, then deletes the overrides and fires a `visibilitychange` (`window.styxRestoreVisibility`) |
| 2 | favicon `<script>` (no id) | `:233-254` (`%s` = JSON of `"styx-favicon?v=<etag>"`, `<`→`\u003c`) | an icon is cached | removes other `link[rel~=icon|apple-touch-icon]`, re-asserts ours (MutationObserver + 2 s poll) |
| 3 | idle watchdog `<script>` (no id) | `:50-103` (`%d` T, `%d` LEAD) | `idle_enabled and timeout_s>0` | overlay: "Disconnecting in Ns due to inactivity — move to stay" from `T−LEAD`; at `T` "Session timed out due to inactivity" + Reconnect button (`location.reload`); resets on mousemove/mousedown/pointerdown/keydown/wheel/touchstart; exposes `window.styxReset` |
| 0 | `styx-hidden` | `agent/shim_hidden.js` | always, before every other shim | while the tab is hidden, and until the values settle (≤ 1.5 s after it is shown), `devicePixelRatio` and `screen.width/height` read as last seen while visible, so a hidden tab never resizes the desktop (a Mac reports the laptop panel's density for a tab hidden on an external monitor) |
| 3b | `styx-takeover` | `agent/shim_takeover.js` (raw JS wrapped in `<script id="styx-takeover">` by `index.rs` and `takeover.py`, there first in `<head>`) | always (needs `</head>`), injected **before** `styx-webrtc`/`styx-refit` | innermost `window.WebSocket` wrapper: appends `styx_dev=<platform>` (and, for 15 s after a page URL carrying `styx_takeover=1`, `styx_takeover=1`; the param is then stripped from the page URL) to `/api/websockets` and `/api/webrtc/signaling` URLs, and `role=viewer` on a watching page (page URL `?role=viewer`, whose hash it sets to `#shared`; it also shows "Watching · Take control") (also `Worker.postMessage {type:'open'}`); first `close` listener swallows `4003 busy:<X>` → overlay "In use on X" with **Take over** (reload with `styx_takeover=1`) / **Watch** (reload with `role=viewer`), and `4004 moved:<X>` → "Moved to X" with **Take back**; `stopImmediatePropagation` so the page does not reconnect |
| 4 | `styx-webrtc` | `:106-143` (`WEBRTC_JS`) | always (`inject_webrtc(html, True)`) | inert until a WebRTC signaling WS opens. Tags signaling URL `styx_vid=<sid>` (+`&styx_sub=<owner>` for `#displayN` windows); posts `styx/activity` beacons (leading+15 s trailing on real input while visible; bytes-only `active:false` every 30 s) with cumulative `relay_bytes`; posts `styx/refit {sid,w,h,dpr,dpi}` (300 ms debounce) on resize/fullscreen/DPI; falls back to WebSockets when WebRTC is missing or throws, when the core posts `transportAdvice {offer:'websockets'}`, or when a peer connection is not `connected` 12 s after its remote description (first one, or two in a row once one connected): notice `#styx-rtc-note`, `POST api/switch {mode:'websockets',auto:true}`, reload, then a notice with **Try WebRTC again**. Never for `role=viewer` or `#displayN` pages |
| 5 | `styx-gamemode` | `:156-188` (`GAMEMODE_JS`) | always | on `postMessage {type:'gamingModeUpdate'}` POSTs `styx/gamemode` `{active,w,h,dpr}` (screen size when on, inner size when off); requests fullscreen on next click; keyboard-lock diagnostics to `styx/gamemode {diag}`; posts the page's latest `r,WxH` request (game mode included) (data channel, socket or socket worker; 1.5 s debounce) to `styx/viewport` |
| 5b | `styx-lockcursor` | `:191-221` (`LOCKCURSOR_JS`) | only when engine ≠ `"rs"` (`STYX_GW_ENGINE`) | client-drawn cursor under pointer lock (2.2.1 engine only) |
| 6 | `styx-codecpref` + `styx-codec-auto` | `codecpref.py:18-49` / `:52-71`, injected by `inject_codecpref :74` | always | reorders WebRTC answer codecs to hardware-decodable first (mediaCapabilities `powerEfficient`, 800 ms timeout); adds "Auto" to `#encoderSelect`, `localStorage.styx_codec_manual`; posts a diag to `styx/gamemode`; on WebSockets, Auto picks the first of the server's `encoder.allowed` decoded in hardware (`decodingInfo` + `VideoDecoder.isConfigSupported`), skipping one whose remembered `<app>_decode_pace` is under 45 fps, else `h264enc`; kept in `localStorage.styx_codec_best` |
| 7 | `<style id="styx-cursor">` | `gateway_html.py:257-271` | `seat_dir` set (GNOME seat; `HOOK`) | hides browser cursor on `video,canvas,#videoContainer,#overlayInput` and the z-index-999999 client cursor canvas |
| 8 | touch scroll `<script>` | `:274-305` (`TOUCH_SCROLL_JS`) | always | patches `window.webrtcInput._twoFingerMove/_endFingerScroll` to send `sf,dx,dy` finger-scroll |
| 9 | `styx-refit` (tagger) | `refit.py:30-44` (`RELOAD_JS`), `inject_reload :131` | `seat_dir` set | per-tab `styx_vid` (sessionStorage on reload/back-forward; new UUID otherwise), owner/sub-window tagging (`styx_owner`), wraps `Worker.prototype.postMessage` and `window.WebSocket` to append `styx_vid`/`styx_sub` to any URL containing `/api/websockets`; removes `socket_worker=false` from the page URL |
| 10 | `styx-thumb` | `agent/shim_thumb.js` (Rust gateway only) | always | posts a JPEG of the page's picture (≤ 640 wide) to `styx/thumb`: once drawn (checked each 5 s), each minute while visible, and as the page hides or closes (under 64 KiB then, the keepalive limit). Not on `role=viewer` or `#displayN` pages, nor for a picture of one flat color |

Related: hold page `refit.HOLD_HTML` (`refit.py:46-50`, seat only). All shim page→gateway URLs are **relative** (`styx/activity`, `styx/refit`, `styx/gamemode`, `styx-favicon`) so a `/w/<sub>/` portal prefix works.
Rust recommendation: ship each JS string verbatim as `shims/<name>.js` (strip the Python `r"""…"""` wrapper and the `<script …>`/`</script>` tag text is part of the string — keep it) and keep the three `%`-templated shims (1–3) as templates with the same substitution rules.
Tests that pin shim behaviour: `test_gateway.py` (title/visibility/idle/cursor), `test_gateway_webrtc.py:232,344`, `test_webrtc_js.py`, `test_codecpref_js.py`, `test_lockcursor_js.py`, `test_touch_scroll_js.py`, `test_refit_js.py` (node-driven JS tests; reusable).

---

## 7. Engine supervision (OS-neutral)

### 7.1 Spawn

* `procs["selkies"] = start_selkies()` when `None` or exited (`styx_agent.py:305-318`). `Popen(cmd, env=env, stdout=selkies.log, stderr=selkies.log)`: the env is **exactly** what the builder returned (no inheritance); logs append to `<install>/logs/selkies.log` (also `gateway.log`, `seat.log`), unbuffered.
* Builder failure (exception) ⇒ `last_error = "engine setup failed: <e>"`, print, `None` (retried next pass ≥ one heartbeat later).
* `internal_port = pick_free_port()` once at startup: bind `127.0.0.1:0`, read port, close (`engine.py:47`). Fixed for the process lifetime except a promoted standby (`HOOK`). The same port is passed to the engine (`--port=<p>`) and to the gateway (argv 2).
* Published to `<install>/selkies-port` (§4.5) after each start.
* Exit: print `selkies exited rc=<rc>; restart in <backoff>s`, `sleep(min(backoff,60))`, `backoff = min(backoff*2, 60)` (2→4→8→16→32→60); reset to 2 on a healthy heartbeat (§3.1). First start (previous `None`) has no delay.
* Gateway respawn: immediately each pass if dead (no backoff).

### 7.2 Terminate

`_terminate(p, timeout=10)` (`agent_procs.py:60`): no-op if `None`/exited. `timeout ≤ 0` ⇒ kill + wait. Else graceful terminate, wait ≤ `timeout` s, then kill (not waited). Exit path terminates all procs with the defaults.

### 7.3 Restart rules summary

| Trigger | Action |
|---|---|
| engine process exited | backoff restart (above) |
| settings change | §3.4 plan; engine restart waits for last viewer unless `apply_now` (idle keys: gateway only) |
| `disconnect_clients` | restart gateway only |
| starvation ≥ 15 s | restart engine (+ shell/clipboard), grace 15 s (`monotonic`) |
| kill flag | restart engine (gateway untouched) |
| portal `transport` changed | delete `stream-mode` file (viewer pick resets) |
| `seat_shell` changed (HOOK) | agent exits 1 when applyable (supervisor restarts it) |

### 7.4 Stream mode file

`<install>/stream-mode`: contents `webrtc`|`websockets` (§4.9). Engine builder `--mode=` = file value if valid, else portal `transport` (`webrtc` iff equals it) (`engine.py:362-364`). `sync_stream_mode(state_path, procs, last)` each pass: reads file, if different from `last` (initial `None`) kills the warm standby (`HOOK`, Linux GNOME only) and returns the new value.

---

## 8. Settings → engine args/env (non-Linux-specific)

Source: `engine.build_selkies_cmd` `engine.py:353-458` (+ `engine_rs.rs_cmd`). `s = cfg.stream_settings`. Secrets via **env**, never argv.

| Setting (key, aliases in order) | Rule | Output |
|---|---|---|
| internal port | `pick_free_port()` | `--port=<p>`; `--enable-basic-auth=false` (gateway owns auth) |
| `transport` + `stream-mode` file | §7.4 | `--mode=webrtc|websockets` |
| `framerate` | **raw** `s.get("framerate", 60)` (no clamp here) | `--framerate=<v>` (note: seat/portal restart logic uses `parse_fps`) |
| `encoder` (`auto`\|`av1`\|`hevc`\|`h264`, case-insens.) + probed hw list | `order = [*hw, "h264enc"]`; if pref ∈ {av1→av1enc, hevc→h265enc, h264→h264enc} **and** in `order`: move it to front. `auto`/None/unknown/unavailable ⇒ unchanged. `hw` order: AV1 before HEVC; NVENC: cc ≥ 8.9 ⇒ `(av1enc,h265enc)`, cc ≥ 5.2 ⇒ `(h265enc,)`, else `()`. `HOOK`: hw probe per OS (Windows: NVENC/AMF/QSV) | `--encoder=a,b,c` (de-duplicated, order kept) |
| `video_bitrate_kbps` → `bitrate_kbps` | `_int_in(v, 500, 200000)` (int() of value; out-of-range/non-numeric ⇒ None) else **50000**; `lo = min(1000, kbps)` | `--video-bitrate=<kbps>,<lo>-<kbps>` |
| `video_crf` → `h264_crf` | `_int_in(v, 5, 50)`; None ⇒ env var not set | `SELKIES_VIDEO_CRF` |
| `video_streaming_mode` → `h264_streaming_mode` | `is True` | `SELKIES_VIDEO_STREAMING_MODE=true|false` (default false) |
| `use_paint_over_quality` | `"false"` iff value `is False`, else `"true"` | `SELKIES_USE_PAINT_OVER_QUALITY` |
| `video_fullcolor` | `"true"` iff `is True` | `SELKIES_VIDEO_FULLCOLOR` |
| `video_paintover_crf` → `h264_paintover_crf` | `_int_in(v,5,50)`, default **12** | `SELKIES_VIDEO_PAINTOVER_CRF` |
| always | | `SELKIES_RATE_CONTROL_MODE=cbr`; locked-off device flags `--printing-enabled=false\|locked --microphone-enabled=false\|locked --webcam-enabled=false\|locked --gamepad-enabled=false\|locked --video-10bit=false\|locked`; `--second-screen=<true iff GNOME seat>` |
| `turn` | `turn_env` (below) applied in **every** transport mode | env |
| audio | `HOOK` monitor-source resolution; non-empty ⇒ `SELKIES_AUDIO_ENABLED=true` + `--audio-device-name=<src>`, else `SELKIES_AUDIO_ENABLED=false` | env/arg |
| rs engine tail (`engine_rs.rs_cmd :128`) | argv[0] replaced by the 2.3 binary, `--enable-sharing=false --raw-pointer-motion=false`, `--web-root=<engines/selkies-web-2.3.0-styx1>` if its `index.html` exists | – |
| `stream-override.json` | `<install>/stream-override.json` `{"args":["--flag=…",…]}`; if valid (list of strings) the strings are **appended last** (last value wins); any read/parse/type error ⇒ argv unchanged (`stream_override.py:8-19`). Applied at the very end for the rs engine and in `engine.py seat_selkies_main` for 2.2.1 | argv |
| `engine` | `"rs"` default when absent; anything else ⇒ `"py"`; effective = rs only if binary exists and `--version` output starts with `selkies 2.3.0` | Linux HOOK |

`turn_env(turn)` (`engine.py:327`): base always `{SELKIES_TURN_HOST:"", SELKIES_TURN_SHARED_SECRET:""}` (selkies would otherwise use a public demo relay).
* not a dict or provider not `cloudflare|generic` ⇒ base only.
* `cloudflare` ⇒ base + `SELKIES_ENABLE_CLOUDFLARE_TURN=true`, `SELKIES_CLOUDFLARE_TURN_TOKEN_ID=<token_id>`, `SELKIES_CLOUDFLARE_TURN_API_TOKEN=<api_token>`.
* `generic` ⇒ `SELKIES_TURN_HOST=<host>`, `SELKIES_TURN_PORT=<port or 3478>`, `SELKIES_TURN_PROTOCOL=tcp` iff `protocol=="tcp"` else `udp`, `SELKIES_TURN_TLS=true|false` (truthy), `SELKIES_TURN_SHARED_SECRET=<shared_secret or "">`; if no secret ⇒ `SELKIES_TURN_USERNAME`, `SELKIES_TURN_PASSWORD`.

Backend-delivered `stream_settings` keys (`backend/app/services/ws_settings.py:80-137`): `idle_timeout_s`, `idle_warn_lead_s`, `idle_timeout_enabled`, `transport` (`websockets|webrtc`; forced `websockets` + `turn_budget_paused:true` when TURN budget exceeded), `max_session_s` (= `WEBRTC_MAX_SESSION_H*3600`), `turn{…}` (omitted when budget-paused or provider incomplete), `encoder` (default `"auto"`), `framerate`, `bitrate_kbps`, `video_crf`, `use_paint_over_quality`, `video_streaming_mode`, `video_fullcolor`; Linux-only `engine`, `seat_shell`, `seat_x11`, `seat_width`, `seat_height`; **Windows** (`platform=="windows"`): same set minus Linux-only keys plus `privacy_mode: bool` (default true). Old-name aliases (`h264_*`) are mapped to `video_*` by the backend when the new key is absent.

---

## 9. Update flow

### 9.1 Actors/files

`agent_update.py` (in agent) → launches `agent_updater.py` (separate process, stdlib only; Linux: transient user unit `styx-agent-update`) → writes `<install>/update-state.json`.
Backend: `GET /api/agent/update-manifest` (`routers/agent.py:155`), `GET /api/enroll/<remote>` for each manifest file (allowlist `_SERVED`, 404 otherwise, `routers/enroll.py:34,115`), `GET /api/enroll/script` (enroll.sh) for full mode.

### 9.2 Trigger (`agent_update.on_heartbeat :25`)

`hb.update` truthy ⇒ (a) if the update unit is active (`systemctl --user is-active --quiet styx-agent-update` == 0) return; (b) copy `agent_updater.py` to `$XDG_RUNTIME_DIR` (else `/tmp`) as `styx-agent-updater.py`; (c) start it detached **outside** the agent's own lifecycle with args `--install-dir <install> --config <config.json> --target <hb.update.version>`; print `agent update to <v> started`. `HOOK`: Windows must run the updater outside the service process tree.

### 9.3 `update-state.json` schema (atomic write, `agent_updater.py:30`)

```json
{"state": "updating|ok|failed|rolled_back", "from": "<ver>", "to": "<ver>", "error": null|"<≤500 chars>", "at": 1760000000.0}
```
`from` = version regex-read from installed `styx_agent.py` (`AGENT_VERSION\s*=\s*"…"`) (Rust: installed binary version). On `_fail`: `{...s, state, error: err[:500], at: now}`.

### 9.4 State machine

```
start ── write {updating} ──▶ fetch manifest
  manifest.version != target ─────────────────────────▶ failed "manifest version X != T"
  deps_missing(manifest.deps) ───────────────────────▶ FULL mode (9.8)
  download all files to <install>/.update-staging/ (rm first):
      each file: GET /api/enroll/<remote>; size == f.size AND sha256 == f.sha256 else ValueError
                 "sha256/size mismatch for <remote>"; *.py also py_compile (syntax gate)
  any exception before swap ─▶ rm staging ─▶ failed "<ExcType>: <msg>"   (nothing changed)
  backup  → <install>/backups/<YYYYmmddHHMMSS>-<from>/ (copy2 each existing file), prune to newest 3 dirs (sorted by name)
  swap    → per file: copy mode bits from current file, os.replace(staging→install)
  rm staging; restart service (systemctl --user restart styx-agent)
  gate: poll update-state.json every 2 s up to 180 s for state == "ok"
      ok  ─▶ exit 0
      timeout ─▶ restore (copy each backup file to <name>.restore then replace), restart service again,
                 state rolled_back, error = "new agent not healthy in 180 s: " + last 15 journal lines
```
Constants: `GATE_TIMEOUT = 180`, `POLL_INTERVAL = 2`, `KEEP_BACKUPS = 3` (`agent_updater.py:15-17`).

### 9.5 Manifest (`build_update_manifest`, `backend/app/services/workstations.py:313`)

`{"version": str, "files": [{"remote","local","sha256"(hex),"size"(int)}…], "deps": {name: pinned_version}}`. Linux: files from `AGENT_UPDATE_FILES`+`uninstall.sh`; `deps` = pinned `selkies|pixelflux|pcmflux` + `selkies-rs`/`selkies-web`. **Windows**: `files` = the MSI only `[{"remote": "<msi name>","local": "<msi name>","sha256","size"}]`, `deps: {}`; `version` from `styx-agent-windows.version` (empty ⇒ nothing flagged outdated). `deps_missing`: dist-info glob / engine file probes (`agent_updater.py:54-61`) – Linux `HOOK`.

### 9.6 Confirm rule (`agent_update.confirm :40`)

Each pass where engine **and** gateway are alive, the new agent calls `confirm(AGENT_VERSION)`: if `update-state.json` has `state == "updating"` and `to == AGENT_VERSION` ⇒ rewrite with `state:"ok"` (atomic). A different version/state ⇒ untouched. This is the health gate the updater polls.

### 9.7 Reporting / backend (`routers/agent.py:130-142,76-87`)

Agent sends `health.update = <whole update-state.json>` every heartbeat (or `null`). Backend `_apply_update_report`: only if `ws.update_target` set and `rep.to == ws.update_target`; `state ∈ {updating, ok, rolled_back, failed}`; stores `update_state`, `update_error = str(error)[:500] or None`, `update_at`. Also: if `agent_version == update_target` and state ≠ ok ⇒ `ok`. Backend auto-requests an update when `AGENT_AUTO_UPDATE` and `latest` known and `agent_version ∉ {"", latest}` and `can_self_update` (Linux ≥ 0.9.31; **Windows always**) and not already (`target == latest` and state ∈ requested/updating/rolled_back/failed). Response `update = {"version": target}` only while `update_state == "requested"` and `agent_version != target`.

### 9.8 Full mode, rollback CLI

Full mode (deps changed): download `/api/enroll/script`, copy to `$XDG_RUNTIME_DIR/styx-enroll.sh`, run `bash <it> --upgrade --server <cfg.server>`; non-zero ⇒ `failed "enroll --upgrade exited <rc>: <out[-300:]>"`; else rewrite state `updating`, gate 180 s, on timeout `health.rollback(install)` (swap `install`↔`install.prev`, restart) and `rolled_back`. `rollback` CLI `health.py:151`: needs `install` and `install.prev` dirs, aborts if `install.swap` exists; prints `Rolled back; current install is the previous version.`. All Linux `HOOK`; Windows MSI flow is out of scope of the Python contract.

---

## 10. CLI / status / doctor outputs

Commands: `run` (default) | `status` | `doctor` | `rollback` | `uninstall`; unknown ⇒ `Unknown command: <c> (expected run|status|doctor|rollback|uninstall)` exit **2**. (`styx_agent.py:557-581`)

| Command | Output / exit |
|---|---|
| `status` `:524` | reads `state.json`; `last heartbeat <int age>s ago — ok` (exit 0) or `… — FAILED: <error|?>` (exit 1); no file: `no heartbeat recorded yet — is the service running? (systemctl --user status styx-agent)` exit 1 |
| `doctor` `:479` | `styx-agent doctor:` then lines `  [OK|FAIL] <label>[ — <detail>]` (`_check`, `agent_procs.py:209`); gating checks fold into exit code; final `All checks passed.` (0) or `Some checks failed. Logs: <LOG_DIR>` (1). Portable checks: `config readable` (detail = config path), `gateway listening :<port>` (TCP connect to `127.0.0.1:<cfg.port>`; fail detail `nothing listening — see logs/gateway.log`), `TLS pin matches` (only if `ca_pin`), `server reachable + token valid` (POST heartbeat `{"status":"online"}`, detail = exception text on fail). Advisory (not gating): GPU node, host-tuning rows. Linux-only checks: venv/selkies/mode/XAUTHORITY/audio source/service active/seat |
| `uninstall` `:537` | best-effort `POST /api/agent/deregister {}`; prints `Deregistered from server.` or `Could not deregister (server unreachable?): <e> — remove it from the admin Workstations panel.`; removes install dir, `.prev`, config; prints `Styx agent removed.`; exit 0 |
| `rollback` | §9.8 |

Docs/portal dependencies: the `status` string and `state.json` shape are the only machine-read outputs; the portal reads nothing from CLI. `state.json`: `{"ts": float, "ok": true, "state": "ok"|"revoked"}` or `{"ts": float, "ok": false, "error": "<str(exc)>"}`.

---

## 11. Test vectors (lifted from `agent/tests/`, or derived from code where marked *derived*)

Format `input → output`. Python repr for tuples; `∅` = `None`/null.

### 11.1 `restart_plan` / `must_apply_now` / `merge_pending` (`test_styx_agent.py:311-353`)

Let `K = ("selkies","standby","shell","clipboard","gateway")`.

| # | Call | Result |
|---|---|---|
| 1 | `settings_restart_keys({}, {"idle_timeout_s":60})` | `K` (no `seat`, no `portal`) |
| 2 | `must_apply_now({"idle_timeout_s":900},{"idle_timeout_s":600})` | `true` |
| 3 | `must_apply_now({},{"idle_timeout_enabled":true})` | `true` (`None != True`) |
| 4 | `must_apply_now({"video_crf":25},{"video_crf":30})` | `false` |
| 5 | `idle = merge_pending(None,{},{"idle_timeout_s":5})` | `{"old":{}, "keys":K}` |
| 6 | `restart_plan(idle, apply_now=true, viewers=true)` | `(("gateway",), {"old":{},"keys":("selkies","standby","shell","clipboard")})` |
| 7 | `restart_plan(<#6 pending>, false, true)` | `((), <same pending>)` |
| 8 | `restart_plan(<#6 pending>, false, false)` | `(("selkies","standby","shell","clipboard"), ∅)` |
| 9 | `restart_plan(idle, true, false)` | `(K, ∅)` |
| 10 | `restart_plan(∅, true, true)` | `((), ∅)` |
| 11 | `p=merge_pending(∅,{"x":1},{"x":2}); merge_pending(p,{"x":2},{"x":3})` | `p.old == {"x":1}`, keys unchanged |
| 12 | `settings_restart_keys({"video_crf":25},{"video_crf":25,"seat_width":2560,"seat_height":1440,"seat_shell":"gnome"})` | no `seat` (none→default is not a change) *(Linux HOOK)* |
| 13 | `settings_restart_keys({"framerate":"120"},{"framerate":120})` | no `portal` (string vs int equal after `parse_fps`) |

### 11.2 `parse_fps` (`test_styx_agent.py:374-377`)

`None,"","auto","60fps",NaN,inf → 60` · `"120"→120` · `120.0→120` · `1e9→240` · `0→60` · `-5→1`

### 11.3 `disconnect_msg` (`test_styx_agent.py:607-617`)

`"idle"|"logout"|"access"` → shown verbatim; `∅`, `"rm -rf"`, `7` → `unspecified`. Format: `server requested client disconnect (<r>); restarting gateway`.

### 11.4 Encoder order / hw probes (`test_engine.py`)

| Call | Result |
|---|---|
| `encoder_order("auto",("av1enc","h265enc"))` / `(None, …)` | `["av1enc","h265enc","h264enc"]` |
| `encoder_order("hevc", hw)` | `["h265enc","av1enc","h264enc"]` |
| `encoder_order("H264", hw)` | `["h264enc","av1enc","h265enc"]` |
| `encoder_order("av1", ("h265enc",))` | `["h265enc","h264enc"]` (unavailable pref ignored) |
| `nvenc_encoders("8.9")` / `"12.0\n"` | `("av1enc","h265enc")` |
| `nvenc_encoders("8.6")` | `("h265enc",)` |
| `nvenc_encoders("5.0")` / `""` | `()` |
| `parse_vainfo_encoders("VAProfileAV1Profile0 : VAEntrypointVLD")` | `()` (decode-only ignored); `""`→`()` |

### 11.5 Bitrate (`test_engine.py:249-261`)

`{}` → `--video-bitrate=50000,1000-50000` · `{"video_bitrate_kbps":20000}` → `20000,1000-20000` · `{"video_bitrate_kbps":800}` → `800,800-800` · `{"bitrate_kbps":12000}` → `12000,1000-12000` · `{"video_bitrate_kbps":"junk"}` → `30000,1000-30000` · *derived:* `{"bitrate_kbps":0}` (backend built-in default) → `30000,1000-30000`; `499`/`200001` → `30000,…`.

### 11.6 TURN env (`test_engine.py:395-412`)

`turn_env(None|{}|{"provider":"cloudflare","token_id":"i","api_token":"t"} partial…)` always has `SELKIES_TURN_HOST == ""` and `SELKIES_TURN_SHARED_SECRET == ""` unless a generic provider supplies them; cloudflare adds `SELKIES_CLOUDFLARE_TURN_API_TOKEN`; `TLS` default `"false"`.

### 11.7 Auth / origin (`test_gateway.py:16-24, 962-974`)

| `check_auth(header,"styx","pw")` | |
|---|---|
| `Basic base64("styx:pw")` | true |
| `Basic base64("styx:wrong")`, `""`, `Bearer abc`, `Basic !!notb64!!` | false |

| `same_origin` (Origin, Host) | |
|---|---|
| (none, `g.example:443`) | true |
| `https://g.example:443`, `g.example:443` | true |
| `https://g.example`, `g.example` | true |
| `https://g.example:8080`, `g.example` | false |
| `http://127.0.0.1:18444`, `127.0.0.1:18444` | true |
| `https://evil.example`, `g.example` | false |
| `http://127.0.0.1:9999`, `127.0.0.1:18444` | false |

### 11.8 Activity classification (`test_gateway.py:49-64`, `test_gateway_misc.py:136-142`)

`is_activity`: `CLIENT_FRAME_ACK`, `START_AUDIO`, `STOP_VIDEO`, `SETTINGS,{…}`, `pong,1783193480.9`, `_f,60`, `_crf,25` → **false**; `m2,0,0,1`, `kd,65`, `cw,hello`, `r,1920,1080`, `b"\x01\x02"` → **true**.
`is_bare_motion`: `m,10,20,0,0` ✓, `m2,1,-1,0,0,42` ✓; `m,10,20,1,0` ✗ (button), `m,10,20,0,120` ✗ (wheel), `kd,65` ✗, `b"\x00"` ✗, `m2,100,100` ✗ (malformed ⇒ input).

### 11.9 Busy / close codes (`test_gateway_busy.py`)

| Scenario | Expected |
|---|---|
| A connects, sends `m2,10,10,0,0`; B (new vid, controller) connects | B closed: code **4003**, reason `superseded: in use on another device`; A stays open; log has `ws reject vid=B from=203.0.113.7` (from `CF-Connecting-IP`) and `ws open vid=A` |
| same, B uses `role=viewer` ; A reconnects same vid | both accepted, neither closed |
| `BUSY_HOLD_S=0.2`, A quiet 0.3 s, then B | B accepted |
| idle enforcement `idle_timeout_s=1`, tab A silent, tab B typing `kd,65` every 0.2 s | A closed by idle (per-tab clock), B open |
| `CONNECT_QUIET_S=0.5`, A silent past hold, reconnects and immediately sends `r,1920x1080` | that input does not renew hold; B accepted |
| WebRTC: idle session (`idle_timeout_s=1`, no beacon) | close **4001**, `gw_state.json.kill == "idle"`; reconnect same sid ⇒ 4001 again |
| WebRTC `idle_enabled=false, max_session_s=2` | closed after ≈2 s, `.kill == "max-session"` |
| `webrtc_off` and signaling WS GET | HTTP **409**, upstream never contacted |
| sub-window `styx_sub=<unknown/empty/shared owner>` | accepted handshake then closed **4003** `no owner session` |

### 11.10 Stall clock (`test_gateway_misc.py:123-133`)

`StallClock(0.0)`: `tick("kd,65",5.0)`→∅ (video off) · `tick("START_VIDEO",5.5)`→∅ · `tick("m2,1,1",6.6)`→∅ (1.1 s) · `tick("pong,1",9.1)`→2.5 · `tick(b"\x00",9.2)`→∅ · `tick("STOP_VIDEO",9.5)`→∅ · `tick("m2,1,1",20.0)`→∅ · `tick("START_VIDEO",20.5)`→∅ · `tick("m2,1,1",23.0)`→2.5. (`STALL_LOG_S = 2.0`; log only.)

### 11.11 Query splitting (`test_gateway_webrtc.py:433-441`; `split_vid` derived)

`split_sub("x=1&styx_sub=A%201&y=2")` → `("x=1&y=2","A 1")` · `split_sub("x=1")` → `("x=1",∅)` · `split_sub("")` → `("",∅)` · `split_sub("styx_sub=")` → `("","")` · 500-char owner → length 64.
*Derived:* `split_vid("a=1&styx_vid=abc&b=2","fb")` → `("a=1&b=2","abc")`; `split_vid("a=1","fb")` → `("a=1","fb")`; vid > 64 chars truncated to 64.

### 11.12 Idle watchdog / injection (`test_gateway.py:27-47`)

`inject_idle_watchdog(html,900,60,True)` contains `900` and `60`, script before `</head>`; `enabled=False`, `timeout_s=0`, `timeout_s=-5` ⇒ html unchanged; `(timeout=100, lead=90)` ⇒ `LEAD=50`. *Derived:* `lead = max(1, min(lead, timeout//2))`.

### 11.13 TURN credit (`test_gateway_webrtc.py:151-166, 259-269`)

| Beacon `relay_bytes` sequence (same sid) | `turn_bytes_total` after each |
|---|---|
| 96, 246, 246, 198, 300 | 96, 246, 246, 246, 300 |
| then unknown sid 999, `-5`, `"x"` | stays 300 |
| `credit(1e12 B)` after 1 s | `≤ 250e6/8 + 10**7` |
| then `+5_000_000` after 10 more s | increases by exactly 5 000 000 |

### 11.14 Switch/stream-mode file (`test_gateway_misc.py:155-176`, `test_stream_mode.py`)

`POST /api/switch {"mode":"webrtc"}` upstream 200 → file `webrtc`; `{"mode":"websockets"}` → `websockets`; upstream 409 → no file; `{"mode":"bogus"}` → no file; `{"mode":"websockets","auto":true}` → no file. Builder: file `webrtc` overrides portal `websockets` (`--mode=webrtc`); file `junk` → portal value. `clear_stream_mode_on_portal_change({"transport":"websockets"},{"transport":"webrtc"})` → file deleted, `true`; unchanged transport → `false`, file kept. `sync_stream_mode(state,procs,∅)` with no file → `∅`; after writing `webrtc` → `"webrtc"` and standby killed (`timeout=0`); `last="webrtc"` → no kill.

### 11.15 Health readers (`test_health.py`; `turn_bytes`/`transport` derived)

* `active_connections`: missing file → 0; `{"active_connections":2}` → 2; gateway dead → 0; `"not json"` → 0; `-3` → 0.
* `stream_starving_seconds`: `{"stream_starving":true,"starving_since":now-20}` → ≈20 (18–25); `stream_starving:false` → ∅; gateway dead → ∅; unparsable → ∅.
* `idle_seconds`: absent/invalid `last_input_ts`, dead gateway, missing file, invalid JSON → ∅; future timestamp clamps to `0.0`.
* *Derived* `turn_bytes`: `last=0,total=500` → 500; then `total=800` → 300; then `total=100` (gateway restarted) → 100; `total=-1`/`true`/missing/gateway dead → 0 (and `last` unchanged).

### 11.16 Favicon (`test_favicon.py`)

`sync(cfg,dir,"e1",fetch→(b"PNGDATA","image/png","e1"))` → `true`, `read` = `(b"PNGDATA","image/png","e1")`, no `*.tmp` left, fetch path `/api/agent/icon` · same etag again or `""` → `false`, no fetch · new etag `e2` with svg → rewritten · fetch raises → `false`, old cache kept, stdout has `favicon sync failed` · type `text/html` or `512*1024+1` bytes → `false`, nothing stored · `inject_favicon(html, 'a"</script><b>')` keeps `</script><b>` out of the page (`\u003c`).

### 11.17 Updater (`test_agent_update.py`)

| Case | Expected |
|---|---|
| happy path: manifest 0.9.31, sha/size match, gate sees `ok` | files swapped; one backup dir named `<ts>-0.9.30` holding the old file; staging removed; service restarted once; state `ok`; exit 0 |
| body ≠ manifest sha256 | exit 1, installed file untouched, state `failed`, error contains `sha256`, no service call |
| `.py` with syntax error | exit 1, untouched, `failed` |
| manifest.version ≠ `--target` | exit 1, `failed` |
| gate times out | installed file byte-identical to old, state `rolled_back`, error starts `new agent not healthy in 180 s: ` and `len ≤ 500`, service restarted **twice** |
| 5 backup dirs `2026010100000{0..4}-0.9.{n}` | pruned to `…02,…03,…04` |
| `confirm("0.9.30")` with `{state:updating,to:"0.9.31"}` | unchanged; `confirm("0.9.31")` → `state:"ok"` |
| `report()` with no file | `null` |
| `swap` | keeps exec bit of existing target |
| deps `{"selkies-rs":"2.3.0","selkies-web":"2.3.0-styx1"}` with nothing installed | missing = both; after creating `engines/selkies-2.3.0/bin/selkies` only web missing |
| `pixelflux` local label `2.2.3+styx8` vs pin `2.2.3+styx9` or `2.2.3` | missing (exact version match, label included) |

### 11.18 Refit math (seat-only, `HOOK`; pure and reusable) (`test_refit.py`)

`clamp(320,200)=(642,480)` · `clamp(7680,4320)=(4092,2304)` · `clamp(2553,1295)=(2550,1290)` · `parse_resize("r,2550x1290,primary")=(2550,1290)`; `"r,1920,1080"`, `"r,99999999x1"`, `b"r,1x1"`, `None` → ∅ · `decide((2560,1300),(2550,1290),0,100)` ∅ (≤16 px) · `decide((2550,1290),(1920,1080),98,100)=1.0` · `…,96,100` → `(2550,1290)`.

---

## 12. Ambiguities / inconsistencies (agent ⇄ backend ⇄ code)

1. **`lan_ip` never sent**: backend `WorkstationHeartbeatRequest.lan_ip` updates `ws.lan_ip` (and refreshes routes) but the Python heartbeat omits it (`styx_agent.py:380`); a DHCP change goes unreported. Rust agent may add it (validated `_check_lan_ip`).
2. **`relay_reason` never sent** (always `"unknown"`); `status` is ignored by backend (always `online`); `last_error` is the only liveness-error carrier.
3. **Windows update download path** (resolved): Windows manifest entries carry `url` = `/api/enroll/artifacts/<msi>`; the Rust updater downloads `url` when present, else `/api/enroll/<remote>`. Windows always reports `can_self_update=True`.
4. **`check_pin` with a bare-hex pin** raises `IndexError` (`ca_pin.split(":",1)[1]`); enroll strips an optional `sha256:` itself (`enroll.sh:145`).
5. **Revoked + systemd `Restart=always`** would restart a revoked agent in a loop (agent exits 0); Rust service should stay idle or stop itself.
6. **Heartbeat parse errors crash** the Python loop (`KeyError: "state"`, `JSONDecodeError`/`ValueError` not caught); treat as failed heartbeat instead.
7. **Signals not honoured during sleep**: SIGTERM waits ≤ `interval` (30 s) to be noticed; Rust should wake immediately.
8. **`framerate` raw vs clamped**: `--framerate` uses the raw setting; `parse_fps` (clamp 1–240, junk→60) is used only for change detection and the seat helper.
9. **`bool` accepted as `active_connections`** by `isinstance(n,int)` (Python `True` is an int); not meaningful, reject in Rust.
10. **`idle_timeout_s`/`idle_warn_lead_s` null** from backend (§4.1) → Python gateway crash on `int("None")`.
11. **Without the `styx-refit` shim (no `seat_dir`)** WebSocket-mode sockets carry no `styx_vid`, so every WS gets a random vid: the busy rule then also refuses a *same-tab* reconnect while the previous socket lingers (up to ≈9 s: heartbeat 6 s × 1.5) and `live_port()` ignores `selkies-port`. The WebRTC shim always tags signaling. Windows (no `seat_dir`) should decide explicitly: inject `styx-refit` tagging (and honour the port file) regardless of `seat_dir`.
12. **`/files` (no slash) redirect** resolves to the wrong URL (`<basename>/` relative to `/files`); `/files/` and `/files/sub` work.
13. **`max_session_s` unenforced on WebSocket transport**; only WebRTC sessions are cut (backend computes it from `WEBRTC_MAX_SESSION_H`).
14. **Numeric equality of settings**: Python compares `60 == 60.0` true; JSON round-trips of floats vs ints must not trigger restarts.
15. **`engine` health string** (`selkies-rs 2.3.0`/`pixelflux`) is free text for the backend (unused); a Windows value is a free choice.
16. **Heartbeat cadence has no failure backoff**; a revoked/dead portal is hit every 30 s indefinitely. Keep 30 s (or `heartbeat_interval_s`) unless product decides otherwise.
