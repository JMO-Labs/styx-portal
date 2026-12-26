"""Refit the headless GNOME seat to the browser size (spec: phase 0.5).

The gateway watches the browser's `r,WxH[,display]` messages. Once the size
has held for SETTLE_S and differs from the live seat size (<install>/seat-size) it writes <install>/refit-request
and aborts every client socket (the browser sees 1006); the agent resizes the
virtual monitor in place and restarts selkies, then clears the request. selkies
2.1 reconnects in place by itself, and the gateway holds the new upgrade until
the request is cleared; HOLD_HTML covers a full reload. Pure helpers only."""
import os
import re
import time
from pathlib import Path


def _shim(name: str) -> str:
    return Path(__file__).with_name(f"shim_{name}.js").read_text(encoding="utf-8")


BUSY_CODE = 4003     # gateway refused: another tab holds the seat
# HiDPI browsers send device px. The most a VA-API or NVENC AV1/HEVC encoder takes;
# the page itself stays under H.264's 4096.
MIN_W, MIN_H, MAX_W, MAX_H = 642, 480, 8192, 4352
# Even for the encoder, multiple of 3 for Mutter: it offers 1.5x and 3x (the
# seat's SCALES) only when both sides divide exactly, e.g. not at 4096x2304.
GRID_PX = 6
TOLERANCE_PX = 16
MIN_INTERVAL_S = 3.0
LIVE_CHECK_S = 2.5      # an engine that resizes live gets this long before the seat is refitted
SETTLE_S = 0.25         # browser size must hold this long before a refit (client debounces 500 ms first)
_RESIZE = re.compile(r"r,(\d{1,5})x(\d{1,5})(?:,.*)?")
_SIZE = re.compile(r"(\d{1,5})x(\d{1,5})")

# Per-tab id. selkies 2.1 reconnects its stream socket by itself, so the only
# job left here is tagging each stream websocket URL with `styx_vid` (the
# gateway's seat hold + size ownership key on it). selkies opens its socket via
# worker.postMessage({type:'open',url,...}); the page-socket fallback goes
# through window.WebSocket. Both are wrapped.
RELOAD_JS = _shim("refit")
# Served with 200 while the seat is rebuilt (only reached by a full reload):
# any 5xx would be swapped by Traefik's instance-unavailable page, which
# bounces the viewer to the portal.
HOLD_HTML = ('<!doctype html><html><head><title>Resizing desktop</title></head>'
             '<body id="styx-hold" style="margin:0;background:#0c1730;color:rgba(255,255,255,.9);'
             'font:500 14px system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh">'
             'Resizing…<script>function styxWait(){fetch(location.href,{cache:\'no-store\'}).then(function(r)'
             '{if(r.ok&&!r.headers.get(\'X-Styx-Hold\'))location.reload();else throw 0})'
             '.catch(function(){setTimeout(styxWait,400)})}styxWait()</script></body></html>')


def clamp(w: int, h: int, grid: int = GRID_PX) -> tuple[int, int]:
    w = min(max(w, MIN_W), MAX_W)
    h = min(max(h, MIN_H), MAX_H)
    return w // grid * grid, h // grid * grid


def grid_for(scale: float) -> int:
    """The coarsest step the seat's scale needs: 1.5x and 3x want multiples of 3."""
    return GRID_PX if scale in (1.5, 3.0) else 2


def live_resize(msg: str, grid: int) -> str:
    """The page's `r,WxH[,display]` as an engine that resizes the monitor itself takes it."""
    w, h = clamp(*parse_resize(msg), grid)
    return ",".join([f"r,{w}x{h}", *msg.split(",")[2:]])


def live_settings(settings: dict, grid: int) -> dict:
    """A page's SETTINGS with the size it opens at put where the seat can run it."""
    try:
        w, h = int(settings["initialClientWidth"]), int(settings["initialClientHeight"])
    except (KeyError, TypeError, ValueError):
        return settings
    w, h = clamp(w, h, grid)
    return {**settings, "initialClientWidth": w, "initialClientHeight": h}


def parse_resize(msg) -> tuple[int, int] | None:
    if not isinstance(msg, str):
        return None
    m = _RESIZE.fullmatch(msg)
    return (int(m[1]), int(m[2])) if m else None


def decide(req, current, last_refit_ts: float, now: float, grid: int = GRID_PX):
    """Target size for a refit, None when close enough, or a float: seconds to
    wait because the last refit was < MIN_INTERVAL_S ago (caller re-arms)."""
    if not differs(req, current, grid):
        return None
    wait = MIN_INTERVAL_S - (now - last_refit_ts)
    if wait > 0:
        return wait
    return clamp(*req, grid)


def differs(req, current, grid: int = GRID_PX) -> bool:
    """Whether the (clamped) browser size is off the live seat size by > 16 px."""
    w, h = clamp(*req, grid)
    return (not current or current[0] % grid != 0 or current[1] % grid != 0
            or abs(w - current[0]) > TOLERANCE_PX or abs(h - current[1]) > TOLERANCE_PX)


def page_capped(req, current) -> bool:
    """Whether the live size is the browser's scaled down by the page itself: a WebRTC page
    keeps its stream inside H.264's limits (a side of 4080, 36864 macroblocks), and the engine
    sized the monitor to that."""
    if not current:
        return False
    (w, h), (cw, ch) = req, current
    at_limit = max(cw, ch) >= 4080 - TOLERANCE_PX or cw * ch >= 0.97 * 36864 * 256
    return at_limit and cw < w and ch < h and abs(cw * h / w - ch) <= TOLERANCE_PX


def read_size(path) -> tuple[int, int] | None:
    try:
        m = _SIZE.fullmatch(Path(path).read_text().strip())
    except OSError:
        return None
    return (int(m[1]), int(m[2])) if m else None


def write_size(path, w: int, h: int) -> None:
    p = Path(path)
    tmp = p.with_name(p.name + ".tmp")
    tmp.write_text(f"{w}x{h}")
    os.replace(tmp, p)


def request(path, w: int, h: int) -> None:
    write_size(path, w, h)


def pending(path) -> bool:
    return Path(path).exists()


def clear_request(path) -> None:
    Path(path).unlink(missing_ok=True)


def wait_for_request(path, timeout: float, poll: float = 0.25,
                     sleep=time.sleep, clock=time.monotonic, stop=None):
    """Sleep up to `timeout`, returning early with a pending request's size, or
    None as soon as stop() is true. An unparsable request file is cleared."""
    end = clock() + timeout
    while True:
        if stop and stop():
            return None
        req = read_size(path)
        if req:
            return req
        if pending(path):
            clear_request(path)
        left = end - clock()
        if left <= 0:
            return None
        sleep(min(poll, left))


def inject_reload(html: str, enabled: bool) -> str:
    if not enabled or "</head>" not in html:
        return html
    return html.replace("</head>", RELOAD_JS + "</head>", 1)


class SizeOwner:
    """The controller owns the seat size. Released when the owner leaves, so the
    next viewer to resize claims it."""
    def __init__(self):
        self.owner = None

    def claim(self, cid) -> bool:
        if self.owner is None:
            self.owner = cid
        return self.owner == cid

    def release(self, cid) -> None:
        if self.owner == cid:
            self.owner = None
