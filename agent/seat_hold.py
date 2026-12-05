"""The seat monitor's size holder, run off the GLib main loop.

A virtual monitor takes its readers' size, so seat_portal keeps one PipeWire
reader on it (a `pipewiresrc ! fakesink` pipeline) whenever the capture is not
reading. pipewiresrc's state changes can block for as long as Mutter takes to
renegotiate, and Mutter may be waiting on a D-Bus call that this same process
serves: on the main loop that deadlocked the helper for 20 s per refit
(2026-12-05). Here one worker thread owns the pipeline and runs every state
change in order; the main loop only queues them and gets `done` callbacks.
Pure (no GLib/Gst imports) so it tests without the system typelibs."""
import queue
import threading
import time

STUCK_S = 3.0   # a state change this long = wedged: seat_portal exits, the agent rebuilds the monitor


class Holder:
    def __init__(self, launch, playing, null, log, clock=time.monotonic):
        self._launch, self._playing, self._null = launch, playing, null
        self._log, self._clock = log, clock
        self._q = queue.Queue()
        self._busy_since = None
        self._idle = threading.Event()
        self._idle.set()
        self._lock = threading.Lock()
        self._pending = 0
        self.pipe = None            # touched only by the worker
        threading.Thread(target=self._run, name="seat-hold", daemon=True).start()

    def hold(self, desc, done=None):
        """Read the monitor through pipeline `desc` unless already reading."""
        self._put(lambda: self._hold(desc), done)

    def release(self, done=None):
        """Stop reading; `done()` runs (on the worker) once the reader is gone."""
        self._put(self._release, done)

    def stuck(self, limit: float = STUCK_S) -> bool:
        since = self._busy_since
        return since is not None and self._clock() - since > limit

    def wait_idle(self, timeout: float) -> bool:
        """True once every queued step has run (exit path, tests)."""
        return self._idle.wait(timeout)

    def _put(self, fn, done):
        with self._lock:
            self._pending += 1
            self._idle.clear()
        self._q.put((fn, done))

    def _hold(self, desc):
        if self.pipe is None:
            self.pipe = self._launch(desc)
            self.pipe.set_state(self._playing)

    def _release(self):
        p, self.pipe = self.pipe, None
        if p is not None:
            p.set_state(self._null)

    def _run(self):
        while True:
            fn, done = self._q.get()
            self._busy_since = self._clock()
            try:
                fn()
            except Exception as e:          # one bad step must not kill the worker
                self._log("hold step failed:", e)
            self._busy_since = None
            if done is not None:
                try:
                    done()
                except Exception as e:
                    self._log("hold callback failed:", e)
            with self._lock:
                self._pending -= 1
                if not self._pending:
                    self._idle.set()
