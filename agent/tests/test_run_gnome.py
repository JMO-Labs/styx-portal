"""run() supervisor wiring for the headless GNOME seat, driven by fakes.

No real subprocesses or gnome-shell: Popen, GnomeSeat, the portal API and the
clock are faked. Every run() is bounded by the fake heartbeat (revokes after a
scripted number of passes) and a runaway guard on the fake clock.
"""
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import styx_agent  # noqa: E402


class FakeProc:
    def __init__(self, h, cmd, **_):
        self.h = h
        self.kind = "selkies" if cmd[0].endswith("selkies") else "gateway"
        self.alive = True
        self.returncode = None
        h.events.append(("popen", self.kind))
        if len(h.events) > 200:
            raise RuntimeError("runaway run() loop")

    def poll(self):
        return None if self.alive else 0

    def terminate(self):
        if self.alive:
            self.h.events.append(("term", self.kind))
        self.alive = False

    def wait(self, timeout=None):
        return 0

    def kill(self):
        self.alive = False


class FakeSeat:
    answers = False                 # shell D-Bus ping (watchdog escalation gate)
    x11_on = False
    fell_back = False               # set by healthy() after STRIKES misses

    def __init__(self, h):
        self.h, self.restarts, self._alive, self.started = h, 0, False, False
        self.size_file = h.tmp / "seat-size"

    def alive(self):
        return self._alive

    def start(self, w, h):
        if self.started:
            self.restarts += 1
        self.started = True
        self._alive = True
        self.h.events.append(("seat_start", w, h))

    def ready(self, timeout=20):
        return True

    def healthy(self):
        return self._alive and self.answers

    def stop(self):
        self._alive = False
        self.h.events.append(("seat_stop",))

    def die(self):
        self._alive = False

    def info(self):
        return {"socket": "wayland-70", "bus": "unix:path=/x", "x11": "on"}


class Harness:
    def __init__(self, tmp_path, monkeypatch, script, *,
                 starving_since=None, settings=None):
        self.events, self.payloads, self.passes = [], [], 0
        self.now, self.seat, self.script = 1_000_000.0, None, script
        self.tmp = tmp_path
        self.cfg = {
            "server": "https://x", "agent_token": "t", "workstation_id": "w",
            "port": 8443, "selkies_user": "u", "selkies_password": "p",
            "mode": "seat", "display": "",
            "stream_settings": settings or {"video_crf": 25, "seat_width": 2560,
                                            "seat_height": 1440},
            "install_dir": str(tmp_path), "ca_pin": "", "server_cert": ""}
        if starving_since is not None:
            (tmp_path / "gw_state.json").write_text(json.dumps({
                "active_connections": 1, "stream_starving": True,
                "starving_since": self.now + starving_since}))
        sg = styx_agent.seat_gnome
        def wait(path, timeout, poll=0.25, stop=None):
            end = self.now + timeout
            while self.now < end and not (stop and stop()):
                self.sleep(min(1.0, end - self.now))
        monkeypatch.setattr(styx_agent.refit, "wait_for_request", wait)
        monkeypatch.setattr(sg, "gnome_available", lambda: (True, ""))

        def make_seat(*_a):
            self.seat = FakeSeat(self)
            return self.seat
        monkeypatch.setattr(sg, "GnomeSeat", make_seat)
        monkeypatch.setattr(styx_agent.subprocess, "Popen",
                            lambda cmd, **k: FakeProc(self, cmd, **k))
        monkeypatch.setattr(styx_agent.signal, "signal", lambda *a: None)
        monkeypatch.setattr(styx_agent.time, "time", lambda: self.now)
        monkeypatch.setattr(styx_agent.time, "monotonic", lambda: self.now)
        monkeypatch.setattr(styx_agent.time, "sleep", self.sleep)
        eng = styx_agent.engine
        monkeypatch.setattr(eng, "ensure_seat_sink", lambda: "styx-seat.monitor")
        monkeypatch.setattr(eng, "pick_dri_node", lambda: "")
        monkeypatch.setattr(eng, "build_selkies_cmd", lambda cfg, port, seat=None:
                            ([str(tmp_path / "venv/bin/selkies")], {}))
        monkeypatch.setattr(styx_agent.seat_scopes, "protect_agent", lambda: None)
        monkeypatch.setattr(styx_agent.seat_scopes, "sweep", lambda: None)
        # Never the live install: run() writes selkies-port / refit-request there.
        monkeypatch.setattr(styx_agent, "INSTALL_DIR", tmp_path)
        monkeypatch.setattr(styx_agent, "LOG_DIR", tmp_path / "logs")
        monkeypatch.setattr(styx_agent, "CONFIG_PATH", tmp_path / "config.json")
        monkeypatch.setattr(styx_agent, "STATE_PATH", tmp_path / "state.json")
        monkeypatch.setattr(styx_agent, "api", self.api)

    def sleep(self, s):
        self.now += s
        if self.now > 1_000_000.0 + 3600:
            raise RuntimeError("runaway run() loop")

    def api(self, cfg, path, payload=None):
        self.passes += 1
        self.payloads.append(payload)
        if self.passes > 50:
            raise RuntimeError("runaway run() loop")
        ss = self.script(self, self.passes)
        if ss == "revoke":
            self.events.append(("revoke",))   # shutdown teardown follows
            return {"state": "revoked", "stream_settings": cfg["stream_settings"]}
        return {"state": "active",
                "stream_settings": ss if ss is not None else cfg["stream_settings"]}

    def run(self):
        return styx_agent.run(self.cfg)

    def live(self):
        """Events before shutdown teardown."""
        ev = self.events
        return ev[:ev.index(("revoke",))] if ("revoke",) in ev else ev

    def count(self, *ev):
        return sum(1 for e in self.live() if e[:len(ev)] == ev)


def _revoke_at(n):
    return lambda h, i: "revoke" if i >= n else None


def test_watchdog_restarts_selkies_then_escalates(tmp_path, monkeypatch):
    h = Harness(tmp_path, monkeypatch, _revoke_at(4), starving_since=0)
    assert h.run() == 0
    # First restart touches only selkies: no seat stop/start in between.
    i = h.events.index(("term", "selkies"))
    nxt = h.events.index(("popen", "selkies"), i)
    assert all(e[0] not in ("seat_stop", "seat_start") for e in h.events[i:nxt])
    # Grace period: starving stays >= 15s across passes with no elapsed time,
    # yet exactly 3 restarts happen (one per 30s heartbeat), escalating once.
    assert h.count("term", "selkies") == 3
    assert h.count("seat_stop") == 1                 # escalation (pre-shutdown)
    assert h.count("seat_start") == 2                # boot + post-escalation
    assert h.payloads[-1]["health"]["degraded"] is True
    assert h.payloads[-1]["health"]["seat_restarts"] == 1


def test_watchdog_keeps_seat_that_still_answers(tmp_path, monkeypatch):
    """Starvation from a client handoff must not restart GNOME and its apps."""
    monkeypatch.setattr(FakeSeat, "answers", True)
    h = Harness(tmp_path, monkeypatch, _revoke_at(4), starving_since=0)
    assert h.run() == 0
    assert h.count("term", "selkies") == 3
    assert h.count("seat_stop") == 0                 # seat never restarted
    assert h.count("seat_start") == 1                # boot only


def test_dead_gnome_shell_restarts_seat_then_selkies(tmp_path, monkeypatch):
    def script(h, i):
        if i == 1:
            h.seat.die()
        return "revoke" if i >= 2 else None
    h = Harness(tmp_path, monkeypatch, script)
    assert h.run() == 0
    i = h.events.index(("term", "selkies"))
    assert h.events[i + 1][0] == "seat_start"
    assert h.events[i + 2] == ("popen", "selkies")


def test_settings_push_restarts_seat_only_on_geometry(tmp_path, monkeypatch):
    def script(h, i):
        ss = h.cfg["stream_settings"]
        if i == 1:
            return {**ss, "video_crf": 30}
        if i == 2:
            assert h.count("seat_stop") == 0
            # active + warm standby selkies restart on a settings change
            assert h.count("term", "selkies") == 2 and h.count("term", "gateway") == 1
            return {**ss, "seat_width": 1920}
        return "revoke"
    h = Harness(tmp_path, monkeypatch, script)
    assert h.run() == 0
    assert ("seat_start", 1920, 1440) in h.events
    assert h.count("seat_start") == 2


def test_seat_shell_flip_exits_for_restart(tmp_path, monkeypatch):
    def script(h, i):
        if i == 1:
            return {**h.cfg["stream_settings"], "seat_shell": "labwc"}
        pytest.fail("run() kept going after seat_shell changed")
    h = Harness(tmp_path, monkeypatch, script)
    assert h.run() != 0
    assert h.count("seat_stop") >= 1
    assert h.count("term", "selkies") == 2 and h.count("term", "gateway") == 1   # active + standby


def test_hung_shell_with_x11_on_is_stopped_and_restarted(tmp_path, monkeypatch):
    monkeypatch.setattr(FakeSeat, "x11_on", True)
    monkeypatch.setattr(FakeSeat, "fell_back", True)
    h = Harness(tmp_path, monkeypatch, lambda h, i: "revoke" if i >= 2 else None)
    assert h.run() == 0
    assert h.count("seat_stop") >= 1
    assert h.count("seat_start") >= 2


def test_slow_probe_without_fallback_keeps_seat(tmp_path, monkeypatch):
    monkeypatch.setattr(FakeSeat, "x11_on", True)    # unhealthy once, not yet a deadlock
    h = Harness(tmp_path, monkeypatch, lambda h, i: "revoke" if i >= 2 else None)
    assert h.run() == 0
    assert h.count("seat_start") == 1


def test_deferred_engine_flip_never_reaches_selkies_while_viewed(tmp_path, monkeypatch):
    """I2: an engine push with a viewer connected is deferred; crash restarts,
    the standby and a refit promotion must stay on the gateway's engine until
    the last viewer leaves, then everything moves together."""
    monkeypatch.setattr(styx_agent.engine_rs, "rs_binary", lambda i: Path("/x"))
    gw = tmp_path / "gw_state.json"
    gw.write_text(json.dumps({"active_connections": 1}))
    procs = []

    def script(h, i):
        ss = h.cfg["stream_settings"]
        if i == 1:
            return {**ss, "engine": "py"}
        if i == 2:
            for p in procs:                      # active + standby crash
                if p.kind == "selkies":
                    p.alive = False
        if i == 4:
            gw.write_text(json.dumps({"active_connections": 0}))
        return "revoke" if i >= 6 else None
    h = Harness(tmp_path, monkeypatch, script,
                settings={"engine": "rs", "seat_width": 2560, "seat_height": 1440})
    real_popen = styx_agent.subprocess.Popen
    monkeypatch.setattr(styx_agent.subprocess, "Popen",
                        lambda cmd, **k: procs.append(real_popen(cmd, **k)) or procs[-1])
    monkeypatch.setattr(styx_agent.engine, "build_selkies_cmd", lambda cfg, port, seat=None: (
        h.events.append(("build", cfg["stream_settings"]["engine"]))
        or ([str(tmp_path / "venv/bin/selkies")], {})))
    real_gw = styx_agent.build_gateway_cmd
    monkeypatch.setattr(styx_agent, "build_gateway_cmd", lambda cfg, *a: (
        lambda out: h.events.append(("gw", out[1]["STYX_GW_ENGINE"])) or out)(
            real_gw(cfg, *a)))
    refits = iter([None, None, (1920, 1080)])
    monkeypatch.setattr(styx_agent.refit, "wait_for_request",
                        lambda path, timeout, **k: h.sleep(timeout) or next(refits, None))
    monkeypatch.setattr(FakeSeat, "resize_live", lambda self, w, hh: True, raising=False)
    assert h.run() == 0
    ev = [e for e in h.live() if e[0] in ("build", "gw")]
    flip = ev.index(("build", "py"))
    assert ev[:flip] and set(ev[:flip]) == {("build", "rs"), ("gw", "rs")}
    assert ev[:flip].count(("build", "rs")) >= 4     # boot pair + crash restarts
    assert ("gw", "py") in ev[flip:] and ("gw", "rs") not in ev[flip:]
    assert ("build", "rs") not in ev[flip:]
    assert h.payloads[-1]["health"]["engine"] == "pixelflux"


def test_launch_failure_is_logged_and_port_not_published(tmp_path, monkeypatch, capsys):
    def boom(cfg, port, seat=None):
        raise ModuleNotFoundError("No module named 'Xlib'")
    h = Harness(tmp_path, monkeypatch, lambda h, i: "revoke" if i >= 2 else None)
    monkeypatch.setattr(styx_agent.engine, "build_selkies_cmd", boom)
    assert h.run() == 0
    out = capsys.readouterr().out
    assert "selkies not started: engine setup failed" in out
    assert "Traceback" in out
    assert "selkies started" not in out
    assert not (tmp_path / "selkies-port").exists()
    assert "engine setup failed" in str(h.payloads[0]["last_error"])


@pytest.mark.parametrize("how", ["dropped", "crashed"])
def test_a_lost_gateway_is_back_without_waiting_for_the_next_heartbeat(tmp_path, monkeypatch, how):
    """Dropping viewers used to leave the seat unreachable for a whole heartbeat interval."""
    back = []

    def script(h, n):
        if n == 1:
            h.lost_at = h.now
            if how == "dropped":
                styx_agent.drop_clients(h.procs)
            else:
                h.procs["gateway"].alive = False
        if n == 2:
            back.append((h.now - h.lost_at, h.count("popen", "gateway")))
            return "revoke"
        return None
    h = Harness(tmp_path, monkeypatch, script)
    real = styx_agent.sync_stream_mode

    def spy(path, procs, last):
        h.procs = procs
        return real(path, procs, last)
    monkeypatch.setattr(styx_agent, "sync_stream_mode", spy)
    assert h.run() == 0
    assert back == [(0.0 if how == "dropped" else 2.0, 2)]


@pytest.mark.parametrize("ran", [True, False])
def test_a_lost_engine_is_replaced_by_the_standby_at_once_unless_it_died_young(
        tmp_path, monkeypatch, ran):
    back = []

    def script(h, n):
        if n == (4 if ran else 1):          # 30 s a pass
            h.lost_at, h.standby = h.now, h.procs["standby"]
            h.procs["selkies"].alive = False
        if n == (5 if ran else 2):
            back.append((h.now - h.lost_at, h.procs["selkies"] is h.standby,
                         (tmp_path / "selkies-port").read_text() == str(h.standby.styx_port),
                         h.procs["standby"].poll() is None))
            return "revoke"
        return None
    h = Harness(tmp_path, monkeypatch, script)
    real = styx_agent.sync_stream_mode

    def spy(path, procs, last):
        h.procs = procs
        return real(path, procs, last)
    monkeypatch.setattr(styx_agent, "sync_stream_mode", spy)
    assert h.run() == 0
    assert back == [(0.0 if ran else 2.0, True, True, True)]
