import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ab  # noqa: E402


def test_foreign_client_detected():
    lines = [
        "2026-10-30 16:24:32 gateway: ws open vid=1 role=controller from=127.0.0.1 (n=1)",
        "2026-10-30 16:24:39 gateway: ws open vid=2 role=controller from=12.202.23.216 (n=2)",
    ]
    assert ab.foreign_client(lines) == "12.202.23.216"
    assert ab.foreign_client(lines[:1]) is None
    assert ab.foreign_client(["gateway: ws close vid=2 code=1006 from=12.0.0.1"]) is None


def test_av1_16_variant():
    assert ab.VARIANTS["av1-16"][0].startswith("--encoder=av1enc,h265enc,h264enc")


def test_watchdog_restart_detected():
    lines = ["Oct 30 16:36:11 host python[1]: watchdog: viewer frameless 15s — restarting selkies",
             "Oct 30 16:37:19 host python[1]: refit: rebuilding seat monitor at 2560x1440"]
    assert ab.watchdog_restarts(lines) == 1
    assert ab.watchdog_restarts(lines[1:]) == 0


def test_soak_crash_count():
    import soak
    lines = ["Oct 30 python[1]: selkies exited rc=0; restart in 2s",
             "Oct 30 python[1]: selkies exited rc=-6; restart in 2s",
             "Oct 30 python[1]: selkies exited rc=1; restart in 2s"]
    assert soak.crashes(lines) == 2


def test_recovery_run_needs_steady_motion():
    assert ab.motion_ok("drop10", {"frames": 2000, "marks": [["page", 1], ["end", 91]]})
    assert not ab.motion_ok("drop10", {"frames": 193, "marks": [["page", 1], ["end", 91]]})
    assert ab.motion_ok("hotel", {"frames": 0})            # only outage runs need motion


def test_settings_lines_both_engines():
    """Real 'Stream settings' lines: 2.2.1 (py) and 2.3.0 (rs, harness timestamp prefix), GAME-01 2026-12-05."""
    py = "11:21:48 [Wayland] Stream settings active -> Res: 2556x1290 | FPS: 60.0 | Stripes: 1 | Mode: AV1 (NVENC) | CBR 30000 | PaintOver CRF: 12"
    rs = "11:55:29 [Wayland] Stream settings active -> Res: 2556x1290 | FPS: 60.0 | Stripes: 1 | Mode: H264 (NVENC) | CBR 4000 | PaintOver CRF: 12"
    assert ab.SETTINGS.search(py).groups() == ("AV1", "NVENC", "CBR 30000")
    assert ab.SETTINGS.search(rs).groups() == ("H264", "NVENC", "CBR 4000")
    assert float(ab.FPS_SET.search(rs)[1]) == 60.0
