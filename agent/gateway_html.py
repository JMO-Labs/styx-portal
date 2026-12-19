"""HTML shims injected into the selkies page and websocket message classification (pure helpers)."""
import json
from pathlib import Path


def _shim(name: str) -> str:
    return Path(__file__).with_name(f"shim_{name}.js").read_text(encoding="utf-8")


# How long the injected shim reports the tab as visible after load: long
# enough for the selkies client to connect and send START_VIDEO even when
# loaded in a hidden tab, short enough that a backgrounded tab stops
# decoding (its frame queue is unbounded) soon after.
VIS_GRACE_MS = 12000


def inject_title(html: str, hostname: str) -> str:
    """Inject a <head> shim that (1) pins the tab title to the workstation
    hostname and (2) forces the stream to stay live during connection, then
    restores native visibility semantics.

    Title: the selkies client hardcodes `document.title="Selkies"` at init (and
    re-sets it on reconnect), so a one-shot title loses the race. ponytail: a 1s
    poll re-asserts it; drop the interval if upstream stops clobbering it.

    Visibility: the selkies client sends STOP_VIDEO whenever `document.hidden`
    is true and only resumes on a `visibilitychange` back to visible. A page
    that (re)connects while already hidden fires no visibilitychange, so the
    seat stayed on a black "Waiting for stream". Fix: report visible during a
    short connect grace so START_VIDEO always flows, then RESTORE native
    visibility and fire a synthetic visibilitychange. Restoring matters: the
    client's decoded-frame queue is unbounded and only its document.hidden
    check drops frames when the tab is backgrounded — lying forever made
    hidden tabs accumulate VideoFrames for hours (session went sluggish until
    a refresh). With native semantics back, a hidden tab pauses cleanly and
    the next real visibilitychange resumes it.

    Hostname goes through json.dumps -> safe JS string literal (XSS-safe)."""
    script = (_shim("title")
              .replace("__STYX_TITLE__", json.dumps(hostname).replace("<", "\\u003c"))
              .replace("__STYX_VIS_GRACE_MS__", str(VIS_GRACE_MS)))
    if "</head>" in html:
        return html.replace("</head>", script + "</head>", 1)
    return script + html


def inject_idle_watchdog(html: str, timeout_s: int, lead_s: int,
                         enabled: bool) -> str:
    """Inject the inactivity overlay: a countdown warning at T-lead and a
    terminal 'timed out — Reconnect' screen at T. UX only — the gateway is the
    authority and closes the socket server-side (see create_app), so this needs
    no access to Selkies' WebSocket. The local clock and the server clock both
    start from the same last input, so they fire together without coordination;
    the gateway backstops a throttled/frozen background tab.

    No-op when disabled or timeout_s <= 0 (never times out). `lead_s` is clamped
    below timeout_s/2 so the warning can't outlive the timeout. Values are ints
    -> safe to interpolate into the script."""
    if not enabled or timeout_s <= 0:
        return html
    lead = max(1, min(int(lead_s), int(timeout_s) // 2))
    script = (_shim("idle").replace("__STYX_IDLE_T__", str(int(timeout_s)))
              .replace("__STYX_IDLE_LEAD__", str(lead)))
    if "</head>" in html:
        return html.replace("</head>", script + "</head>", 1)
    return script + html


# WebRTC page shim. Session id: a fresh uuid per page load, tagged onto the
# signaling WebSocket URL as `styx_vid` (the gateway keys the session on it) and
# sent with every beacon. Beacons: real input while visible -> POST
# styx/activity, leading edge then trailing every 15 s, with the relay bytes
# the client received (cumulative: per-pair peaks summed over every selected
# candidate pair of every peer connection, so it never goes backwards). Every
# 30 s a bytes-only report (active:false) keeps TURN metering honest while idle.
# Resize/fullscreen/DPI change -> styx/refit {w,h,dpr,dpi} (the "r,", "s," and
# SETTINGS messages ride the data channel, which the gateway cannot see). Relative URLs: pages live under /w/<sub>/.
WEBRTC_JS = _shim("webrtc")


def inject_webrtc(html: str, enabled: bool) -> str:
    """Session tag, input beacons, refit posts (WEBRTC_JS); inert until a WebRTC
    signaling socket opens, so WebSockets sessions are untouched."""
    if not enabled or "</head>" not in html:
        return html
    return html.replace("</head>", WEBRTC_JS + "</head>", 1)


# Game mode (selkies posts gamingModeUpdate): pin the seat size, and go
# fullscreen on the next click so selkies arms pointer + keyboard lock.
GAMEMODE_JS = _shim("gamemode")


# Pointer-locked cursor. On lock selkies asks the server to embed the cursor in
# the video, but GNOME's portal draws no cursor on the headless seat (verified:
# "cursor embedded" session, no sprite in frames) and the switch reopens the
# capture. So: drop that switch, and while locked draw selkies' own cursor sprite
# client-side, moved by the lock's movement deltas (server deltas are those
# deltas scaled to server pixels, so on screen they match 1:1) and clamped to
# the stream; hidden whenever the remote cursor is hidden (sprite cleared).
# While locked it also asks selkies for its pointer echo (`pointer,<display>,<x>,
# <y>,<scale>,<seq>`: the server pointer in server pixels, including the page's
# pointer messages up to <seq>; needs a pixelflux reporting the host cursor) and
# draws the sprite there plus the relative moves sent after <seq>, so it tracks
# the real pointer through game warps and acceleration without drifting. Until
# a lock's first moved echo arrives it falls back to summing the deltas.
LOCKCURSOR_JS = _shim("lockcursor")


def inject_gamemode(html: str, lockcursor: bool = True) -> str:
    """Both transports: game-mode seat pin + auto-fullscreen (GAMEMODE_JS) and,
    unless the engine is selkies 2.3 (lockcursor=False), the pointer-locked
    cursor overlay (LOCKCURSOR_JS)."""
    if "</head>" not in html:
        return html
    return html.replace("</head>", GAMEMODE_JS + (LOCKCURSOR_JS if lockcursor else "") + "</head>", 1)


def inject_favicon(html: str, etag: str) -> str:
    """Replace the selkies tab icon with the workstation icon (styx-favicon, relative: streams live under /w/<sub>/).
    Selkies sets its own <link rel=icon>, so remove those and re-assert ours
    when the head mutates. ponytail: observer + 2s poll backstop; ceiling is
    one querySelectorAll per 2s. `etag` goes through json.dumps with '<'
    escaped, so it cannot close the script tag."""
    href = json.dumps("styx-favicon?v=" + etag).replace("<", "\\u003c")
    script = _shim("favicon").replace("__STYX_ICON_HREF__", href)
    if "</head>" in html:
        return html.replace("</head>", script + "</head>", 1)
    return script + html


CURSOR_HIDE_CSS = ("<style id=\"styx-cursor\">video,canvas,#videoContainer,"
                   "#overlayInput{cursor:none !important}"
                   # selkies 2.0 client-drawn cursor: an id-less fixed canvas
                   # appended to <body> with z-index 999999.
                   'body>canvas[style*="999999"]{display:none !important}'
                   "</style>")


def inject_cursor_hide(html: str, enabled: bool) -> str:
    """GNOME portal capture bakes the cursor into the video and sends no cursor
    metadata, so the browser cursor doubles it (flicker, stale cursor on leave).
    Hide the browser one; the in-video cursor is the only cursor (spec 5.2)."""
    if not enabled or "</head>" not in html:
        return html
    return html.replace("</head>", CURSOR_HIDE_CSS + "</head>", 1)


TOUCH_SCROLL_JS = _shim("touch_scroll")


def inject_touch_scroll(html: str) -> str:
    """A touchscreen's two-finger scroll goes out as selkies' finger scroll
    (`sf` deltas, `sfe` on lift) instead of one wheel notch per 50 px: smooth,
    and the lift is the axis stop GNOME starts its kinetic scroll on. Selkies
    2.1 sends `sf` only for a touchpad's wheel events; the page already holds
    `fingerScroll` from the server's display config, so a session without
    finger scroll keeps the notches. ponytail: patches minified client
    internals (_twoFingerMove, _endFingerScroll); a client lacking them is
    left alone. Drop once upstream routes touch scroll through sf (issue TBD)."""
    if "</head>" not in html:
        return html
    return html.replace("</head>", TOUCH_SCROLL_JS + "</head>", 1)


def is_activity(data) -> bool:
    """Whether a client->server message counts as user activity for idle timing.

    Selkies multiplexes protocol/telemetry with input on one channel; counting
    the automated traffic resets the idle clock continuously so the seat never
    times out. The command token (text before the first comma) tells them apart:
      - ALL-CAPS commands are protocol, all automated: CLIENT_FRAME_ACK (one per
        video frame — the dominant resetter), START_AUDIO, START/STOP_VIDEO,
        SETTINGS, SESSION, SET_NATIVE_CURSOR_RENDERING, FILE_UPLOAD_ERROR.
      - '_'-prefixed are internal stats on a timer (_f framerate ~5s, _crf, _rc).
      - 'pong' is the keepalive reply to the server ping.
    Real user input uses lowercase codes — mouse 'm2', keyboard, clipboard 'cw',
    resize 'r'/'s' — and binary frames. Those count.

    Caps-token rule (not an explicit blocklist) so a new protocol command can't
    silently re-break idle."""
    if not isinstance(data, str):
        return True
    cmd = data.split(",", 1)[0]
    return not (cmd.isupper() or cmd.startswith("_") or cmd == "pong")


def is_bare_motion(data) -> bool:
    """A pointer move with no button held and no wheel ('m'/'m2',x,y,0,0...).
    With the browser-drawn cursor it changes nothing on screen, so a still
    desktop answers it with no frames: it must not re-arm the stall watchdog."""
    if not isinstance(data, str):
        return False
    t = data.split(",")
    return t[0] in ("m", "m2") and len(t) >= 5 and t[3] == "0" and t[4] == "0"
