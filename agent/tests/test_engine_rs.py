import json
import stat
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import engine  # noqa: E402
import engine_rs  # noqa: E402
import seat_gnome  # noqa: E402
from tests.test_engine import _cfg  # noqa: E402

SEAT = {"socket": "wayland-70", "bus": "unix:path=/tmp/bus", "x11": "on",
        "runtime": "/run/user/1000"}


def _fake_binary(install: Path, version="selkies 2.3.0") -> Path:
    b = install / "engines/selkies-2.3.0/bin/selkies"
    b.parent.mkdir(parents=True)
    b.write_text(f"#!/bin/sh\necho '{version}'\n")
    b.chmod(b.stat().st_mode | stat.S_IXUSR)
    return b


def _setup(tmp_path, monkeypatch, binary=True, **kw):
    cfg = _cfg(tmp_path, **kw)
    install = Path(cfg["install_dir"])
    if binary:
        _fake_binary(install)
    engine_rs._CACHE.clear()
    (tmp_path / "run").mkdir(exist_ok=True)       # never the real /run/user/UID
    monkeypatch.setenv("XDG_RUNTIME_DIR", str(tmp_path / "run"))
    monkeypatch.setattr(engine, "pick_dri_node", lambda: "/dev/dri/renderD128")
    monkeypatch.setattr(engine, "hw_encoders", lambda n: ("h264enc",))
    monkeypatch.setattr(engine, "resolve_monitor_source", lambda: "x.monitor")
    monkeypatch.setattr(engine, "query_display_geometry", lambda d, x: (1920, 1080))
    monkeypatch.setattr(engine_rs.stream_override, "STREAM_OVERRIDE", tmp_path / "none.json")
    monkeypatch.setattr(seat_gnome, "seat_xwayland",
                        lambda sock, proc=Path("/proc"), runtime=None: (":0", "/run/xauth"))
    return cfg, install


def test_rs_argv_swaps_python_launcher(tmp_path, monkeypatch):
    cfg, install = _setup(tmp_path, monkeypatch, mode="seat", display="")
    py_cmd, _ = engine.build_selkies_cmd(
        {**cfg, "stream_settings": {"engine": "py"}}, 18444, SEAT)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444, SEAT)
    binary = str(install / "engines/selkies-2.3.0/bin/selkies")
    assert cmd[0] == binary and not any(a.endswith("engine.py") for a in cmd)
    keep = {a for a in py_cmd[2:] if not a.startswith(("--encoder", "--wayland-host"))}
    assert keep <= set(cmd[1:])      # same flags, launcher swapped


def test_rs_adds_fixed_flags(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert cmd.count("--enable-sharing=false") == 1
    assert cmd.count("--raw-pointer-motion=false") == 1


def test_a_viewer_can_only_watch(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert "--enable-shared=true|locked" in cmd and "--enable-collab=false|locked" in cmd
    assert all(f"--enable-player{n}=false|locked" in cmd for n in (2, 3, 4))


def test_rs_web_root_when_carrier_present(tmp_path, monkeypatch):
    cfg, install = _setup(tmp_path, monkeypatch)
    web = install / "engines/selkies-web-2.3.0-styx1"
    web.mkdir(parents=True)
    (web / "index.html").write_text("<html>")
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert f"--web-root={web}" in cmd


def test_our_builds_own_client_goes_before_the_carrier(tmp_path, monkeypatch):
    _, install = _setup(tmp_path, monkeypatch)
    for d in (engine_rs.WEB, engine_rs.OWN_WEB):
        (install / d).mkdir(parents=True)
        (install / d / "index.html").write_text("<html>")
        assert engine_rs.web_root(install) == install / d


def test_rs_web_root_absent(tmp_path, monkeypatch):
    cfg, install = _setup(tmp_path, monkeypatch)
    (install / "engines/selkies-web-2.3.0-styx1").mkdir(parents=True)  # no index.html
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert not any(a.startswith("--web-root") for a in cmd)


def test_rs_seat_env_display(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    cmd, env = engine.build_selkies_cmd(cfg, 18444, SEAT)
    assert env["DISPLAY"] == ":0" and env["XAUTHORITY"] == "/run/xauth"
    assert not any(a.startswith("--app-wayland-display") for a in cmd)
    assert f"--wayland-host-display={tmp_path}/run/wayland-70" in cmd


def test_rs_labwc_keeps_compositor_flags(tmp_path, monkeypatch):
    cfg, install = _setup(tmp_path, monkeypatch, mode="seat", display="")
    cmd, env = engine.build_selkies_cmd(cfg, 18444)
    assert cmd[0] == str(install / "engines/selkies-2.3.0/bin/selkies")
    assert "--wayland=true" in cmd and "--wayland-socket-index=1" in cmd
    assert "DISPLAY" not in env


def test_rs_mirror_keeps_display_env(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    monkeypatch.setattr(engine, "_find_xauthority", lambda c: "/home/x/.Xauthority")
    cmd, env = engine.build_selkies_cmd(cfg, 18444)
    assert env["DISPLAY"] == ":1" and env["XAUTHORITY"] == "/home/x/.Xauthority"
    assert "--manual-width=1920" in cmd


def test_rs_missing_binary_returns_none(tmp_path, monkeypatch):
    _, install = _setup(tmp_path, monkeypatch, binary=False)
    assert engine_rs.rs_binary(install) is None
    assert engine_rs.rs_cmd(["x"], {}, install, None) is None


def test_rs_wrong_version_is_unavailable(tmp_path, monkeypatch):
    _, install = _setup(tmp_path, monkeypatch, binary=False)
    _fake_binary(install, "selkies 2.2.9")
    assert engine_rs.rs_binary(install) is None


def test_rs_version_check_has_timeout_and_survives_hang(tmp_path, monkeypatch):
    _, install = _setup(tmp_path, monkeypatch)
    seen = {}

    def boom(*a, **k):
        seen.update(k)
        raise engine_rs.subprocess.TimeoutExpired("selkies", 5)
    monkeypatch.setattr(engine_rs.subprocess, "run", boom)
    assert engine_rs.rs_binary(install) is None
    assert seen["timeout"] == 5


def test_rs_binary_cached_per_mtime(tmp_path, monkeypatch):
    _, install = _setup(tmp_path, monkeypatch)
    calls = []
    real = engine_rs.subprocess.run
    monkeypatch.setattr(engine_rs.subprocess, "run",
                        lambda *a, **k: calls.append(1) or real(*a, **k))
    assert engine_rs.rs_binary(install) and engine_rs.rs_binary(install)
    assert len(calls) == 1


def test_fallback_logs_reason(tmp_path, monkeypatch, capsys):
    cfg, _ = _setup(tmp_path, monkeypatch, binary=False)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert cmd[0].endswith("venv/bin/selkies")
    out = capsys.readouterr().out
    assert "rs engine unavailable (" in out and "); running selkies 2.2.1" in out


def test_encoder_list_deduplicated(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    enc = next(a for a in cmd if a.startswith("--encoder="))
    assert enc.split("=")[1].split(",").count("h264enc") == 1


def test_rs_applies_stream_override(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    ov = tmp_path / "ov.json"
    ov.write_text(json.dumps({"args": ["--video-bitrate=5000"]}))
    monkeypatch.setattr(engine_rs.stream_override, "STREAM_OVERRIDE", ov)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert cmd[-1] == "--video-bitrate=5000"


def test_engine_py_unchanged(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    cfg["stream_settings"]["engine"] = "py"
    cmd, env = engine.build_selkies_cmd(cfg, 18444)
    assert cmd[0].endswith("venv/bin/selkies")
    assert "--enable-sharing=false" not in cmd
    assert env.get("DISPLAY") == ":1"


def test_rs_seat_passes_runtime_dir(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    seen = []
    monkeypatch.setattr(seat_gnome, "seat_xwayland",
                        lambda sock, proc=Path("/proc"), runtime=None:
                        seen.append(runtime) or (":0", "/a"))
    engine.build_selkies_cmd(cfg, 18444, SEAT)
    assert seen == ["/run/user/1000"]


def test_rs_polls_for_xwayland_when_x11_on(tmp_path, monkeypatch, capsys):
    _, install = _setup(tmp_path, monkeypatch)
    calls, sleeps = [], []

    def fake(sock, proc=Path("/proc"), runtime=None):
        calls.append(1)
        return (":1", "/x") if len(calls) == 3 else None
    monkeypatch.setattr(seat_gnome, "seat_xwayland", fake)
    _, env = engine_rs.rs_cmd(["v/python", "e.py"], {"XDG_RUNTIME_DIR": str(tmp_path / "run")}, install, SEAT, sleep=sleeps.append)
    assert env["DISPLAY"] == ":1" and len(sleeps) == 2
    # never appears: gives up after ~2 s and logs
    monkeypatch.setattr(seat_gnome, "seat_xwayland", lambda *a, **k: None)
    _, env = engine_rs.rs_cmd(["v/python", "e.py"], {"XDG_RUNTIME_DIR": str(tmp_path / "run")}, install, SEAT, sleep=lambda s: None)
    assert "DISPLAY" not in env
    assert "clipboard sync off" in capsys.readouterr().out


def test_rs_x11_off_does_not_scan_or_wait(tmp_path, monkeypatch, capsys):
    _, install = _setup(tmp_path, monkeypatch)
    monkeypatch.setattr(seat_gnome, "seat_xwayland",
                        lambda *a, **k: (_ for _ in ()).throw(AssertionError("scanned")))
    for mode in ("off", "fallback"):
        _, env = engine_rs.rs_cmd(["v/python", "e.py"], {"XDG_RUNTIME_DIR": str(tmp_path / "run")}, install,
                                  {**SEAT, "x11": mode}, sleep=lambda s: 1 / 0)
        assert "DISPLAY" not in env
    assert "clipboard" not in capsys.readouterr().out


# --- C1: selkies 2.3 adopts the single other live wayland-* socket in
# XDG_RUNTIME_DIR as the app compositor (handler.rs detect_app_compositor_in).

def _shared_runtime(tmp_path, monkeypatch):
    rt = tmp_path / "run"
    (rt / "pulse").mkdir(parents=True, exist_ok=True)
    for n in ("bus", "pipewire-0", "wayland-0", "wayland-70", "wayland-0.lock"):
        (rt / n).write_text("")
    monkeypatch.setenv("XDG_RUNTIME_DIR", str(rt))
    return rt


def test_rs_gnome_seat_gets_private_runtime_without_foreign_sockets(tmp_path, monkeypatch):
    rt = _shared_runtime(tmp_path, monkeypatch)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    cmd, env = engine.build_selkies_cmd(cfg, 18444, {**SEAT, "runtime": str(rt)})
    priv = Path(env["XDG_RUNTIME_DIR"])
    assert priv.parent == rt / "styx-rs" and stat.S_IMODE(priv.stat().st_mode) == 0o700
    names = sorted(p.name for p in priv.iterdir())
    assert names == ["bus", "pipewire-0"]      # no wayland-*; no pulse (libpulse O_NOFOLLOW)
    assert all((priv / n).resolve() == rt / n for n in names)
    assert f"--wayland-host-display={rt}/wayland-70" in cmd   # absolute: outside priv
    assert not any(a.startswith("--app-wayland-display") for a in cmd)   # keeps X11 route
    assert env["DISPLAY"] == ":0"


def test_rs_gnome_seat_private_runtime_per_process(tmp_path, monkeypatch):
    rt = _shared_runtime(tmp_path, monkeypatch)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    _, a = engine.build_selkies_cmd(cfg, 18444, SEAT)
    _, b = engine.build_selkies_cmd(cfg, 18445, SEAT)   # standby: own compositor socket
    assert a["XDG_RUNTIME_DIR"] != b["XDG_RUNTIME_DIR"]
    assert rt.joinpath("styx-rs").is_dir()


def test_rs_labwc_pins_app_compositor_to_capture_socket(tmp_path, monkeypatch):
    rt = _shared_runtime(tmp_path, monkeypatch)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="", seat_socket_index=3)
    cmd, env = engine.build_selkies_cmd(cfg, 18444)
    assert "--wayland-socket-index=3" in cmd
    assert cmd.count("--app-wayland-display=wayland-3") == 1
    assert env["XDG_RUNTIME_DIR"] == str(rt)      # labwc + host apps share it


def test_rs_mirror_has_no_wayland_app_compositor(tmp_path, monkeypatch):
    rt = _shared_runtime(tmp_path, monkeypatch)
    monkeypatch.setenv("WAYLAND_DISPLAY", "wayland-0")
    cfg, _ = _setup(tmp_path, monkeypatch)
    cmd, env = engine.build_selkies_cmd(cfg, 18444)
    assert not any(a.startswith(("--app-wayland-display", "--wayland")) for a in cmd)
    assert "WAYLAND_DISPLAY" not in env and env["XDG_RUNTIME_DIR"] == str(rt)


def test_private_runtime_prunes_only_dead_old_dirs(tmp_path):
    import os
    import socket
    base = tmp_path / "styx-rs"
    dead, live, young = base / "dead", base / "live", base / "young"
    for d in (dead, live, young):
        d.mkdir(parents=True)
    s = socket.socket(socket.AF_UNIX)
    s.bind(str(dead / "wayland-1"))
    s.close()                                     # stale socket file: refuses
    srv = socket.socket(socket.AF_UNIX)
    srv.bind(str(live / "wayland-1"))
    srv.listen(1)
    for d in (dead, live):
        os.utime(d, (1, 1))
    try:
        engine_rs.prune_runtimes(base)
    finally:
        srv.close()
    assert not dead.exists() and live.exists() and young.exists()


def test_rs_gnome_seat_reaches_pulse_by_server_path(tmp_path, monkeypatch):
    rt = _shared_runtime(tmp_path, monkeypatch)
    monkeypatch.delenv("PULSE_SERVER", raising=False)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    _, env = engine.build_selkies_cmd(cfg, 18444, SEAT)
    assert env["PULSE_SERVER"] == f"unix:{rt}/pulse/native"
    monkeypatch.setenv("PULSE_SERVER", "tcp:10.0.0.5")       # operator's own wins
    _, env = engine.build_selkies_cmd(cfg, 18445, SEAT)
    assert env["PULSE_SERVER"] == "tcp:10.0.0.5"


def test_microphone_only_on_a_seat_whose_engine_keeps_the_local_sound(tmp_path, monkeypatch):
    _shared_runtime(tmp_path, monkeypatch)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    install = Path(cfg["install_dir"])
    locked, viewers = "--microphone-enabled=false|locked", "--microphone-enabled=false"
    assert not engine_rs.takes_microphone(cfg, install)
    assert locked in engine.build_selkies_cmd(cfg, 18444, SEAT)[0]
    b = install / engine_rs.BIN
    b.write_text(b.read_text() + f"# {engine_rs.KEEPS_CARD}\n")
    engine_rs._CACHE.clear()
    cmd = engine.build_selkies_cmd(cfg, 18444, SEAT)[0]
    assert viewers in cmd and locked not in cmd
    assert locked in engine.build_selkies_cmd(cfg, 18444, None)[0]


def test_uinput_opens_only_for_an_engine_that_keeps_the_keyboard_off_it(tmp_path, monkeypatch):
    _shared_runtime(tmp_path, monkeypatch)
    cfg, _ = _setup(tmp_path, monkeypatch, mode="seat", display="")
    dev = tmp_path / "uinput"
    monkeypatch.setattr(engine_rs, "UINPUT", str(dev))

    def pads():
        cmd = engine.build_selkies_cmd(cfg, 18444, SEAT)[0]
        return [a.split("=")[1] for a in cmd if a.startswith("--gamepad-enabled")]
    assert pads() == ["false|locked"]           # no rule
    dev.touch(0o600)
    assert pads() == ["false|locked"] and dev.stat().st_mode & 0o777 == 0
    b = Path(cfg["install_dir"]) / engine_rs.BIN
    b.write_text(b.read_text() + f"# {engine_rs.KERNEL_INPUT}\n")
    engine_rs._CACHE.clear()
    assert pads() == ["true"] and dev.stat().st_mode & 0o777 == 0o600
    cfg["stream_settings"] = {"engine": "py"}
    assert pads() == ["false|locked"] and dev.stat().st_mode & 0o777 == 0


def test_live_probe_has_timeout(monkeypatch):
    seen = []

    class S:
        def __init__(self, *a): pass
        def settimeout(self, t): seen.append(t)
        def connect(self, p): raise OSError
        def close(self): pass
    monkeypatch.setattr(engine_rs.socket, "socket", S)
    assert engine_rs._live(Path("/x")) is False and seen and seen[0] <= 1


def test_live_resize_only_with_an_engine_that_sizes_the_monitor(tmp_path, monkeypatch):
    cfg = _setup(tmp_path, monkeypatch)
    cfg = cfg[0] if isinstance(cfg, tuple) else cfg
    install = Path(cfg["install_dir"])
    assert not engine_rs.resizes_live(cfg, install)
    b = install / engine_rs.BIN
    b.write_text(b.read_text() + f"# {engine_rs.SIZE_MONITOR}\n")
    engine_rs._CACHE.clear()
    assert engine_rs.resizes_live(cfg, install)
    cfg["stream_settings"] = {"engine": "py"}
    assert not engine_rs.resizes_live(cfg, install)
    assert not engine_rs.resizes_live({}, tmp_path / "nowhere")
