import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import parity_ab  # noqa: E402

RS = """12:47:02 INFO:ws:Congestion control[primary]: starting at 4000 kbps, climbing to its target
12:47:04 DEBUG:ws:Congestion control[primary]: probing the path at 4000 kbps (a still screen under a cut target)
12:47:07 DEBUG:ws:Congestion control[primary]: video bitrate 4000 -> 30000 kbps (the path carried the padding past the configured rate)
"""


def test_ramp_seconds_real_rs_lines():
    assert parity_ab.ramp_seconds(RS) == 5
    assert parity_ab.ramp_seconds(RS.splitlines()[0]) is None      # no step line (py logs neither)
    assert parity_ab.ramp_seconds(RS, target=40000) is None


def test_window_stats_same_group_only():
    rows = [{"t": 0, "pg": 1, "ticks": 0, "rss_kb": 1024}, {"t": 1, "pg": 1, "ticks": 5, "rss_kb": 2048},
            {"t": 2, "pg": 2, "ticks": 500, "rss_kb": 2048}]
    s = parity_ab.window_stats(rows, 0, 2)
    assert s["cpu_mean"] == 5.0 and s["n"] == 1      # the pg switch yields no sample
