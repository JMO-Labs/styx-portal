"""Whether a connected viewer waits for video that does not come.

The supervisor restarts the engine on `starving` (styx_agent, FRAME_START_TIMEOUT_S), which cuts
the stream, so it must be true only of a wedged one. A still screen sends no frames, and neither
does a tab that asked for none."""
import time

# How long a session that already streamed may go frameless, with the user still driving it,
# before the stream may be wedged. Covers the wlroots swapchain exhaustion (screencopy holds every
# output buffer, the compositor renders nothing, the engine still reports "capture started") and
# any other mid-session stall. Must clear a normal input->frame round trip on a loaded host.
STALL_REARM_S = 2.0
# A click or a key that changes nothing on screen looks the same, so the engine is then asked for
# a key frame, which a still screen answers and a wedged stream does not. Not at once: most input
# draws its own frame, and a key frame for each would cost the picture. Well under the restart.
PROBE_AFTER_S = 3.0
PROBE = "REQUEST_KEYFRAME"


class Liveness:
    def __init__(self):
        self.got_frame = False
        self.since = 0.0            # when the viewer began to wait
        self.last_frame = 0.0
        self.sockets = set()
        self.stopped = set()        # sockets whose page asked for no video (a hidden tab)

    @property
    def starving(self) -> bool:
        return bool(self.sockets - self.stopped) and not self.got_frame

    def _wait(self) -> None:
        self.got_frame = False
        self.since = time.time()

    def opened(self, sock) -> None:
        if not self.sockets:        # first viewer: arm the stream-start watchdog
            self._wait()
            self.last_frame = self.since
        self.sockets.add(sock)

    def closed(self, sock) -> None:
        self.sockets.discard(sock)
        self.stopped.discard(sock)

    def frame(self) -> bool:
        """A video frame passed; whether it ended a wait."""
        self.last_frame = time.time()
        ended, self.got_frame = not self.got_frame, True
        return ended

    def message(self, sock, data) -> bool:
        """The page starts or stops its video; whether that changed anything."""
        if data == "STOP_VIDEO" and sock not in self.stopped:
            self.stopped.add(sock)
            return True
        if data == "START_VIDEO" and sock in self.stopped:
            self.stopped.discard(sock)
            self._wait()
            return True
        return False

    def input(self, sock) -> bool:
        """Input that should draw something arrived; whether the viewer now waits for it."""
        if (sock in self.stopped or not self.got_frame
                or time.time() - self.last_frame <= STALL_REARM_S):
            return False
        self._wait()
        return True
