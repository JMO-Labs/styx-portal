#!/usr/bin/env python3
"""LAN-facing gateway: authenticated reverse proxy to loopback selkies.

Fronts selkies 2.x (which serves its own client and /api/*) with auth, idle enforcement and injected shims.
Basic auth on everything: Traefik injects the Authorization header for portal
users; direct LAN visits get a browser prompt.

Usage: venv/bin/python gateway.py <listen_port> <upstream_port>
Credentials via env: STYX_GW_USER / STYX_GW_PASSWORD (argv is world-readable).
"""
import asyncio
import base64
import hmac
import json
import os
import posixpath
import socket
import sys
import time
import uuid
from pathlib import Path

import aiohttp
import favicon
import liveness
import pack
import refit
from codecpref import inject_codecpref
from gamemode import GameMode
import seat_scale
import takeover
import yarl
from aiohttp import web
from multidict import CIMultiDict
from gateway_webrtc import KILL_SUFFIX, WebRTCGateway
from gateway_ws import same_origin
from liveness import Liveness
from viewers import StallClock, Viewers, split_sub, split_vid  # noqa: F401
from gateway_html import (  # noqa: F401  (re-exported for tests)
    CURSOR_HIDE_CSS,
    VIS_GRACE_MS,
    inject_cursor_hide,
    inject_touch_scroll,
    inject_idle_watchdog,
    inject_webrtc,
    inject_gamemode,
    inject_title,
    inject_favicon,
    is_activity,
    is_bare_motion,
)


# A viewer that lost its last socket keeps ownership this long: a refit closes
# every socket at once and the owner returns with the same styx_vid.
OWNER_GRACE_S = 5.0
REFIT_HOLD_S = 30.0     # no handoff this soon after a refit (clients are reconnecting)

# selkies keeps one controller and kills the previous one when another
# connects, so a stale tab on another machine that reconnects would kick the
# active session (and the kicked tab reconnecting kicks back). The gateway
# refuses a new controller tab with BUSY_CODE while another tab had input
# within the idle timeout (BUSY_HOLD_S when idle enforcement is off).
BUSY_CODE = refit.BUSY_CODE
BUSY_HOLD_S = 300.0
# A socket's first seconds are the client's connect burst (size, settings), not
# a person: a tab left open elsewhere reconnects on a loop and would otherwise
# renew its busy hold forever. The per-tab clock ignores input that early.
CONNECT_QUIET_S = 5.0
SCALE_SETTLE_S = 0.5      # seat scale change -> selkies restart, once panel clicks settle
# a refit reconnect beats the standby promotion; land it on the new selkies
REFIT_WAIT_S = 5.0
REFIT_POLL_S = 0.02
# pings keep a hidden tab's quiet socket alive through proxies that drop idle
# connections (~139 s), and reap a socket a proxy cut without a close frame (a
# Cloudflare challenge does): aiohttp closes it heartbeat * 1.5 after its last
# frame. Until then it holds the seat and the returning tab gets BUSY_CODE, so
# keep that inside the client's ~12 s of reconnect retries.
WS_HEARTBEAT_S = 6.0


def log(msg: str) -> None:
    print(f"{time.strftime('%Y-%m-%d %H:%M:%S')} gateway: {msg}", flush=True)

# Proxied downloads may run arbitrarily long: no total cap, only connect/idle.
PROXY_TIMEOUT = aiohttp.ClientTimeout(total=None, sock_connect=10)


def check_auth(header: str, user: str, password: str) -> bool:
    if not header or not header.startswith("Basic "):
        return False
    try:
        got = base64.b64decode(header[6:], validate=True).decode()
    except Exception:
        return False
    expected = f"{user}:{password}"
    return hmac.compare_digest(got.encode(), expected.encode())


def create_app(user: str, password: str,
               upstream_port: int, files_dir: str = "",
               state_file: str = "", idle_timeout_s: int = 0,
               idle_lead_s: int = 60, idle_enabled: bool = False,
               seat_dir: str = "", icon_dir: str = "",
               transport: str = "", max_session_s: int = 0,
               webrtc_off: bool = False,
               engine: str = "", live_resize: bool = False) -> web.Application:
    # The supervisor can promote a warm standby selkies on a refit: the live
    # port is then in <seat_dir>/selkies-port, re-read per request.
    port_file = os.path.join(seat_dir, "selkies-port") if seat_dir else ""

    def live_port() -> int:
        try:
            return int(open(port_file).read().strip())
        except (OSError, ValueError):
            return upstream_port

    def upstream() -> str:
        return f"http://127.0.0.1:{live_port()}"
    HOP = {"host", "connection", "keep-alive", "transfer-encoding", "upgrade",
           "authorization", "origin", "content-length", "accept-encoding"}

    # Live stream-websocket count, mirrored to a state file the supervisor
    # reads each heartbeat — the portal uses it for occupancy ("in use by").
    conns = {"n": 0}
    # Track last client->server input timestamp (seconds since epoch).
    # Reset on each connection; throttle disk writes.
    last_input = {"ts": time.time(), "flushed": 0.0}
    # A client can connect (its ws is proxied fine) yet receive no video: upstream selkies left in
    # STOP_VIDEO after the previous tab closed ("Waiting for stream" black screen), or a wedged
    # compositor. The supervisor restarts the engine on it.
    live = Liveness()
    probes = set()
    # GNOME seat refit (refit.py): rebuild at the browser size once resizing settles.
    size_file = os.path.join(seat_dir, "seat-size") if seat_dir else ""
    refit_file = os.path.join(seat_dir, "refit-request") if seat_dir else ""
    last_refit = {"ts": float("-inf"), "for": None}
    scale_file = os.path.join(seat_dir, "seat-scale") if seat_dir else ""
    size_owner = refit.SizeOwner()
    viewers = Viewers()     # per styx_vid: sockets, last size/dpi, timers
    taker = takeover.Takeover(viewers, lambda: _write_state())
    subs = {}               # owner vid -> its sub-display sockets

    scale_restart = {"timer": None, "ts": 0.0}

    def restart_for_scale():
        """Mutter maps a monitor stream's pointer input with the scale the
        stream was made at, and a scale change stalls it: refit at the live
        size so selkies restarts on a fresh stream. A refit since the change
        already did that (the seat re-applies the scale before ready)."""
        scale_restart["timer"] = None
        cur = refit.read_size(size_file)
        if cur is None or last_refit["ts"] >= scale_restart["ts"]:
            return
        last_refit["ts"] = time.time()
        refit.request(refit_file, *cur)
        for r in viewers.live():
            for w in list(r.socks):
                abort_for_refit(w)

    def seat_dpi() -> int:
        """The scale the seat runs at (seat helper's record) as the DPI selkies must run at."""
        live = seat_scale.live_path(scale_file)
        return seat_scale.dpi_for_scale(seat_scale.read_scale(live if os.path.exists(live) else scale_file))

    def grid() -> int:
        """Size step the seat takes: finer where the engine resizes the monitor itself."""
        return refit.grid_for(seat_scale.read_scale(scale_file)) if live_resize else refit.GRID_PX

    def publish_scale(rec):
        """Owner's HiDPI choice -> <install>/seat-scale (the seat helper applies it)."""
        if scale_file and rec.dpi is not None:
            want = seat_scale.scale_for_dpi(rec.dpi)
            if want != seat_scale.read_scale(scale_file):
                seat_scale.write_scale(scale_file, want)
                scale_restart["ts"] = time.time()
                if scale_restart["timer"]:
                    scale_restart["timer"].cancel()      # panel clicks: restart once they settle
                scale_restart["timer"] = asyncio.get_running_loop().call_later(
                    SCALE_SETTLE_S, restart_for_scale)

    transports = {}     # client ws -> its TCP transport (abort = 1006, selkies 2.1 reconnects)

    def abort_for_refit(w):
        t = transports.get(w)
        if not w.closed and t is not None and not t.is_closing():
            t.abort()

    def fire_refit(rec):
        if rec.size is None or size_owner.owner != rec.vid:
            return                  # a stale timer of a previous owner
        live = refit.read_size(size_file)
        if live_resize and refit.page_capped(rec.size, live):
            return
        target = refit.decide(rec.size, live, last_refit["ts"], time.time(), grid())
        if target is None:
            last_refit["for"] = None
        if target is None or not any(not w.closed for w in rec.socks):
            return
        if isinstance(target, float):      # too soon: keep the size, retry later
            rec.timer = asyncio.get_running_loop().call_later(target, fire_refit, rec)
            return
        if live_resize and last_refit["for"] == (rec.vid, target):
            # The engine came back from that refit at a size of its own: another one would only
            # cut the stream again, and every time after.
            log(f"refit to {target[0]}x{target[1]} did not hold; the stream keeps its size")
            return
        last_refit["ts"], last_refit["for"] = time.time(), (rec.vid, target)
        refit.request(refit_file, *target)
        # Every viewer's upstream socket dies with the old selkies: cut each
        # client socket so selkies 2.1 reconnects in place (it reloads on a clean close).
        for r in viewers.live():
            for w in list(r.socks):
                abort_for_refit(w)

    def set_owner(vid):
        """Ownership moves to `vid`: publish its scale, refit to its size."""
        prev, rec = size_owner.owner, viewers.by_vid.get(vid)
        if rec is None or prev == vid:
            return
        size_owner.owner = vid
        if prev in viewers.by_vid:
            old = viewers.by_vid[prev]
            old.timer and old.timer.cancel()
        publish_scale(rec)
        rec.timer and rec.timer.cancel()
        if live_resize:         # its page's SETTINGS sizes the monitor; the refit is the fallback
            rec.timer = asyncio.get_running_loop().call_later(refit.LIVE_CHECK_S, fire_refit, rec)
        else:
            fire_refit(rec)

    def expire(vid):
        """Grace over for a viewer with no socket: forget it; hand the size to the newest."""
        rec = viewers.by_vid.get(vid)
        if rec is None or rec.socks:
            return
        if time.time() - last_refit["ts"] < REFIT_HOLD_S:   # refit reconnect still in flight
            rec.gone = asyncio.get_running_loop().call_later(OWNER_GRACE_S, expire, vid)
            return
        viewers.drop(vid)
        if not viewers.by_vid and gm.pin:       # last viewer gone: no stale game-mode pin
            gm.pin = None
            log("gamemode off: last viewer left")
        if size_owner.owner == vid:
            size_owner.release(vid)
            nxt = viewers.newest()
            if nxt is not None:
                set_owner(nxt)

    def attach(vid, ws, shared=False):
        """Register a stream socket for `vid`; a controller claims or takes the size."""
        rec = viewers.connect(vid, ws)
        rec.vid, rec.shared = vid, shared
        if seat_dir and not shared:
            if size_owner.owner and size_owner.owner != vid:
                set_owner(vid)
            else:
                size_owner.claim(vid)
        return rec

    def detach(vid, ws, rec):
        if rec and viewers.disconnect(vid, ws):
            rec.timer and rec.timer.cancel()
            # Not released at once: a refit reconnect brings the same vid back.
            rec.gone = asyncio.get_running_loop().call_later(OWNER_GRACE_S, expire, vid)

    def submit_size(rec, req):
        rec.size = req
        if size_owner.claim(rec.vid):
            rec.timer and rec.timer.cancel()
            rec.timer = asyncio.get_running_loop().call_later(
                refit.LIVE_CHECK_S if live_resize else refit.SETTLE_S, fire_refit, rec)

    def submit_dpi(rec, dpi):
        rec.dpi = dpi
        if size_owner.owner == rec.vid:
            publish_scale(rec)

    def _write_state():
        if not state_file:
            return
        try:
            tmp = state_file + ".tmp"
            with open(tmp, "w") as f:
                json.dump({**wrtc.state(), "active_connections": max(conns["n"] + wrtc.n, bool(taker.held)),
                           "last_input_ts": last_input["ts"],
                           "stream_starving": live.starving,
                           "starving_since": live.since,
                           "ts": time.time()}, f)
            os.replace(tmp, state_file)
        except OSError:
            pass  # occupancy is advisory; never break the stream over it

    def mark_frame():
        """A video frame passed: one that ends a wait disarms the supervisor's watchdog promptly."""
        if live.frame():
            _write_state()

    def mark_input(data, rec=None, sock=None):
        """Mark real client input activity; throttle state-file writes. Keepalive
        chatter (pong) is ignored so the idle clock actually advances. `rec`
        carries the per-tab clock (idle close, busy hold); the global one only
        feeds the occupancy state file. Returns whether the viewer now waits for a frame
        (`Liveness.input`), which the caller then has the engine asked for."""
        if live.message(sock, data):
            _write_state()
        if not is_activity(data):
            return False
        now = time.time()
        last_input["ts"] = now
        if rec is not None:
            rec.last_input = now
        if not is_bare_motion(data) and live.input(sock):
            last_input["flushed"] = now
            _write_state()
            return True
        if now - last_input["flushed"] >= 5:   # throttle disk writes
            last_input["flushed"] = now
            _write_state()
        return False

    async def probe(sock):
        """Tell a still screen from a wedged stream: the first answers a key frame request."""
        await asyncio.sleep(liveness.PROBE_AFTER_S)
        if live.starving and sock in live.sockets and not sock.closed:
            await sock.send_str(liveness.PROBE)

    @web.middleware
    async def auth_mw(request, handler):
        if not check_auth(request.headers.get("Authorization", ""), user, password):
            return web.Response(
                status=401, headers={"WWW-Authenticate": 'Basic realm="styx"'})
        # A browser replays the login on another site's request, and selkies never
        # sees the Origin: whatever can change something is refused here.
        if request.method not in ("GET", "HEAD", "OPTIONS") and not same_origin(request):
            return web.Response(status=403, text="forbidden origin")
        return await handler(request)

    def sub_filter(data, owner):
        """Sub client frame -> frame for selkies, or True to swallow. Every
        frame is the owner's activity; DPI is the seat's but never recorded on
        the owner; `r,` sizes display 2 (selkies) unless game mode pins."""
        mark_input(data, owner)
        if not isinstance(data, str):
            return data
        if seat_dir and data.startswith("s,"):
            return ",".join(["s", str(seat_dpi())] + data.split(",")[2:])
        if seat_dir and data.startswith("SETTINGS,"):
            try:
                settings = json.loads(data[9:])
            except ValueError:
                return data
            if isinstance(settings, dict) and settings.get("scaling_dpi") is not None:
                return "SETTINGS," + json.dumps({**settings, "scaling_dpi": seat_dpi()})
            return data
        if gm.pin and refit.parse_resize(data):
            return True
        return data

    async def sub_proxy(request, qs, owner_vid):
        """Sub-display window (Add Screen) bound to the owner tab it names:
        proxied beside it, with no viewer record, busy check, idle clock or
        connection count of its own; closed when the owner's last socket is."""
        ws_server = web.WebSocketResponse(max_msg_size=0, compress=False,
                                          heartbeat=WS_HEARTBEAT_S)
        owner = viewers.by_vid.get(owner_vid)
        if owner is None or owner.shared or not owner.socks:
            log(f"ws sub refused owner={owner_vid[:8]}: no live owner tab")
            await ws_server.prepare(request)
            await ws_server.close(code=BUSY_CODE, message=b"no owner session")
            return ws_server
        async with aiohttp.ClientSession() as session:
            try:
                ws_client = await session.ws_connect(
                    f"ws://127.0.0.1:{live_port()}/api/websockets"
                    + (f"?{qs}" if qs else ""), max_msg_size=0)
            except aiohttp.ClientError:
                return web.Response(status=502, text="stream backend unavailable")
            await ws_server.prepare(request)
            subs.setdefault(owner_vid, set()).add(ws_server)

            async def pump_sub(src, dst, filt=None):
                async for msg in src:
                    if msg.type == aiohttp.WSMsgType.TEXT:
                        out = filt(msg.data, owner) if filt else msg.data
                        if out is True:
                            continue
                        await dst.send_str(out)
                    elif msg.type == aiohttp.WSMsgType.BINARY:
                        if filt:
                            filt(msg.data, owner)
                        await dst.send_bytes(msg.data)
                    else:
                        break
                await dst.close()
            try:
                await asyncio.gather(pump_sub(ws_server, ws_client, sub_filter),
                                     pump_sub(ws_client, ws_server), return_exceptions=True)
            finally:
                log(f"ws sub close owner={owner_vid[:8]}")
                subs.get(owner_vid, set()).discard(ws_server)
                if not subs.get(owner_vid):
                    subs.pop(owner_vid, None)
                await ws_client.close()
        return ws_server

    async def ws_proxy(request):
        qs, take, label, asks = takeover.split_flags(request.rel_url.raw_query_string,
                                               request.headers.get("User-Agent", ""))
        qs, vid = split_vid(qs, f"ws{uuid.uuid4().hex}")
        qs, owner_vid = split_sub(qs)
        if request.headers.get("Upgrade", "").lower() != "websocket":
            # 2.0 client probes api/websockets over plain HTTP (409 = mode flip)
            return await forward(request, "/api/websockets" + (f"?{qs}" if qs else ""))
        if not same_origin(request):
            log(f"ws reject: origin {request.headers.get('Origin')!r} != host {request.host!r}")
            return web.Response(status=403, text="forbidden origin")
        if owner_vid is not None:
            return await sub_proxy(request, qs, owner_vid)
        t0 = time.monotonic()
        while refit_file and refit.pending(refit_file) and time.monotonic() - t0 < REFIT_WAIT_S:
            await asyncio.sleep(REFIT_POLL_S)
        shared = "role=viewer" in qs.split("&")
        peer = (request.headers.get("CF-Connecting-IP")      # real client via the tunnel
                or request.headers.get("X-Forwarded-For", "").split(",")[0].strip()
                or request.remote)
        hold = idle_timeout_s if idle_enabled and idle_timeout_s > 0 else BUSY_HOLD_S
        why = None if shared else await taker.refusal(vid, take, label, asks, hold)
        if why:
            log(f"ws reject vid={vid[:8]} from={peer}: seat in use by another tab")
            return await takeover.refuse(request, why)
        if take:
            log(f"ws take-over vid={vid[:8]} from={peer}")
        async with aiohttp.ClientSession() as session:
            try:
                ws_client = await session.ws_connect(
                    f"ws://127.0.0.1:{live_port()}/api/websockets"
                    + (f"?{qs}" if qs else ""),
                    max_msg_size=0)
            except aiohttp.ClientError:
                return web.Response(status=502, text="stream backend unavailable")
            conns["n"] += 1
            now = opened = time.time()
            last_input["ts"] = now  # fresh session: reset idle counter
            live.opened(ws_client)
            _write_state()
            rec = None
            try:
                # compress=False: frames are H264 — permessage-deflate would
                # re-DEFLATE every frame in Python for no gain.
                ws_server = web.WebSocketResponse(max_msg_size=0, compress=False,
                                               heartbeat=WS_HEARTBEAT_S)
                await ws_server.prepare(request)
                transports[ws_server] = request.transport
                stall = StallClock(time.time())

                async def pump(src, dst, on_activity=None, on_binary=None):
                    async for msg in src:
                        if msg.type == aiohttp.WSMsgType.TEXT:
                            out = on_activity(msg.data) if on_activity else None
                            if out is True:
                                continue        # swallowed (refit-bound resize, seat DPI)
                            await dst.send_str(out if isinstance(out, str) else msg.data)
                        elif msg.type == aiohttp.WSMsgType.BINARY:
                            if on_activity:
                                on_activity(msg.data)
                            # 0x01 = pcmflux audio; it flows while video is
                            # dead, so it must not count as a frame.
                            if on_binary and msg.data[:1] != b"\x01":
                                on_binary()
                            await dst.send_bytes(msg.data)
                        else:
                            break
                    await dst.close()

                async def idle_closer():
                    """Authoritative idle timeout: close the client socket once
                    this tab sent no input for idle_timeout_s. Ends the pumps."""
                    if not (idle_enabled and idle_timeout_s > 0):
                        return
                    while not ws_server.closed:
                        idle = time.time() - max(opened, rec.last_input)
                        if idle >= idle_timeout_s:
                            log(f"ws idle-close vid={vid[:8]} after {int(idle)}s")
                            await ws_server.close(
                                code=4001, message=b"idle timeout")   # 2.1: 4001 is final, no reconnect
                            return
                        await asyncio.sleep(min(1.0, idle_timeout_s))

                # client->upstream: input (idle tracking). upstream->client:
                # video frames are BINARY -> mark_frame disarms the watchdog.

                def on_client(data):
                    """Input tracking + settle-then-refit. Every seat `r,` is
                    swallowed: selkies cannot resize a GNOME host (it would only
                    restart capture / log "resize refused"); the agent refits
                    instead, and only for the size owner. Seat DPI likewise:
                    selkies gets the seat's (snapped) scale as DPI, so GNOME
                    and pixelflux's pointer mapping agree. Returns True
                    (swallow), a rewritten str, or False."""
                    gap = stall.tick(data, time.time())
                    if gap is not None:
                        log(f"ws stall vid={vid[:8]} from={peer}: client silent {gap:.1f}s")
                    quiet = time.time() - opened < CONNECT_QUIET_S
                    if mark_input(data, None if quiet else rec, ws_client):
                        task = asyncio.create_task(probe(ws_client))
                        probes.add(task)            # the loop keeps no strong reference
                        task.add_done_callback(probes.discard)
                    if not seat_dir or not isinstance(data, str):
                        return False
                    if data.startswith("s,"):           # side-panel scaling: s,<dpi>[,display]
                        try:
                            rec.dpi = float(data.split(",")[1])
                        except (ValueError, IndexError):
                            return True
                        if size_owner.owner == vid:
                            publish_scale(rec)
                        return ",".join(["s", str(seat_dpi())] + data.split(",")[2:])
                    if data.startswith("SETTINGS,"):
                        try:
                            settings = json.loads(data[9:])
                            dpi = settings.get("scaling_dpi")
                        except (ValueError, AttributeError):
                            return False
                        if dpi is None:
                            return False
                        try:
                            rec.dpi = float(dpi)
                        except (ValueError, TypeError):
                            return False
                        if size_owner.owner == vid:
                            publish_scale(rec)
                        if live_resize:
                            settings = refit.live_settings(settings, grid())
                        return "SETTINGS," + json.dumps({**settings, "scaling_dpi": seat_dpi()})
                    req = refit.parse_resize(data)
                    if not req:
                        return False
                    if gm.pin and not live_resize:
                        return True         # game mode: seat size pinned
                    submit_size(rec, req)
                    if live_resize and size_owner.owner == vid:
                        return refit.live_resize(data, grid())
                    return True

                # selkies keeps one controller and kills the previous one, so a
                # controller owns the size at once. Shared (`role=viewer`) sockets
                # never send `r,` and never own.
                rec = attach(vid, ws_server, shared)
                rec.label = label
                log(f"ws open vid={vid[:8]} role={'viewer' if shared else 'controller'} "
                    f"from={peer} (n={conns['n']})")

                await asyncio.gather(pump(ws_server, ws_client, on_activity=on_client),
                                     pump(ws_client, ws_server, on_binary=mark_frame),
                                     idle_closer(),
                                     return_exceptions=True)
            finally:
                conns["n"] -= 1
                live.closed(ws_client)
                if rec:
                    log(f"ws close vid={vid[:8]} code={ws_server.close_code} "
                        f"after {int(time.time() - opened)}s (n={conns['n']})")
                transports.pop(ws_server, None)
                detach(vid, ws_server, rec)
                if not (viewers.by_vid.get(vid) and viewers.by_vid[vid].socks):
                    for w in list(subs.get(vid, ())):   # its second windows die with it
                        await w.close(code=BUSY_CODE, message=b"owner closed")
                _write_state()
                await ws_client.close()
        return ws_server

    async def index(_request):
        hold = web.Response(text=refit.HOLD_HTML, content_type="text/html",
                            headers={"Cache-Control": "no-store", "X-Styx-Hold": "1"})
        if refit_file and refit.pending(refit_file):
            return hold
        try:
            async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=15)) as s, \
                    s.get(upstream() + "/", allow_redirects=False) as r:
                if r.status != 200:
                    hdr = {"Location": r.headers["Location"]} if "Location" in r.headers else {}
                    return web.Response(status=r.status, body=await r.read(), headers=hdr)
                html = await r.text()
        except aiohttp.ClientError:
            if seat_dir:            # GNOME seat: selkies restarting after a refit
                return hold
            return web.Response(status=502, text="stream backend unavailable")
        except asyncio.TimeoutError:
            return web.Response(status=504, text="stream backend timed out")
        html = takeover.inject(html)
        html = inject_title(html, socket.gethostname())
        icon = favicon.read(Path(icon_dir)) if icon_dir else None
        if icon:
            html = inject_favicon(html, icon[2])
        html = inject_idle_watchdog(html, idle_timeout_s, idle_lead_s, idle_enabled)
        html = inject_webrtc(html, True)   # sidebar may pick WebRTC: shim arms on signaling open
        html = inject_gamemode(html, lockcursor=engine != "rs")
        html = inject_codecpref(html)
        html = inject_cursor_hide(html, bool(seat_dir))
        html = inject_touch_scroll(html)
        html = refit.inject_reload(html, bool(seat_dir))
        resp = web.Response(text=html, content_type="text/html")
        resp.enable_compression()
        return resp

    async def styx_favicon(_request):
        icon = favicon.read(Path(icon_dir)) if icon_dir else None
        if not icon:
            return web.Response(status=404)
        return web.Response(body=icon[0], content_type=icon[1], headers={
            "Cache-Control": "no-cache", "X-Content-Type-Options": "nosniff",
            "Content-Security-Policy":
                "default-src 'none'; style-src 'unsafe-inline'; sandbox"})

    def _relative_location(request, loc):
        """Absolute-path redirects would escape a /w/<slug> prefix; make them
        relative to the request path."""
        if not loc.startswith("/") or loc.startswith("//"):
            return loc
        path, sep, query = loc.partition("?")
        rel = posixpath.relpath(path, posixpath.dirname(request.path) or "/")
        if path.endswith("/") and not rel.endswith("/"):
            rel += "/"
        return rel + sep + query

    async def forward(request, raw_path_qs):
        """Stream request to selkies and its response back, as-is."""
        headers = CIMultiDict()
        headers.extend((k, v) for k, v in request.headers.items()
                       if k.lower() not in HOP)
        body = await request.read() if request.body_exists else None
        url = yarl.URL(upstream() + raw_path_qs, encoded=True)
        resp = None
        try:
            async with aiohttp.ClientSession(
                    auto_decompress=False, timeout=PROXY_TIMEOUT) as s, s.request(
                    request.method, url, headers=headers, data=body,
                    allow_redirects=False) as r:
                out = CIMultiDict()
                out.extend((k, v) for k, v in r.headers.items()
                           if k.lower() not in HOP)
                if "Location" in out:
                    out["Location"] = _relative_location(request, out["Location"])
                if r.status == 200 and request.path.startswith("/assets/"):
                    # Named by their content, so a copy never goes stale.
                    out["Cache-Control"] = "private, max-age=31536000, immutable"
                if request.path.endswith(pack.SUFFIXES):
                    out["Vary"] = "Accept-Encoding"
                if pack.wanted(request, r.status, r.headers):
                    return web.Response(body=await pack.pack(request.path, await r.read(), out),
                                        headers=out)
                resp = web.StreamResponse(status=r.status, headers=out)
                await resp.prepare(request)
                async for chunk in r.content.iter_chunked(64 * 1024):
                    await resp.write(chunk)
                await resp.write_eof()
                return resp
        except (aiohttp.ClientError, asyncio.TimeoutError) as e:
            if resp is not None and resp.prepared:
                # headers already sent: drop the connection, never append a 2nd response
                resp.force_close()
                if request.transport:
                    request.transport.close()
                raise
            if isinstance(e, asyncio.TimeoutError):
                return web.Response(status=504, text="stream backend timed out")
            return web.Response(status=502, text="stream backend unavailable")

    async def http_proxy(request):
        """Everything else (client assets, /api/* REST) goes to selkies as-is."""
        resp = await forward(request, request.rel_url.raw_path_qs)
        if request.method == "POST" and request.path.endswith("/api/switch") and 200 <= resp.status < 300:
            await _remember_mode(request)
        return resp

    async def _remember_mode(request):
        """Keep the sidebar's transport pick so a restarted/promoted selkies starts in it."""
        try:
            pick = await request.json()
            # The page's own fallback says so: one viewer's network is not a pick to keep.
            mode = None if pick.get("auto") is True else pick.get("mode")
        except Exception:
            return
        if mode not in ("webrtc", "websockets") or not state_file:
            return
        path = os.path.join(os.path.dirname(state_file), "stream-mode")  # = health.STREAM_MODE_NAME
        with open(path + ".tmp", "w") as f:
            f.write(mode)
        os.replace(path + ".tmp", path)
        log(f"viewer switched transport to {mode} (kept for restarts)")

    async def files(request):
        # Hand-rolled index: aiohttp's show_index emits ABSOLUTE hrefs
        # (/files/x), which escape the portal's /w/{sub} prefix and land on
        # the SPA (X-Frame-Options: DENY -> blocked iframe). Relative links
        # survive any prefix.
        import html as _html
        from pathlib import Path
        from urllib.parse import quote
        base = Path(files_dir).resolve()
        rel = request.match_info.get("path", "")
        target = (base / rel).resolve() if rel else base
        if not (target == base or target.is_relative_to(base)):
            raise web.HTTPForbidden()
        if target.is_file():
            return web.FileResponse(target)
        if not target.is_dir():
            raise web.HTTPNotFound()
        if not request.path.endswith("/"):
            # relative redirect keeps the reverse-proxy prefix intact
            raise web.HTTPMovedPermanently(quote(target.name) + "/")
        items = sorted(target.iterdir(),
                       key=lambda p: (not p.is_dir(), p.name.lower()))
        rows = "".join(
            f'<li><a href="{quote(p.name)}{"/" if p.is_dir() else ""}">'
            f'{_html.escape(p.name)}{"/" if p.is_dir() else ""}</a></li>'
            for p in items) or "<li><em>empty</em></li>"
        up = '<li><a href="../">../</a></li>' if target != base else ""
        body = (f"<!doctype html><meta charset='utf-8'><title>Files</title>"
                f"<style>body{{font:14px sans-serif;background:#fff;"
                f"color:#222;padding:1.5em}}li{{margin:.25em 0}}</style>"
                f"<h2>{_html.escape(str(target))}</h2><ul>{up}{rows}</ul>")
        return web.Response(text=body, content_type="text/html")

    wrtc = WebRTCGateway(
        transport=transport, idle_s=idle_timeout_s, idle_enabled=idle_enabled,
        max_session_s=max_session_s, webrtc_off=webrtc_off,
        hold_s=idle_timeout_s if idle_enabled and idle_timeout_s > 0 else BUSY_HOLD_S,
        viewers=viewers, seat=bool(seat_dir), live_port=live_port,
        write_state=_write_state, touch=lambda ts: last_input.update(ts=ts),
        kill_path=state_file and state_file + KILL_SUFFIX, attach=attach, detach=detach, submit_size=submit_size, submit_dpi=submit_dpi, taker=taker, log=log)
    gm = wrtc.gamemode = GameMode(viewers, size_owner, submit_size, bool(seat_dir), log)
    _write_state()   # reset any stale count from a previous gateway run

    app = web.Application(middlewares=[auth_mw], client_max_size=0)
    for path in ("/api/websockets", "/websockets", "/websocket"):
        app.router.add_get(path, ws_proxy)
    wrtc.install(app)
    app.router.add_post("/styx/gamemode", gm.handle)
    app.router.add_get("/", index)
    app.router.add_get("/styx-favicon", styx_favicon)
    if files_dir and os.path.isdir(files_dir):
        app.router.add_get("/files", files)
        app.router.add_get("/files/{path:.*}", files)
    app.router.add_route("*", "/{tail:.*}", http_proxy)
    return app


def main() -> None:
    listen_port, upstream_port = int(sys.argv[1]), int(sys.argv[2])
    user = os.environ["STYX_GW_USER"]
    password = os.environ["STYX_GW_PASSWORD"]
    files_dir = os.path.expanduser(
        os.environ.get("STYX_FILES_DIR", "~/Downloads"))
    state_file = os.environ.get("STYX_GW_STATE", "")
    idle_timeout_s = int(os.environ.get("STYX_GW_IDLE_TIMEOUT_S", "0") or "0")
    idle_lead_s = int(os.environ.get("STYX_GW_IDLE_WARN_S", "60") or "60")
    idle_enabled = os.environ.get("STYX_GW_IDLE_ENABLED", "") == "1"
    seat_dir = os.environ.get("STYX_GW_SEAT_DIR", "")
    icon_dir = os.environ.get("STYX_GW_ICON_DIR", "")
    transport = os.environ.get("STYX_GW_TRANSPORT", "")
    max_session_s = int(os.environ.get("STYX_GW_MAX_SESSION_S", "0") or "0")
    webrtc_off = os.environ.get("STYX_GW_WEBRTC_OFF", "") == "1"
    engine = os.environ.get("STYX_GW_ENGINE", "")   # "rs" = selkies 2.3 (no lockcursor shim)
    web.run_app(create_app(user, password, upstream_port, files_dir,
                           state_file=state_file, idle_timeout_s=idle_timeout_s,
                           idle_lead_s=idle_lead_s, idle_enabled=idle_enabled,
                           seat_dir=seat_dir, icon_dir=icon_dir,
                           transport=transport, max_session_s=max_session_s,
                           webrtc_off=webrtc_off, engine=engine,
                           live_resize=os.environ.get("STYX_GW_LIVE_RESIZE", "") == "1"),
                host="0.0.0.0", port=listen_port,
                shutdown_timeout=0.1)   # default 60: open viewers would hold up a restart


if __name__ == "__main__":
    main()
