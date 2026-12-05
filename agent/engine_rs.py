"""selkies 2.3 (Rust) launcher branch: turns the 2.2.1 argv/env that
engine.build_selkies_cmd built into one for the prebuilt 2.3 binary."""
import subprocess
import time
from pathlib import Path

import seat_gnome

VERSION = "selkies 2.3.0"
BIN = "engines/selkies-2.3.0/bin/selkies"
WEB = "engines/selkies-web-2.3.0-styx1"      # upstream client + PR #694; drop once released
_CACHE: dict = {}                            # (path, mtime_ns) -> bool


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


def effective_engine(cfg: dict, install: Path) -> str:
    """"rs" only when selected AND the 2.3 binary is usable (what
    build_selkies_cmd will actually run); else "py" (2.2.1)."""
    want = (cfg.get("stream_settings") or {}).get("engine", "rs") == "rs"
    return "rs" if want and rs_binary(install) else "py"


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


def rs_cmd(cmd: list, env: dict, install: Path,
           seat: dict | None, wait_s: float = 2.0, sleep=time.sleep) -> tuple[list, dict] | None:
    """(argv, env) for the 2.3 binary, or None to fall back to 2.2.1.
    seat: GNOME seat info (socket, bus); None = labwc seat or X11 mirror."""
    import engine   # late: engine imports this module
    binary = rs_binary(install)
    if binary is None:
        print(f"rs engine unavailable (no usable {BIN}); running selkies 2.2.1",
              flush=True)
        return None
    cmd = _dedupe_encoders(cmd)
    cmd[0:2 if cmd[0].endswith("/python") else 1] = [str(binary)]
    cmd += ["--enable-sharing=false",        # Styx's gateway owns who may drive the seat
            "--raw-pointer-motion=false"]    # keep the client's OS pointer curve
    web = Path(install) / WEB
    if (web / "index.html").is_file():
        cmd.append(f"--web-root={web}")
    env = dict(env)
    if seat is not None:
        # Mutter has no data-control: 2.3 syncs the clipboard through X11
        # selections on the seat's own Xwayland.
        on = seat.get("x11") == "on"
        xwl = _wait_xwayland(seat, wait_s, sleep) if on else None
        if xwl:
            env["DISPLAY"], env["XAUTHORITY"] = xwl
        elif on:
            print("rs engine: seat Xwayland not found; clipboard sync off", flush=True)
    return engine.apply_stream_override(cmd, engine.STREAM_OVERRIDE), env
