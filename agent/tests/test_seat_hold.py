import sys
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import seat_hold  # noqa: E402


class Pipe:
    def __init__(self, desc, log, gate=None):
        self.desc, self.log, self.gate = desc, log, gate

    def set_state(self, s):
        if self.gate is not None:
            self.gate.wait(5)
        self.log.append((self.desc, s))


def make(gate=None, clock=None):
    log, logs = [], []
    h = seat_hold.Holder(lambda d: Pipe(d, log, gate), "PLAYING", "NULL",
                         lambda *a: logs.append(a), **({"clock": clock} if clock else {}))
    return h, log, logs


def test_steps_run_in_order_and_hold_is_idempotent():
    h, log, _ = make()
    h.hold("a")
    h.hold("b")                      # already reading: no second reader
    h.release()
    h.hold("c")
    assert h.wait_idle(2)
    assert log == [("a", "PLAYING"), ("a", "NULL"), ("c", "PLAYING")]
    assert h.pipe.desc == "c"


def test_release_done_runs_after_the_reader_is_gone():
    h, log, _ = make()
    h.hold("a")
    seen = []
    h.release(done=lambda: seen.append(list(log)))
    assert h.wait_idle(2)
    assert seen == [[("a", "PLAYING"), ("a", "NULL")]] and h.pipe is None


def test_a_blocking_state_change_never_blocks_the_caller_and_reads_as_stuck():
    """The 2026-12-05 freeze: pipewiresrc PLAYING blocked the GLib main loop 20 s.
    Now the caller returns at once and stuck() tells the watchdog."""
    now = [0.0]
    gate = threading.Event()
    h, log, _ = make(gate=gate, clock=lambda: now[0])
    h.hold("a")                       # returns although set_state blocks
    assert not h.wait_idle(0.1)
    assert not h.stuck()
    now[0] = seat_hold.STUCK_S + 0.1
    assert h.stuck()
    gate.set()
    assert h.wait_idle(2) and not h.stuck() and log == [("a", "PLAYING")]


def test_a_failing_step_keeps_the_worker_alive():
    log, logs = [], []

    def launch(d):
        if d == "bad":
            raise RuntimeError("no node")
        return Pipe(d, log)
    h = seat_hold.Holder(launch, "PLAYING", "NULL", lambda *a: logs.append(a))
    h.hold("bad")
    h.hold("good")
    assert h.wait_idle(2)
    assert log == [("good", "PLAYING")] and "hold step failed:" in logs[0]
