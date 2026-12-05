"""Unit tests for the harness's pure helpers (no seat needed):
  python3 -m pytest e2e/parity/test_harness.py"""
import os
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import harness  # noqa: E402


def _child():
    # own session: pgid == pid, like every process the harness spawns
    return subprocess.Popen(["sleep", "60"], start_new_session=True)


def test_teardown_kills_fake_pgid_and_unmounts(tmp_path):
    p = _child()
    (tmp_path / "doc").mkdir()
    (tmp_path / "gvfs").mkdir()
    calls = []
    out = harness.teardown([p.pid], str(tmp_path), run=lambda *a, **k: calls.append(a[0]), grace=2)
    p.wait(timeout=5)   # reaped: it died by signal
    assert p.returncode < 0
    assert not harness.group_alive(p.pid)
    assert [c[:3] for c in calls] == [["fusermount", "-u", "-z"]] * 2
    assert {c[3] for c in calls} == {str(tmp_path / "doc"), str(tmp_path / "gvfs")}
    assert out["groups"] == [p.pid]


def test_teardown_ignores_missing_group_and_own_group(tmp_path):
    dead = subprocess.Popen(["true"], start_new_session=True)   # a pgid known to be dead
    dead.wait()
    out = harness.teardown([0, 1, os.getpgrp(), dead.pid], str(tmp_path), run=lambda *a, **k: None, grace=0.2)
    assert out["groups"] == [dead.pid]


def test_teardown_sigkills_term_ignorer(tmp_path):
    p = subprocess.Popen(["bash", "-c", "trap '' TERM; sleep 60 & wait"], start_new_session=True)
    time.sleep(0.3)
    harness.teardown([p.pid], str(tmp_path), run=lambda *a, **k: None, grace=0.5)
    p.wait(timeout=5)
    assert not harness.group_alive(p.pid)


def test_owned_pids_matches_runtime_dir_exactly(tmp_path):
    env = dict(os.environ, XDG_RUNTIME_DIR=str(tmp_path))
    p = subprocess.Popen(["sleep", "30"], env=env, start_new_session=True)
    try:
        time.sleep(0.2)
        assert p.pid in harness.owned_pids(str(tmp_path))
        assert p.pid not in harness.owned_pids(str(tmp_path) + "x")
    finally:
        harness.teardown([p.pid], str(tmp_path), run=lambda *a, **k: None, grace=0.5)
        p.wait()


def test_teardown_sweeps_strays_with_our_runtime_dir(tmp_path):
    env = dict(os.environ, XDG_RUNTIME_DIR=str(tmp_path))
    p = subprocess.Popen(["sleep", "30"], env=env, start_new_session=True)
    time.sleep(0.2)
    out = harness.teardown([], str(tmp_path), run=lambda *a, **k: None, grace=0.2)
    p.wait(timeout=5)
    assert p.pid in out["swept"]


def test_make_cfg_engine_and_idle(tmp_path):
    c = harness.make_cfg(tmp_path, "py", idle=20, port=5)
    assert c["stream_settings"]["engine"] == "py"
    assert c["stream_settings"]["idle_timeout_enabled"] and c["port"] == 5


def test_mounts_under_lists_only_our_runtime(tmp_path):
    f = tmp_path / "mounts"
    f.write_text("a /x/rt/gvfs fuse rw 0 0\nb /x/rtx/doc fuse rw 0 0\nc /x/rt/doc fuse rw 0 0\n")
    assert harness.mounts_under("/x/rt", str(f)) == ["/x/rt/gvfs", "/x/rt/doc"]


def test_read_password_requires_a_long_secret(tmp_path):
    import pytest
    with pytest.raises(FileNotFoundError):
        harness.read_password(tmp_path)
    (tmp_path / "pw").write_text("short")
    with pytest.raises(SystemExit):
        harness.read_password(tmp_path)
    (tmp_path / "pw").write_text("x" * 32 + "\n")
    assert harness.read_password(tmp_path) == "x" * 32
    assert harness.make_cfg(tmp_path, "rs", password="pw")["selkies_password"] == "pw"


def _secure(path):
    common = Path(__file__).parent / "common.sh"
    return subprocess.run(["bash", "-c", f'. "{common}"; secure_dir "$1"', "_", str(path)],
                          capture_output=True, text=True)


def test_secure_dir_creates_700_and_rejects_loose_or_symlink(tmp_path):
    d = tmp_path / "pd"
    assert _secure(d).returncode == 0 and oct(d.stat().st_mode & 0o777) == "0o700"
    d.chmod(0o755)
    assert _secure(d).returncode != 0
    link = tmp_path / "ln"
    link.symlink_to(tmp_path)
    assert _secure(link).returncode != 0


def test_group_usage_counts_own_group_without_bash():
    import os
    u = harness.group_usage(os.getpgrp())
    assert u["n"] >= 1 and u["rss_kb"] > 0 and u["ticks"] >= 0
    assert harness.group_usage(2 ** 22 + 12345) == {"ticks": 0, "rss_kb": 0, "n": 0}
