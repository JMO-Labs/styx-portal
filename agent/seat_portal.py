"""Styx GNOME seat helper (runs with the SYSTEM python3: dbus-python, PyGObject
and GStreamer's pipewiresrc). Only ever run on the seat's private session bus.

1. Portal backend `org.freedesktop.impl.portal.desktop.styx`: ScreenCast and
   RemoteDesktop implemented on Mutter's own D-Bus APIs, so there is no consent
   dialog. The cursor travels as metadata and the browser draws it (no lag).
2. Holds the seat's virtual monitor at WxH (argv[1]) via Mutter RecordVirtual
   plus a fakesink consumer whose caps fix the size, inside the seat's one
   RemoteDesktop+ScreenCast session. Portal sessions borrow it: screen 1 is
   that monitor's own stream (a RecordMonitor dies whenever its monitor moves).
3. Once Mutter reports that monitor current, starts xdg-desktop-portal
   --replace (it reads XDG_DESKTOP_PORTAL_DIR) and writes WxH to
   $STYX_PORTAL_READY.
4. Serves the seat's clipboard (all flavours) to selkies via seat_clipboard.py
   on the RemoteDesktop session (Mutter has no wlr/ext data-control)."""
import os
import signal
import subprocess
import sys
import time

import dbus
import dbus.bus
import dbus.service
import gi
from dbus.mainloop.glib import DBusGMainLoop

gi.require_version("Gst", "1.0")
from gi.repository import GLib, Gst  # noqa: E402

from seat_clipboard import ClipboardServer  # noqa: E402
from seat_hold import STUCK_S, Holder  # noqa: E402, F401
import seat_input  # noqa: E402
from seat_input import (_abs, _axis, _button, _discrete, _forward, _key,  # noqa: E402, F401
                        _motion, _ordered, PAIRED, REORDER_S, release_held)
import seat_monitor  # noqa: E402
from seat_monitor import (CURSOR_METADATA_BIT, CURSOR_MODE, M, Monitor, _first_only, _mutter,  # noqa: E402, F401
                          _once_false, _seat_scale, caps, logical_geometry, parse_fps)
from seat_scale import apply_scale, live_path, read_scale  # noqa: E402
import refit  # noqa: E402
import seat_systemd  # noqa: E402
from seat_systemd import SD_NAME, SystemdStub, snap_scope_props  # noqa: E402, F401

BUS_NAME = "org.freedesktop.impl.portal.desktop.styx"
PATH = "/org/freedesktop/portal/desktop"
SC_IFACE = "org.freedesktop.impl.portal.ScreenCast"
RD_IFACE = "org.freedesktop.impl.portal.RemoteDesktop"
SESS_IFACE = "org.freedesktop.impl.portal.Session"
FRONTENDS = ("/usr/libexec/xdg-desktop-portal", "/usr/lib/xdg-desktop-portal")
LIVE_TRIES = 50         # x 200 ms = 10 s for the monitor to come up
HOLD_AFTER_TRIES = 40   # x 25 ms: a resize waiting on a capture's Close holds anyway after 1 s

bus = None              # set in main(); classes only touch it at call time
monitor = None          # the seat's Monitor, set in main()
sessions = {}


def log(*a):
    print("[seat-portal]", time.strftime("%H:%M:%S") + f".{int(time.time()*1000)%1000:03d}", *a, flush=True)


def parse_args(argv) -> tuple[int, int, int]:
    """argv: prog WxH [--max-fps N]"""
    w, h = parse_size(argv[1])
    fps = argv[i + 1] if "--max-fps" in argv[2:-1] and (i := argv.index("--max-fps")) else None
    return w, h, parse_fps(fps)


def parse_size(arg: str) -> tuple[int, int]:
    w, h = (int(v) for v in arg.lower().split("x"))
    if w <= 0 or h <= 0:
        raise ValueError(arg)
    return w, h


class Session(dbus.service.Object):
    def __init__(self, handle):
        super().__init__(bus, handle)
        self.handle = str(handle)
        self.rd = self.rd_path = self.stream_path = self.clip = self.sc = None
        self.borrowed = False           # rd is the seat's (Monitor): never stopped here
        self.reads_monitor = False      # the capture reads the seat monitor: Monitor let go
        self.devices = 3
        self.want_screen = True
        self.virtual = False            # SelectSources asked for a virtual monitor (types & 4)
        self.vstream = None             # its stream inside the input session's ScreenCast session
        self.paths = {}                 # PipeWire node id -> Mutter stream object path
        self.scale = _seat_scale()      # fixed per session: a scale change restarts selkies
        self.down, self.early = set(), {}   # _ordered: held keys/buttons, early releases

    @dbus.service.method(SESS_IFACE)
    def Close(self):
        log("Close", self.handle)
        if self.borrowed:
            release_held(self)
        if self.clip is not None:
            self.clip.stop()
        try:
            if self.rd is not None and not self.borrowed:
                self.rd.Stop()
            if self.vstream is not None:
                self.vstream.Stop()
            if self.virtual and self.sc is not None:
                self.sc.Stop()
        except dbus.DBusException as e:
            log("stop failed:", e)
        sessions.pop(self.handle, None)
        self.give_back()
        self.remove_from_connection()

    def give_back(self):
        """The capture stopped reading the seat monitor: Monitor holds it again."""
        if self.reads_monitor and not any(s.reads_monitor for s in sessions.values()):
            monitor.hold()

    @dbus.service.signal(SESS_IFACE)
    def Closed(self):
        pass

    def lost(self):
        """Mutter ended the session under us: tell the client and forget it."""
        if self.handle not in sessions:
            return
        log("session lost (Mutter closed it)", self.handle)
        if self.clip is not None:
            self.clip.stop()
        for m in (self.vstream, self.sc, None if self.borrowed else self.rd):  # tear the Mutter side down: its PipeWire
            try:                          # node must die, not just pause
                if m is not None:
                    m.Stop()
            except dbus.DBusException as e:
                log("stop failed:", e)
        self.vstream = self.sc = self.rd = None
        sessions.pop(self.handle, None)
        self.give_back()
        self.Closed()
        self.remove_from_connection()


class Portal(dbus.service.Object):
    def __init__(self):
        super().__init__(bus, PATH)

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ss", out_signature="v")
    def Get(self, iface, prop):
        return self.GetAll(iface)[prop]

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface):
        if iface == SC_IFACE:
            return {"AvailableSourceTypes": dbus.UInt32(5),
                    # Metadata only: every stream is the monitor's own, made once with
                    # CURSOR_MODE metadata. Offering embedded made selkies 2.3 (pointer lock
                    # asks for it) reopen for it, then neither side drew the cursor.
                    "AvailableCursorModes": dbus.UInt32(CURSOR_METADATA_BIT), "version": dbus.UInt32(5)}
        if iface == RD_IFACE:
            return {"AvailableDeviceTypes": dbus.UInt32(3), "version": dbus.UInt32(2)}
        return {}

    def _start_virtual(self, s, ok):
        """A second screen on a new virtual monitor, recorded inside the seat's
        input session: Mutter maps libei input onto that session's streams, so
        the pointer reaches it. Close stops just this stream."""
        if s.vstream is not None:
            return
        props = dbus.Dictionary(
            {"cursor-mode": dbus.UInt32(CURSOR_MODE), "is-platform": dbus.Boolean(True)},
            signature="sv")
        s.stream_path = monitor.sc.RecordVirtual(props)
        s.vstream = dbus.Interface(bus.get_object(M + "ScreenCast", s.stream_path),
                                   M + "ScreenCast.Stream")
        sobj = bus.get_object(M + "ScreenCast", s.stream_path)

        def added(node):
            params = dbus.Interface(sobj, dbus.PROPERTIES_IFACE).Get(
                M + "ScreenCast.Stream", "Parameters")
            log("virtual stream node", int(node))
            s.paths[int(node)] = str(s.stream_path)
            ok(dbus.UInt32(0), dbus.Dictionary({
                "streams": dbus.Array([stream_entry(node, params, 4)], signature="(ua{sv})"),
                "devices": dbus.UInt32(0)}, signature="sv"))
        bus.add_signal_receiver(added, "PipeWireStreamAdded",
                                M + "ScreenCast.Stream", path=s.stream_path)
        s.vstream.Start()

    def _start(self, s, ok):
        """Every portal session borrows the seat's one Mutter input session
        (Monitor): screen 1 is its virtual monitor's own stream, which, unlike
        a RecordMonitor, survives the monitor moving or resizing."""
        try:
            if s.virtual:
                return self._start_virtual(s, ok)
            s.rd, s.rd_path, s.borrowed = monitor.rd, monitor.rd_path, True
            if s.clip is None:
                try:
                    s.clip = ClipboardServer(s.rd, lambda fn, member, p=s.rd_path:
                                             bus.add_signal_receiver(
                                                 fn, member, M + "RemoteDesktop.Session",
                                                 path=p))
                except (RuntimeError, OSError, dbus.DBusException) as e:
                    log("clipboard off:", e)   # streaming still works
            reply = {"devices": dbus.UInt32(s.devices),
                     "clipboard_enabled": dbus.Boolean(s.clip is not None)}
            if s.want_screen:
                s.stream_path = monitor.stream_path
                s.paths[monitor.node] = str(monitor.stream_path)
                log("stream node", monitor.node)
                reply["streams"] = dbus.Array(
                    [stream_entry(monitor.node, monitor.params(), 4)], signature="(ua{sv})")
            answer = _first_only(lambda: ok(dbus.UInt32(0), dbus.Dictionary(reply, signature="sv")))
            if not s.want_screen:
                answer()
                return
            # Answer only once the holder let go: the capture connects on the
            # reply, and two readers on the node fail both. A wedged holder
            # still gets an answer (and the watchdog in main() exits).
            s.reads_monitor = True
            monitor.release(done=answer)
            GLib.timeout_add(int(STUCK_S * 1000), _once_false(answer))
        except dbus.DBusException as e:
            log("start failed:", e)
            ok(dbus.UInt32(2), dbus.Dictionary({}, signature="sv"))


def stream_entry(node, params, source_type):
    """One `(ua{sv})` stream of a Start reply: node, the logical geometry Mutter
    gave (a missing one stays missing: a 0x0 size maps every point to 0,0),
    source type."""
    d = {k: dbus.Struct(params[k], signature="ii") for k in ("position", "size") if k in params}
    d["source_type"] = dbus.UInt32(source_type)
    return (dbus.UInt32(int(node)), dbus.Dictionary(d, signature="sv"))


def _m(iface, member, sig, out="ua{sv}", **kw):
    def deco(fn):
        fn.__name__ = member
        return dbus.service.method(iface, in_signature=sig, out_signature=out, **kw)(fn)
    return deco


def _create(self, handle, session_handle, app_id, options):
    log("CreateSession", session_handle, app_id)
    sessions[str(session_handle)] = Session(session_handle)
    return dbus.UInt32(0), dbus.Dictionary({"session_id": str(session_handle)}, signature="sv")


def sc_create(self, handle, session_handle, app_id, options):
    return _create(self, handle, session_handle, app_id, options)


def rd_create(self, handle, session_handle, app_id, options):
    return _create(self, handle, session_handle, app_id, options)


def sc_start(self, handle, session_handle, app_id, parent_window, options, ok, err):
    self._start(sessions[str(session_handle)], ok)


def rd_start(self, handle, session_handle, app_id, parent_window, options, ok, err):
    self._start(sessions[str(session_handle)], ok)


def source_types(options) -> int:
    """Mutter source type to serve: 4 (virtual) when the client asked for it, else 1."""
    return 4 if int(options.get("types", 1)) & 4 else 1


def sc_select(self, handle, session_handle, app_id, options):
    s = sessions[str(session_handle)]
    s.virtual = source_types(options) == 4
    s.want_screen = True   # cursor_mode ignored: always metadata
    return dbus.UInt32(0), dbus.Dictionary({}, signature="sv")


def rd_select(self, handle, session_handle, app_id, options):
    sessions[str(session_handle)].devices = int(options.get("types", 3))
    return dbus.UInt32(0), dbus.Dictionary({}, signature="sv")


def _session(handle):
    return sessions[str(handle)]


def rd_eis(self, session_handle, app_id, options):
    # libei absolute motion is logical; pixelflux >= 2.2.2 maps it into the
    # stream's logical region (pixelflux#55), so a scaled seat no longer needs
    # the Notify fallback. Notify still gets its x scale in _abs below.
    return sessions[str(session_handle)].rd.ConnectToEIS(dbus.Dictionary({}, signature="sv"))


SC_METHODS = {
    "CreateSession": _m(SC_IFACE, "CreateSession", "oosa{sv}")(sc_create),
    "SelectSources": _m(SC_IFACE, "SelectSources", "oosa{sv}")(sc_select),
    "Start": _m(SC_IFACE, "Start", "oossa{sv}", async_callbacks=("ok", "err"))(sc_start),
}
RD_METHODS = {
    "CreateSession": _m(RD_IFACE, "CreateSession", "oosa{sv}")(rd_create),
    "SelectDevices": _m(RD_IFACE, "SelectDevices", "oosa{sv}")(rd_select),
    "Start": _m(RD_IFACE, "Start", "oossa{sv}", async_callbacks=("ok", "err"))(rd_start),
    "ConnectToEIS": _m(RD_IFACE, "ConnectToEIS", "osa{sv}", out="h")(rd_eis),
    "NotifyPointerMotion": _m(RD_IFACE, "NotifyPointerMotion", "oa{sv}dd", out="")(
        _forward("NotifyPointerMotionRelative", _motion, _session)),
    "NotifyPointerMotionAbsolute": _m(RD_IFACE, "NotifyPointerMotionAbsolute", "oa{sv}udd",
                                      out="")(_forward("NotifyPointerMotionAbsolute", _abs, _session)),
    "NotifyPointerButton": _m(RD_IFACE, "NotifyPointerButton", "oa{sv}iu", out="")(
        _forward("NotifyPointerButton", _button, _session)),
    "NotifyPointerAxis": _m(RD_IFACE, "NotifyPointerAxis", "oa{sv}dd", out="")(
        _forward("NotifyPointerAxis", _axis, _session)),
    "NotifyPointerAxisDiscrete": _m(RD_IFACE, "NotifyPointerAxisDiscrete", "oa{sv}ui", out="")(
        _forward("NotifyPointerAxisDiscrete", _discrete, _session)),
    "NotifyKeyboardKeycode": _m(RD_IFACE, "NotifyKeyboardKeycode", "oa{sv}iu", out="")(
        _forward("NotifyKeyboardKeycode", _key, _session)),
    "NotifyKeyboardKeysym": _m(RD_IFACE, "NotifyKeyboardKeysym", "oa{sv}iu", out="")(
        _forward("NotifyKeyboardKeysym", _key, _session)),
}
# ScreenCast and RemoteDesktop share member names: one class level each (see docstring).
ScreenCastLevel = type("ScreenCastLevel", (Portal,), SC_METHODS)
Seat = type("Seat", (ScreenCastLevel,), RD_METHODS)


def _write_ready(path: str, text: str) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w") as f:
        f.write(text)
    os.replace(tmp, path)


def selftest() -> int:
    sc, rd = ScreenCastLevel.__dict__, Seat.__dict__
    assert sc["CreateSession"]._dbus_interface == SC_IFACE
    assert sc["Start"]._dbus_interface == SC_IFACE
    assert rd["CreateSession"]._dbus_interface == RD_IFACE
    assert rd["Start"]._dbus_interface == RD_IFACE
    assert rd["NotifyPointerMotionAbsolute"]._dbus_in_signature == "oa{sv}udd"
    assert rd["ConnectToEIS"]._dbus_out_signature == "h"
    assert parse_size("2552x1294") == (2552, 1294)
    assert SystemdStub.__dict__["StartUnit"]._dbus_out_signature == "o"
    print("selftest ok", flush=True)
    return 0


def main(argv) -> int:
    global bus
    if argv[1:] == ["--selftest"]:
        return selftest()
    w, h, fps = parse_args(argv)
    DBusGMainLoop(set_as_default=True)
    Gst.init(None)
    bus = dbus.SessionBus()
    seat_systemd.bus, seat_systemd.log = bus, log
    seat_monitor.bus, seat_monitor.log, seat_input.log = bus, log, log
    name = dbus.service.BusName(BUS_NAME, bus)  # noqa: F841 — held for life
    Seat()
    sd_name = dbus.service.BusName(SD_NAME, bus)  # noqa: F841 — private bus only
    SystemdStub()
    ready = os.environ.get("STYX_PORTAL_READY", "")
    loop = GLib.MainLoop()
    st = {"rc": 0, "tries": 0, "frontend": None}

    def on_closed():
        log("virtual monitor session closed (screen-share Stop?); exiting")
        st["rc"] = 1
        loop.quit()

    global monitor
    mon = monitor = Monitor(w, h, on_closed, fps,
                            reading=lambda: any(s.reads_monitor for s in sessions.values()))

    def poll():
        if mon.playing and mon.is_current():
            exe = next((p for p in FRONTENDS if os.path.exists(p)), None)
            if exe is None:
                log("xdg-desktop-portal not found")
                st["rc"] = 1
                loop.quit()
                return False
            st["frontend"] = subprocess.Popen([exe, "--replace"])
            if ready:
                _write_ready(ready, f"{w}x{h}")
            log("ready", f"{w}x{h}")
            GLib.timeout_add(25, watch_resize)
            GLib.timeout_add(250, watch_scale)
            GLib.timeout_add(500, watch_holder)
            bus.add_signal_receiver(on_monitors, "MonitorsChanged",
                                    "org.gnome.Mutter.DisplayConfig")
            return False
        st["tries"] += 1
        if st["tries"] >= LIVE_TRIES:
            log(f"virtual monitor {w}x{h} never became current")
            st["rc"] = 1
            loop.quit()
            return False
        return True

    rq = {"path": os.path.join(os.path.dirname(ready), "seat-resize-request") if ready else "",
          "pending": None, "tries": 0}

    sc = {"path": os.environ.get("STYX_SEAT_SCALE_FILE", ""), "mtime": None, "first": True}

    def watch_scale():
        """<install>/seat-scale = 1|2 -> logical scale; applied at startup, on
        file change and after each resize."""
        try:
            m = os.stat(sc["path"]).st_mtime_ns if sc["path"] else -1
        except OSError:
            m = -1
        if m != sc["mtime"] or sc["first"]:
            sc["mtime"], sc["first"] = m, False
            apply_scale(bus, read_scale(sc["path"]) if sc["path"] else 1, log,
                        live_path(sc["path"]) if sc["path"] else "")
        return True

    def watch_resize():
        """<runtime>/seat-resize-request = WxH -> in-place resize; the ready
        file follows once Mutter reports the new mode current (seat_gnome
        resize_live waits on it)."""
        if rq["pending"] is None:
            try:
                size = parse_size(open(rq["path"]).read().strip())
            except (OSError, ValueError, IndexError):
                return True
            os.unlink(rq["path"])
            rq["pending"], rq["tries"] = size, 0
            mon.resize(*size)
            return True
        rq["tries"] += 1
        if rq["tries"] == HOLD_AFTER_TRIES:
            mon.hold()          # the capture's Close never came: hold anyway (no-op if held)
        if mon.is_current():
            # A resize can reset the scale: re-apply BEFORE ready, so the
            # selkies started on ready opens its stream at the final scale
            # (Mutter maps pointer input with the scale the stream was made at).
            sc["mtime"] = None
            watch_scale()
            _write_ready(ready, f"{mon.w}x{mon.h}")
            log("resized live", f"{mon.w}x{mon.h}", f"after {rq['tries']*25} ms")
            rq["pending"] = None
        elif rq["tries"] >= LIVE_TRIES * 8:        # 10 s at 25 ms
            log("resize never became current", f"{mon.w}x{mon.h}")
            rq["pending"] = None
        return True

    def on_monitors(*_a):
        """The capture resized the monitor itself: scale first, then report it."""
        if rq["pending"] is not None or not mon.adopt():
            return
        sc["mtime"] = None
        watch_scale()
        if ready:
            _write_ready(ready, f"{mon.w}x{mon.h}")
        if os.environ.get("STYX_SEAT_SIZE_FILE"):
            refit.write_size(os.environ["STYX_SEAT_SIZE_FILE"], mon.w, mon.h)
        log("resized by the capture", f"{mon.w}x{mon.h}")

    def watch_holder():
        """A reader state change stuck > STUCK_S (Mutter never renegotiated):
        exit so the agent rebuilds the monitor (~0.4 s) instead of every caller
        waiting out its own timeout (was 10 s resize + 10 s SIGTERM)."""
        if not mon.holder.stuck():
            return True
        log(f"size holder stuck > {STUCK_S:.0f} s; exiting so the agent rebuilds the monitor")
        st["rc"], st["wedged"] = 1, True
        loop.quit()
        return False

    def on_term():
        loop.quit()
        return False

    GLib.timeout_add(200, poll)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, on_term)
    loop.run()
    if st["frontend"] is not None:
        st["frontend"].terminate()
        try:
            st["frontend"].wait(timeout=5)
        except subprocess.TimeoutExpired:
            st["frontend"].kill()
    for s in list(sessions.values()):
        if s.clip is not None:
            s.clip.stop()
    mon.stop()
    if ready:
        try:
            os.unlink(ready)
        except OSError:
            pass
    if st.get("wedged"):
        os._exit(st["rc"])      # a thread blocked in pipewiresrc can hang interpreter shutdown
    return st["rc"]


if __name__ == "__main__":
    sys.exit(main(sys.argv))
