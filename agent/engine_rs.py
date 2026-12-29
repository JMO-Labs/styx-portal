"""selkies 2.3 (Rust) launcher branch: turns the 2.2.1 argv/env that
engine.build_selkies_cmd built into one for the prebuilt 2.3 binary."""
import mmap
import os
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

import seat_gnome
import stream_override

VERSION = "selkies 2.3.0"
BIN = "engines/selkies-2.3.0/bin/selkies"
OWN_WEB = "engines/selkies-2.3.0/web"        # scripts/build_selkies_linux.sh puts it there
WEB = "engines/selkies-web-2.3.0-styx1"      # upstream client + PR #694; drop once released
SIZE_MONITOR = "PIXELFLUX_SIZE_HOST_MONITOR"  # engine env: a resize goes over the open stream
# Log text of an engine whose microphone leaves the local speakers and microphone the defaults.
KEEPS_CARD = "The sound card stays the default sink"
KERNEL_INPUT = "PIXELFLUX_KERNEL_INPUT"      # in an engine whose keyboard keeps off /dev/uinput
UINPUT = "/dev/uinput"                       # ours where enroll.sh --gamepads was run
UINPUT_RULE = "/etc/udev/rules.d/72-styx-gamepad.rules"
_CACHE: dict = {}                            # (path, mtime_ns[, feature]) -> bool
# No "pulse": libpulse opens $XDG_RUNTIME_DIR/pulse with O_NOFOLLOW (ELOOP on a
# link); rs reaches it through PULSE_SERVER instead.
RUNTIME_LINKS = ("bus", "pipewire-0", "pipewire-0-manager")


def rs_binary(install: Path) -> Path | None:
    """The 2.3.0 binary when it exists and reports `selkies 2.3.0`, else None."""
    b = Path(install) / BIN
    try:
        key = (str(b), b.stat().st_mtime_ns)
    except OSError:
        return None
    if key not in _CACHE:
        try:
            out = subprocess.run([str(b), "--version"], capture_output=True,
                                 text=True, timeout=5).stdout
            _CACHE[key] = out.strip().startswith(VERSION)
        except (OSError, subprocess.SubprocessError):
            _CACHE[key] = False
    return b if _CACHE[key] else None


def web_root(install: Path) -> Path | None:
    """The client our engine build carries, else the 2.3.0-styx1 web carrier, or None
    (rs serves its built-in client)."""
    return next((w for w in (Path(install) / OWN_WEB, Path(install) / WEB)
                 if (w / "index.html").is_file()), None)


def selected(cfg: dict) -> str:
    """The engine the portal asked for ("rs" default, or "py")."""
    return "rs" if (cfg.get("stream_settings") or {}).get("engine", "rs") == "rs" else "py"


def effective_engine(cfg: dict, install: Path) -> str:
    """The one engine decision: "rs" only when selected AND the 2.3 binary is
    usable; else "py" (2.2.1). Launch, gateway, health and doctor all use it."""
    return "rs" if selected(cfg) == "rs" and rs_binary(install) else "py"


def _has(cfg: dict, install: Path, text: str) -> bool:
    """Whether the binary of the engine in use holds `text`: how a patched one is told."""
    b = rs_binary(install) if selected(cfg) == "rs" else None
    try:
        key = b and (str(b), b.stat().st_mtime_ns, text)
        if key and key not in _CACHE:
            with open(b, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
                _CACHE[key] = m.find(text.encode()) >= 0
        return _CACHE.get(key, False)
    except (OSError, ValueError):       # gone or empty: the refit path needs nothing of it
        return False


def resizes_live(cfg: dict, install: Path) -> bool:
    """Whether the engine in use can size the seat's monitor over its open stream."""
    return _has(cfg, install, SIZE_MONITOR)


def takes_microphone(cfg: dict, install: Path) -> bool:
    """Whether the engine in use can take the viewer's microphone and leave the local
    session its own sound; the stock one makes the seat's devices everybody's default."""
    return _has(cfg, install, KEEPS_CARD)


def open_uinput(cfg: dict, install: Path) -> bool:
    """Open /dev/uinput to an engine that makes only gamepads there and close it to any
    other, which would put the viewer's keyboard and mouse on the local screen's seat.
    True when gamepads work."""
    safe = _has(cfg, install, KERNEL_INPUT)
    try:
        if os.stat(UINPUT).st_uid == os.getuid():
            os.chmod(UINPUT, 0o600 if safe else 0)
    except OSError:
        pass
    return safe and os.access(UINPUT, os.W_OK)


def launch(cfg: dict, cmd: list, env: dict, install: Path,
           seat: dict | None) -> tuple[list, dict]:
    """build_selkies_cmd's tail: the 2.3 argv/env, or the 2.2.1 one unchanged."""
    pads = open_uinput(cfg, install)
    if effective_engine(cfg, install) == "rs":
        if seat is not None and takes_microphone(cfg, install):   # off until the viewer asks
            cmd = [a.removesuffix("|locked") if a.startswith("--microphone-enabled=") else a
                   for a in cmd]
        if pads:
            cmd = ["--gamepad-enabled=true" if a.startswith("--gamepad-enabled=") else a
                   for a in cmd]
        out = rs_cmd(cmd, env, install, seat)
        if out:
            return out
    if selected(cfg) == "rs":
        print(f"rs engine unavailable (no usable {BIN}); running selkies 2.2.1",
              flush=True)
    return cmd, env


def _dedupe_encoders(cmd: list) -> list:
    return ["--encoder=" + ",".join(dict.fromkeys(a[10:].split(",")))
            if a.startswith("--encoder=") else a for a in cmd]


def _wait_xwayland(seat: dict, wait_s: float, sleep) -> tuple[str, str] | None:
    """Poll for the seat's Xwayland (eager start can lag the shell) up to wait_s."""
    waited = 0.0
    while True:
        xwl = seat_gnome.seat_xwayland(seat["socket"], runtime=seat.get("runtime"))
        if xwl or waited >= wait_s:
            return xwl
        sleep(0.2)
        waited += 0.2


def _live(sock: Path) -> bool:
    s = socket.socket(socket.AF_UNIX)
    try:
        s.settimeout(0.5)                       # a wedged compositor must not stall launch
        s.connect(str(sock))
        return True
    except OSError:
        return False
    finally:
        s.close()


def prune_runtimes(base: Path, min_age_s: float = 60) -> None:
    """Drop private runtimes left by dead selkies (refits SIGKILL them): no
    live wayland socket inside and older than min_age_s (startup grace)."""
    now = time.time()
    for d in Path(base).glob("*"):
        try:
            if (d.is_dir() and now - d.stat().st_mtime > min_age_s
                    and not any(_live(s) for s in d.glob("wayland-*")
                                if not s.name.endswith(".lock"))):
                shutil.rmtree(d, ignore_errors=True)
        except OSError:
            pass


def private_runtime(shared: str) -> str:
    """A per-process XDG_RUNTIME_DIR holding only bus/PipeWire links.
    selkies 2.3 adopts the single other live wayland-* socket in its runtime
    dir as the "app compositor" (input + clipboard go there, X11 clipboard
    route off): the shared dir would hand it the user's local session or the
    seat itself. Per process: active and standby each bind their own socket."""
    base = Path(shared) / "styx-rs"
    base.mkdir(mode=0o700, exist_ok=True)
    prune_runtimes(base)
    d = Path(tempfile.mkdtemp(dir=base))        # 0700
    for n in RUNTIME_LINKS:
        if (Path(shared) / n).exists():
            (d / n).symlink_to(Path(shared) / n)
    return str(d)


def rs_cmd(cmd: list, env: dict, install: Path,
           seat: dict | None, wait_s: float = 2.0, sleep=time.sleep) -> tuple[list, dict] | None:
    """(argv, env) for the 2.3 binary, or None to fall back to 2.2.1.
    seat: GNOME seat info (socket, bus); None = labwc seat or X11 mirror."""
    binary = rs_binary(install)
    if binary is None:
        return None
    cmd = _dedupe_encoders(cmd)
    cmd[0:2 if cmd[0].endswith("/python") else 1] = [str(binary)]
    cmd += ["--enable-sharing=false",        # Styx's gateway owns who may drive the seat
            "--enable-shared=true|locked",   # another device may watch (read-only)
            "--enable-collab=false|locked",  # ...and has no other way in: no input, no gamepad
            *(f"--enable-player{n}=false|locked" for n in (2, 3, 4)),
            "--raw-pointer-motion=false"]    # keep the client's OS pointer curve
    web = web_root(install)
    if web:
        cmd.append(f"--web-root={web}")
    env = dict(env)
    env.pop("WAYLAND_DISPLAY", None)
    idx = next((a.split("=", 1)[1] for a in cmd
                if a.startswith("--wayland-socket-index=")), None)
    if seat is None and idx is not None:
        # labwc seat: pin the app compositor to selkies' own socket (2.2.1
        # behaviour; clipboard_bridge syncs labwc's) so no socket is adopted.
        cmd.append(f"--app-wayland-display=wayland-{idx}")
    if seat is not None:
        shared = env["XDG_RUNTIME_DIR"]
        env["XDG_RUNTIME_DIR"] = private_runtime(shared)
        env[SIZE_MONITOR] = "1"              # an engine without it ignores this
        env["PULSE_SERVER"] = (os.environ.get("PULSE_SERVER")
                               or f"unix:{shared}/pulse/native")
        cmd = [f"--wayland-host-display={shared}/{seat['socket']}"
               if a.startswith("--wayland-host-display=") else a for a in cmd]
        # Mutter has no data-control: 2.3 syncs the clipboard through X11
        # selections on the seat's own Xwayland.
        on = seat.get("x11") == "on"
        xwl = _wait_xwayland(seat, wait_s, sleep) if on else None
        if xwl:
            env["DISPLAY"], env["XAUTHORITY"] = xwl
        elif on:
            print("rs engine: seat Xwayland not found; clipboard sync off", flush=True)
    return stream_override.apply_stream_override(cmd), env
