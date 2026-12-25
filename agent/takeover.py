"""Ask, then take over: a second device is told who has the seat and may move the stream to itself.
The page's half is shim_takeover.js, shared with the Windows agent (styx-core gateway/takeover.rs)."""
import asyncio
import time
from pathlib import Path
from urllib.parse import unquote_plus

import refit

MOVED_CODE = 4004       # sent to a socket whose stream moved to another device
GUARD_S = 1.5           # a second take-over this soon is refused: selkies allows 3 in 5 s
CLOSE_WAIT_S = 1.0      # a device that is gone never answers the close
HELD_S = 3.0            # the count of viewers stays above 0 this long, until the new one is counted
FALLBACK = "another device"
JS = Path(__file__).with_name("shim_takeover.js")
HIDDEN_JS = JS.with_name("shim_hidden.js")
LOADRETRY_JS = JS.with_name("shim_loadretry.js")


def label_of(raw: str) -> str:
    """A device name fit to show: ASCII letters, digits, space, `-`, `.`, at most 32."""
    return "".join(c for c in raw if c.isascii() and (c.isalnum() or c in " -."))[:32].strip()


def label_from_ua(ua: str) -> str:
    return next((k for k in ("iPhone", "iPad", "Android", "Windows", "Mac", "Linux") if k in ua),
                FALLBACK)


def split_flags(raw_qs: str, ua: str) -> tuple[str, bool, str, bool]:
    """(query string without our flags, whether it takes over, device name, whether the page has our
    script and so can ask). The flags never reach selkies."""
    take, dev, keep = False, "", []
    for part in raw_qs.split("&"):
        if part.startswith("styx_takeover="):
            take = take or part == "styx_takeover=1"
        elif part.startswith("styx_dev="):
            dev = label_of(unquote_plus(part[9:]))
        elif part:
            keep.append(part)
    return "&".join(keep), take, dev or label_from_ua(ua), bool(dev)


class Takeover:
    def __init__(self, viewers, write_state):
        self.viewers, self.write_state = viewers, write_state
        self.last = (float("-inf"), "")
        self.held = 0

    async def refusal(self, vid: str, take: bool, label: str, asks: bool,
                      hold_s: float) -> bytes | None:
        """Why this controller may not connect, or None once the seat is free for it. Runs before
        selkies hears of it: selkies would close the active device in its own words."""
        now = time.time()
        if not take:
            who = self.viewers.busy(vid, now, hold_s)
            if not who:
                return None
            # A page from before the script stops retrying only on "superseded".
            return f"busy:{who}".encode() if asks else b"superseded: in use on another device"
        others = [r for r in self.viewers.live() if not r.shared and r.vid != vid]
        if not others:
            return None
        if now - self.last[0] < GUARD_S:
            return f"busy:{self.last[1]}".encode()
        self.last = (now, label)
        self.held += 1
        asyncio.get_running_loop().call_later(HELD_S, self._release)
        await self._move(others, label)
        return None

    async def take_watch(self, vid: str, label: str) -> None:
        """Over WebRTC selkies keeps one watcher: two would throw each other out for ever. The
        newest has it, and the older is told, which ends its retries."""
        await self._move([r for r in self.viewers.live() if r.shared and r.vid != vid], label)

    async def _move(self, recs, label: str) -> None:
        closes = [asyncio.ensure_future(ws.close(code=MOVED_CODE, message=f"moved:{label}".encode()))
                  for r in recs for ws in list(r.socks)]
        if closes:
            await asyncio.wait(closes, timeout=CLOSE_WAIT_S)

    def _release(self) -> None:
        self.held -= 1
        self.write_state()


async def refuse(request, reason: bytes):
    from aiohttp import web
    ws = web.WebSocketResponse()
    await ws.prepare(request)
    await ws.close(code=refit.BUSY_CODE, message=reason)
    return ws


def inject(html: str) -> str:
    """First in the head: it wraps WebSocket and Worker before any other script does."""
    if "<head>" not in html:
        return html
    return html.replace("<head>", f'<head>{LOADRETRY_JS.read_text()}{HIDDEN_JS.read_text()}<script id="styx-takeover">{JS.read_text()}</script>', 1)
