"""The seat's virtual monitor: a Mutter RecordVirtual monitor inside the seat's
one RemoteDesktop+ScreenCast session, held at w x h by a size-holding reader
(seat_hold). Split out of seat_portal.py; `bus` and `log` are set by
seat_portal.main() (like seat_systemd)."""
import os

import dbus
import gi

gi.require_version("Gst", "1.0")
from gi.repository import GLib, Gst  # noqa: E402

from seat_hold import STUCK_S, Holder  # noqa: E402
from seat_scale import live_path, read_scale  # noqa: E402

M = "org.gnome.Mutter."
CURSOR_MODE = 2         # Mutter cursor-mode: 0 hidden, 1 embedded, 2 metadata (client draws it: no round-trip lag)
CURSOR_METADATA_BIT = 4  # portal AvailableCursorModes bit for metadata (1 hidden, 2 embedded)

bus = None      # set by seat_portal.main()
log = print     # seat_portal replaces it with its timestamped log


def parse_fps(arg) -> int:
    """Capture frame-rate cap: default 60, clamped to 1..240."""
    try:
        return max(1, min(240, int(arg)))
    except (TypeError, ValueError):
        return 60


def caps(w, h, fps=60) -> str:
    # fps = admin stream_settings.framerate: the capture CEILING; the selkies
    # panel may pick any rate up to it, never above.
    return f"video/x-raw,width={w},height={h},max-framerate={parse_fps(fps)}/1"


def _mutter(name, path, iface):
    return dbus.Interface(bus.get_object(M + name, path), M + iface)


def logical_geometry(params, w, h, scale):
    """A virtual stream's Parameters carry only a mapping-id: add the monitor's
    logical size (pixels over the seat scale) and its origin where missing."""
    out = dict(params)
    out.setdefault("position", (0, 0))
    out.setdefault("size", (round(w / scale), round(h / scale)))
    return out


def _seat_scale() -> float:
    """The scale Mutter runs the seat at (what the helper applied)."""
    path = os.environ.get("STYX_SEAT_SCALE_FILE", "")
    if not path:
        return 1.0
    live = live_path(path)
    return read_scale(live if os.path.exists(live) else path)


class Monitor:
    """Mutter virtual monitor held at w x h by a fakesink consumer.
    ponytail: always-copy costs one copy per painted frame (unmeasurable in the
    spike at 1440p60); drop it if a box's CPU budget ever says otherwise."""
    def __init__(self, w, h, on_closed, fps=60, reading=lambda: False):
        self.fps = fps
        self.reading = reading     # True while a portal capture reads this monitor
        self.w, self.h, self.playing, self.node = w, h, False, 0
        self.connector = None      # Mutter's name for this monitor, a second screen has another
        self.holder = Holder(Gst.parse_launch, Gst.State.PLAYING, Gst.State.NULL, log)
        # The seat's one input session: RemoteDesktop plus the ScreenCast session
        # paired with it, alive as long as the seat. Every portal session borrows
        # it; its streams (this monitor, a second screen) are libei's regions.
        self.rd_path = _mutter("RemoteDesktop", "/org/gnome/Mutter/RemoteDesktop",
                               "RemoteDesktop").CreateSession()
        self.rd = _mutter("RemoteDesktop", self.rd_path, "RemoteDesktop.Session")
        sid = dbus.Interface(bus.get_object(M + "RemoteDesktop", self.rd_path),
                             dbus.PROPERTIES_IFACE).Get(M + "RemoteDesktop.Session", "SessionId")
        path = _mutter("ScreenCast", "/org/gnome/Mutter/ScreenCast",
                       "ScreenCast").CreateSession({"remote-desktop-session-id": sid})
        self.sc = _mutter("ScreenCast", path, "ScreenCast.Session")
        # GNOME's screen-share "Stop" closes these sessions: the monitor is gone,
        # so exit and let the agent restart us (seat_gnome heal path).
        bus.add_signal_receiver(lambda *a: on_closed(), "Closed",
                                M + "RemoteDesktop.Session", path=self.rd_path)
        self.stream_path = self.sc.RecordVirtual(dbus.Dictionary(
            {"cursor-mode": dbus.UInt32(CURSOR_MODE), "is-platform": dbus.Boolean(True)},
            signature="sv"))
        bus.add_signal_receiver(self._added, "PipeWireStreamAdded",
                                M + "ScreenCast.Stream", path=self.stream_path)
        self.rd.Start()

    def params(self):
        """The monitor stream's logical geometry for a Start reply."""
        got = dbus.Interface(bus.get_object(M + "ScreenCast", self.stream_path),
                             dbus.PROPERTIES_IFACE).Get(M + "ScreenCast.Stream", "Parameters")
        return logical_geometry(got, self.w, self.h, _seat_scale())

    def _added(self, node):
        self.node = int(node)
        self.hold()
        self.playing = True
        log("virtual monitor stream", int(node), f"{self.w}x{self.h}")

    def hold(self):
        """Read the monitor at w x h: a virtual monitor takes its readers' size.
        Queued on the holder's worker (seat_hold): never blocks the main loop."""
        self.holder.hold(
            f"pipewiresrc path={self.node} always-copy=true ! "
            f"capsfilter name=cf caps={caps(self.w, self.h, self.fps)} ! "
            "fakesink sync=false")

    def release(self, done=None):
        """Let go while the capture reads the monitor: a second reader renegotiates
        its buffers (dmabuf) and this one cannot follow, which fails both. The
        capture asks for exactly the current size, so the size holds. `done`
        runs on the main loop once the reader is gone."""
        self.holder.release(done and (lambda: GLib.idle_add(_once_false(done))))

    def resize(self, w, h):
        """In-place resize: pipewiresrc negotiates its format only at connect, so
        a fresh consumer on the same node makes Mutter renegotiate
        (notify_params_updated -> meta_virtual_monitor_set_mode) and resize the
        SAME virtual monitor (~100 ms, windows reflow, no monitor removal).
        The agent stops selkies first, so the capture is not reading it."""
        self.w, self.h = w, h
        self.release()
        if self.reading():
            # The agent SIGKILLs selkies, then asks: its capture session is still
            # open for a few ms. Holding now makes two readers (pipewiresrc then
            # blocks); its Close -> give_back() holds at the new size instead.
            log("resize: waiting for the capture to close at", f"{w}x{h}")
            return
        self.hold()
        log("resize: reconnected consumer at", f"{w}x{h}")

    def _current_sizes(self):
        dc = _mutter("DisplayConfig", "/org/gnome/Mutter/DisplayConfig", "DisplayConfig")
        _serial, monitors, _logical, _props = dc.GetCurrentState()
        return {str(spec[0]): (int(mode[1]), int(mode[2])) for spec, modes, _mprops in monitors
                for mode in modes if mode[6].get("is-current")}

    def is_current(self) -> bool:
        sizes = self._current_sizes()
        if self.connector is None and len(sizes) == 1:
            self.connector = next(iter(sizes))      # alone at startup: this one is ours
        return (self.w, self.h) in sizes.values()

    def adopt(self) -> bool:
        """Take the size the capture gave the monitor over its own stream (an engine
        that resizes live), so a later hold keeps it. True when it changed."""
        size = self._current_sizes().get(self.connector)
        if not self.reading() or size in (None, (self.w, self.h)):
            return False
        self.w, self.h = size
        return True

    def stop(self):
        self.holder.release()
        self.holder.wait_idle(STUCK_S)      # a wedged reader is abandoned (daemon thread)
        try:
            self.rd.Stop()
        except dbus.DBusException:
            pass


def _first_only(fn):
    """fn that runs on its first call only (a reply may race its fallback)."""
    fired = []

    def once():
        if not fired:
            fired.append(1)
            fn()
    return once


def _once_false(fn):
    """fn as a GLib callback that runs once and never repeats."""
    def cb():
        fn()
        return False
    return cb
