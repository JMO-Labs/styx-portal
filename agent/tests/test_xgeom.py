import ctypes
import os
from unittest import mock

import pytest

import xgeom


def _fake_x11(dpy=1):
    x = mock.MagicMock()
    x.XOpenDisplay.return_value = dpy
    x.XDefaultScreen.return_value = 0
    x.XDisplayWidth.return_value = 2560
    x.XDisplayHeight.return_value = 1440
    return x


def test_geometry_and_env_restored(monkeypatch):
    monkeypatch.delenv("XAUTHORITY", raising=False)
    x = _fake_x11()
    seen = {}
    x.XOpenDisplay.side_effect = lambda n: seen.update(n=n, xa=os.environ.get("XAUTHORITY")) or 1
    with mock.patch.object(ctypes, "CDLL", return_value=x):
        assert xgeom.query_display_geometry(":0", "/tmp/xa") == (2560, 1440)
    assert seen == {"n": b":0", "xa": "/tmp/xa"}
    assert "XAUTHORITY" not in os.environ
    x.XCloseDisplay.assert_called_once_with(1)


def test_open_failure_raises_and_restores_env(monkeypatch):
    monkeypatch.setenv("XAUTHORITY", "orig")
    with mock.patch.object(ctypes, "CDLL", return_value=_fake_x11(dpy=None)):
        with pytest.raises(RuntimeError, match="cannot open X display"):
            xgeom.query_display_geometry(":9", "/tmp/xa")
    assert os.environ["XAUTHORITY"] == "orig"


def test_missing_libx11():
    with mock.patch.object(ctypes, "CDLL", side_effect=OSError("nope")):
        with pytest.raises(RuntimeError, match="libX11"):
            xgeom.query_display_geometry(":0", None)
