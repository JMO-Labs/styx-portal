"""Screen size of a live X display via libX11 (ctypes; no python-xlib)."""
import ctypes
import ctypes.util
import os


def query_display_geometry(display: str, xauthority: str | None) -> tuple[int, int]:
    """(width, height) of the display's default screen.

    libX11 reads XAUTHORITY from the process env at connect time; set it only
    for the duration of the query so the supervisor's env stays clean.
    """
    name = ctypes.util.find_library("X11") or "libX11.so.6"
    try:
        x11 = ctypes.CDLL(name)
    except OSError as e:
        raise RuntimeError(f"libX11 not available ({name}): {e}") from e
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
    x11.XDisplayWidth.argtypes = [ctypes.c_void_p, ctypes.c_int]
    x11.XDisplayHeight.argtypes = [ctypes.c_void_p, ctypes.c_int]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    saved = os.environ.get("XAUTHORITY")
    if xauthority:
        os.environ["XAUTHORITY"] = xauthority
    try:
        dpy = x11.XOpenDisplay(display.encode())
        if not dpy:
            raise RuntimeError(f"cannot open X display {display!r}")
        try:
            scr = x11.XDefaultScreen(dpy)
            return int(x11.XDisplayWidth(dpy, scr)), int(x11.XDisplayHeight(dpy, scr))
        finally:
            x11.XCloseDisplay(dpy)
    finally:
        if xauthority:
            if saved is None:
                os.environ.pop("XAUTHORITY", None)
            else:
                os.environ["XAUTHORITY"] = saved
