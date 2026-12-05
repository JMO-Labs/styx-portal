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
    monkeypatch.setattr(engine, "pick_dri_node", lambda: "/dev/dri/renderD128")
    monkeypatch.setattr(engine, "hw_encoders", lambda n: ("h264enc",))
    monkeypatch.setattr(engine, "resolve_monitor_source", lambda: "x.monitor")
    monkeypatch.setattr(engine, "query_display_geometry", lambda d, x: (1920, 1080))
    monkeypatch.setattr(engine, "STREAM_OVERRIDE", tmp_path / "none.json")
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
    keep = {a for a in py_cmd[2:] if not a.startswith("--encoder")}
    assert keep <= set(cmd[1:])      # same flags, launcher swapped


def test_rs_adds_fixed_flags(tmp_path, monkeypatch):
    cfg, _ = _setup(tmp_path, monkeypatch)
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert cmd.count("--enable-sharing=false") == 1
    assert cmd.count("--raw-pointer-motion=false") == 1


def test_rs_web_root_when_carrier_present(tmp_path, monkeypatch):
    cfg, install = _setup(tmp_path, monkeypatch)
    web = install / "engines/selkies-web-2.3.0-styx1"
    web.mkdir(parents=True)
    (web / "index.html").write_text("<html>")
    cmd, _ = engine.build_selkies_cmd(cfg, 18444)
    assert f"--web-root={web}" in cmd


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
    assert "--wayland-host-display=wayland-70" in cmd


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
    monkeypatch.setattr(engine, "STREAM_OVERRIDE", ov)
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
    _, env = engine_rs.rs_cmd(["v/python", "e.py"], {}, install, SEAT, sleep=sleeps.append)
    assert env["DISPLAY"] == ":1" and len(sleeps) == 2
    # never appears: gives up after ~2 s and logs
    monkeypatch.setattr(seat_gnome, "seat_xwayland", lambda *a, **k: None)
    _, env = engine_rs.rs_cmd(["v/python", "e.py"], {}, install, SEAT, sleep=lambda s: None)
    assert "DISPLAY" not in env
    assert "clipboard sync off" in capsys.readouterr().out


def test_rs_x11_off_does_not_scan_or_wait(tmp_path, monkeypatch, capsys):
    _, install = _setup(tmp_path, monkeypatch)
    monkeypatch.setattr(seat_gnome, "seat_xwayland",
                        lambda *a, **k: (_ for _ in ()).throw(AssertionError("scanned")))
    for mode in ("off", "fallback"):
        _, env = engine_rs.rs_cmd(["v/python", "e.py"], {}, install,
                                  {**SEAT, "x11": mode}, sleep=lambda s: 1 / 0)
        assert "DISPLAY" not in env
    assert "clipboard" not in capsys.readouterr().out
