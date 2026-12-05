"""Engine parity harness: an isolated GNOME seat + real selkies (active + standby,
engine rs|py) + the real gateway + a supervisor copying the agent's refit path.
Nothing here touches a live agent: own install dir, runtime dir, dbus session, ports.
Every child runs in its own session; teardown() kills each process group (and
anything left whose environ points at our runtime dir) and unmounts <rt>/doc, <rt>/gvfs.

  harness.py run <install> <runtime> <gw_port> <secs> [--engine rs|py] [--x11 off|on]
                 [--transport websockets|webrtc] [--idle SECONDS]
  harness.py ctl <install> <op> [b64-json-args]   # client side of the control channel
  harness.py leftover <runtime> <install>         # JSON pids still tied to a finished run
"""
import argparse
import base64
import json
import os
import signal
import socket
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

T0 = time.monotonic()
CTL_TIMEOUT = 30


def say(*a):
    print(time.strftime("%T"), f"[sup {time.monotonic() - T0:7.2f}]", *a, flush=True)


# ---- teardown (pure helpers; unit-tested) --------------------------------

def group_alive(pgid: int, proc: Path = Path("/proc")) -> bool:
    """True while a non-zombie process is in group pgid."""
    for d in proc.iterdir():
        if not d.name.isdigit():
            continue
        try:
            st = (d / "stat").read_text()
            f = st[st.rindex(")") + 2:].split()
        except (OSError, ValueError):
            continue
        if f[0] != "Z" and int(f[2]) == pgid:
            return True
    return False


def owned_pids(rt: str, proc: Path = Path("/proc")) -> list[int]:
    """Processes of ours whose XDG_RUNTIME_DIR is exactly rt (never the live agent's)."""
    want = f"XDG_RUNTIME_DIR={rt}".encode()
    out = []
    for d in proc.iterdir():
        if d.name.isdigit() and int(d.name) != os.getpid():
            try:
                if want in (d / "environ").read_bytes().split(b"\0"):
                    out.append(int(d.name))
            except OSError:
                pass
    return out


def mounts_under(rt: str, mounts: str = "/proc/mounts") -> list[str]:
    try:
        rows = [ln.split()[1] for ln in Path(mounts).read_text().splitlines() if ln.split()[1:2]]
    except OSError:
        return []
    return [m for m in rows if m.startswith(rt.rstrip("/") + "/")]


def _kill_group(pg: int, sig: int) -> None:
    try:
        os.killpg(pg, sig)
    except (ProcessLookupError, PermissionError):
        pass


def teardown(pgids, rt: str, run=subprocess.run, grace: float = 4.0, sweep: bool = True) -> dict:
    """Kill every group in pgids (TERM, then KILL after grace), sweep strays whose
    environ XDG_RUNTIME_DIR == rt, then unmount rt/doc and rt/gvfs."""
    pgids = [p for p in dict.fromkeys(pgids) if p and p > 1 and p != os.getpgrp()]
    for pg in pgids:
        _kill_group(pg, signal.SIGTERM)
    end = time.monotonic() + grace
    while time.monotonic() < end and any(group_alive(p) for p in pgids):
        time.sleep(0.1)
    for pg in pgids:
        _kill_group(pg, signal.SIGKILL)
    swept = []
    if sweep:
        for _ in range(3):   # strays can respawn others (dbus activation): repeat
            pids = owned_pids(rt)
            if not pids:
                break
            for pid in pids:
                swept.append(pid)
                try:
                    os.kill(pid, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
            time.sleep(0.3)
    unmounted = []
    # a dead FUSE mount makes Path.exists() False: unmount by name, plus whatever /proc/mounts lists
    for d in dict.fromkeys([str(Path(rt, "doc")), str(Path(rt, "gvfs")), *mounts_under(rt)]):
        run(["fusermount", "-u", "-z", d], capture_output=True)
        unmounted.append(d)
    return {"groups": pgids, "swept": swept, "unmounted": unmounted}


def leftover(rt: str, inst: str, proc: Path = Path("/proc")) -> list[int]:
    """Pids whose XDG_RUNTIME_DIR is rt or whose cmdline mentions the temp install
    (this process and its ancestors excluded)."""
    skip, p = set(), os.getpid()
    while p > 1:
        skip.add(p)
        try:
            st = (proc / str(p) / "stat").read_text()
            p = int(st[st.rindex(")") + 2:].split()[1])
        except (OSError, ValueError):
            break
    pids = set(owned_pids(rt, proc))
    for d in proc.iterdir():
        if d.name.isdigit():
            try:
                if inst.encode() in (d / "cmdline").read_bytes():
                    pids.add(int(d.name))
            except OSError:
                pass
    return sorted(pids - skip)


# ---- control channel -------------------------------------------------------

def ctl_call(inst: Path, op: str, args: dict | None = None, timeout: float = CTL_TIMEOUT) -> dict:
    d = Path(inst) / "ctl"
    d.mkdir(exist_ok=True)
    rid = uuid.uuid4().hex[:10]
    tmp = d / f"{rid}.tmp"
    tmp.write_text(json.dumps({"op": op, "args": args or {}}))
    os.replace(tmp, d / f"{rid}.req")
    res = d / f"{rid}.res"
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if res.exists():
            out = json.loads(res.read_text())
            res.unlink()
            return out
        time.sleep(0.1)
    return {"error": "ctl timeout"}


def read_password(inst: Path) -> str:
    """Per-run gateway password (serve.sh writes <install>/pw, mode 600); empty = refuse to run."""
    pw = (Path(inst) / "pw").read_text().strip()
    if len(pw) < 16:
        raise SystemExit("harness: missing or short per-run password")
    return pw


def group_usage(pg: int, proc: Path = Path("/proc")) -> dict:
    """CPU ticks (utime+stime), summed RSS (kB) and process count of group pg, minus the bash
    wrapper that timestamps the log (it is not selkies)."""
    ticks = rss = n = 0
    for d in proc.iterdir():
        if not d.name.isdigit():
            continue
        try:
            st = (d / "stat").read_text()
            comm = st[st.index("(") + 1:st.rindex(")")]
            f = st[st.rindex(")") + 2:].split()
            if int(f[2]) != pg or f[0] == "Z" or comm == "bash":
                continue
            ticks += int(f[11]) + int(f[12])
            rss += int(f[21]) * (os.sysconf("SC_PAGE_SIZE") // 1024)
            n += 1
        except (OSError, ValueError, IndexError):
            continue
    return {"ticks": ticks, "rss_kb": rss, "n": n}


def sample_loop(path: Path, state: dict, stop: threading.Event, every: float = 0.5) -> None:
    """Append {t, pg, ticks, rss_kb, n} for the active selkies group to path (JSONL); `mark`
    rows come from the ctl `mark` op. Clock = this host's time.time()."""
    with open(path, "a", buffering=1) as fh:
        while not stop.wait(every):
            pg = state.get("active_pid")
            if pg:
                fh.write(json.dumps({"t": round(time.time(), 3), "pg": pg, **group_usage(pg)}) + "\n")
        fh.write(json.dumps({"t": round(time.time(), 3), "end": True}) + "\n")


def watch_listen(port: int, rec: dict, t0: float, limit: float = 60.0) -> None:
    """rec['listen_s'] = seconds from spawn (t0, monotonic) until `port` accepts a connection."""
    while time.monotonic() - t0 < limit:
        with socket.socket() as s:
            if s.connect_ex(("127.0.0.1", port)) == 0:
                rec["listen_s"] = round(time.monotonic() - t0, 3)
                return
        time.sleep(0.01)


def make_cfg(inst: Path, engine: str, transport: str = "websockets", idle: int = 0, port: int = 0,
             password: str = "", encoder: str = "", fps: int = 0, env: dict | None = None) -> dict:
    ss = {"engine": engine, "transport": transport}
    ss["_env"] = env or {}   # harness-only: extra selkies env (e.g. SELKIES_DEBUG)
    if encoder:
        ss["encoder"] = encoder
    if fps:
        ss["framerate"] = fps
    if idle:
        ss.update(idle_timeout_enabled=True, idle_timeout_s=idle, idle_warn_lead_s=5)
    return {"install_dir": str(inst), "stream_settings": ss, "mode": "seat", "port": port,
            "selkies_user": "t", "selkies_password": password}


# ---- run -------------------------------------------------------------------

def run(a) -> int:
    inst, rt = Path(a.install).resolve(), a.runtime
    os.environ["XDG_RUNTIME_DIR"] = rt
    sys.path.insert(0, str(inst))
    import agent_procs
    import engine
    import engine_rs
    import refit
    import seat_gnome
    pgs: set[int] = set()
    state = {"engine_req": a.engine, "spawns": [], "events": []}

    def cleanup(*_):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, cleanup)
    signal.signal(signal.SIGINT, cleanup)
    g = None
    sampler_stop = threading.Event()
    try:
        cfg = make_cfg(inst, a.engine, a.transport, a.idle, a.gw_port, read_password(inst), a.encoder, a.fps,
                       dict(kv.split("=", 1) for kv in a.env))
        state["engine_effective"] = engine_rs.effective_engine(cfg, inst)
        say("engine requested", a.engine, "effective", state["engine_effective"])
        if state["engine_effective"] != a.engine:
            say("!! requested engine not usable; aborting")
            return 3
        # seat_xwayland() finds an Xwayland by its parent's --wayland-display only: a socket name
        # of our own keeps it from picking up another seat's (e.g. the live agent's) X display
        seat_gnome.SOCKET = f"wayland-9{a.gw_port}"
        files = inst / "files"
        files.mkdir(exist_ok=True)
        g = seat_gnome.GnomeSeat(inst, rt, open(inst / "seat.log", "ab", buffering=0))
        g.x11_mode = "auto" if a.x11 == "on" else "off"
        g.start(2556, 1290)
        pgs.add(g._proc.pid)
        ok, starts = g.ready(90), 1
        # like the agent: with x11 on a seat whose helper never comes up is restarted;
        # after HELPER_STRIKES it marks itself no-x11 and the next start runs without Xwayland
        while not ok and a.x11 == "on" and starts < seat_gnome.HELPER_STRIKES + 2:
            say(f"seat not ready with x11 on (start {starts}); restarting like the agent")
            g.start(2556, 1290)
            pgs.add(g._proc.pid)
            ok, starts = g.ready(90), starts + 1
        assert ok, "seat not ready"
        state.update(seat_starts=starts, seat_x11_fell_back=g.fell_back)
        if g._helper:
            pgs.add(g._helper.pid)
        say("seat ready", g.size, "x11", g.info()["x11"])

        def spawn():
            port = engine.pick_free_port()
            cmd, env = engine.build_selkies_cmd(cfg, port, g.info())
            env["FILE_MANAGER_PATH"] = str(files)
            env.update(cfg["stream_settings"]["_env"])
            lg = open(inst / f"selkies-{port}.log", "ab", buffering=0)
            t_spawn = time.monotonic()
            p = subprocess.Popen(
                ["bash", "-c", 'exec "$@" 2>&1 | while IFS= read -r l; do printf "%(%T)T %s\\n" -1 "$l"; done',
                 "_", *cmd], env=env, stdout=lg, stderr=lg, cwd=inst, start_new_session=True)
            p.styx_port = port
            pgs.add(p.pid)
            rec = {"port": port, "t": round(time.monotonic() - T0, 2),
                   "DISPLAY": env.get("DISPLAY"), "XAUTHORITY": bool(env.get("XAUTHORITY"))}
            state["spawns"].append(rec)
            threading.Thread(target=watch_listen, args=(port, rec, t_spawn), daemon=True).start()
            say(f"selkies :{port} DISPLAY={env.get('DISPLAY')} XAUTHORITY={'set' if env.get('XAUTHORITY') else 'unset'}")
            return p

        def publish(p):
            state["active_pid"] = p.pid
            tmp = inst / "selkies-port.tmp"
            tmp.write_text(str(p.styx_port))
            os.replace(tmp, inst / "selkies-port")

        active, standby = spawn(), spawn()
        publish(active)
        gcmd, genv = agent_procs.build_gateway_cmd(cfg, active.styx_port, seat_dir=str(inst))
        genv.update(HOME=os.environ.get("HOME", ""), XDG_RUNTIME_DIR=rt, STYX_FILES_DIR=str(files))
        gw = subprocess.Popen(gcmd, env=genv, cwd=inst, start_new_session=True,
                              stdout=open(inst / "gateway.log", "ab", buffering=0), stderr=subprocess.STDOUT)
        pgs.add(gw.pid)
        say(f"gateway :{a.gw_port} selkies :{active.styx_port} standby :{standby.styx_port} gw_engine={genv['STYX_GW_ENGINE']}")
        for _ in range(100):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", a.gw_port)) == 0:
                    break
            time.sleep(0.2)
        time.sleep(3)
        if a.workload:   # perf runs: a Chrome app window (F11 by the client) on the seat shows the latency workload page
            env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "XAUTHORITY")}
            env.update(WAYLAND_DISPLAY=seat_gnome.SOCKET, XDG_RUNTIME_DIR=rt, DBUS_SESSION_BUS_ADDRESS=g.bus or "")
            br = subprocess.Popen(
                ["/usr/bin/google-chrome", "--ozone-platform=wayland", "--password-store=basic", "--no-first-run",
                 "--no-default-browser-check", "--start-maximized", f"--user-data-dir={inst}/chrome",
                 f"--app={Path(a.workload).as_uri()}"],   # F11 (latency.mjs --fullscreen): --kiosk renders stale here
                env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
            pgs.add(br.pid)
            time.sleep(5)
        threading.Thread(target=sample_loop, args=(inst / "perf.jsonl", state, sampler_stop), daemon=True).start()
        say("READY")
        req_file = inst / "refit-request"
        refit.clear_request(req_file)
        stats = []
        while time.monotonic() - T0 < a.secs:
            handle_ctl(inst, g, rt, pgs, state, lambda: active, seat_gnome)
            req = refit.wait_for_request(req_file, 0.3, poll=0.05)
            if standby.poll() is not None:
                standby = spawn()
            if active.poll() is not None:     # selkies died (kill case): promote standby
                say(f"active selkies :{active.styx_port} died rc={active.returncode}; promoting standby")
                active, standby = standby, spawn()
                publish(active)
                state["events"].append({"promoted": round(time.monotonic() - T0, 2)})
            if not req:
                continue
            say(f"refit request {req[0]}x{req[1]}")
            t = time.monotonic()
            _kill_group(active.pid, signal.SIGKILL)   # styx_agent: SIGKILL selkies
            active.wait()
            live = g.resize_live(*req)
            ok = live or g.refit(*req)
            active, standby = standby, spawn()
            publish(active)
            refit.clear_request(req_file)
            dt = time.monotonic() - t
            stats.append({"size": req, "live": live, "ok": ok, "total_s": round(dt, 2)})
            say(f"  resize_live={live} ok={ok} total={dt:.2f}s -> selkies :{active.styx_port}")
        say("SUMMARY", json.dumps(stats))
        return 0
    finally:
        sampler_stop.set()
        if g is not None:
            try:
                g.stop()
            except Exception as e:   # noqa: BLE001 - teardown must continue
                say("seat stop failed:", e)
        r = teardown(pgs, rt)
        say("TEARDOWN", json.dumps(r))


def handle_ctl(inst, g, rt, pgs, state, get_active, seat_gnome) -> None:
    d = inst / "ctl"
    if not d.is_dir():
        return
    for req in sorted(d.glob("*.req")):
        try:
            msg = json.loads(req.read_text())
        except (OSError, ValueError):
            continue
        req.unlink(missing_ok=True)
        op, args, out = msg["op"], msg.get("args", {}), {}
        if op == "kill":
            _kill_group(get_active().pid, signal.SIGKILL)
            out["killed"] = get_active().styx_port
        elif op == "state":
            out = dict(state, size=g.size, x11=g.info()["x11"],
                       xwayland=seat_gnome.seat_xwayland(seat_gnome.SOCKET),
                       active=get_active().styx_port)
        elif op == "mark":
            with open(inst / "perf.jsonl", "a") as fh:
                fh.write(json.dumps({"t": round(time.time(), 3), "mark": args.get("name")}) + "\n")
            out["ok"] = True
        elif op == "sh":
            env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "XAUTHORITY")}
            env.update(WAYLAND_DISPLAY=seat_gnome.SOCKET, XDG_RUNTIME_DIR=rt,
                       DBUS_SESSION_BUS_ADDRESS=g.bus or "")
            xwl = seat_gnome.seat_xwayland(seat_gnome.SOCKET)
            if xwl:
                env["DISPLAY"], env["XAUTHORITY"] = xwl
            # output to a file: wl-copy forks a daemon that would hold a pipe open
            of = inst / "ctl" / "sh.out"
            with open(of, "wb") as fh:
                p = subprocess.Popen(["bash", "-c", args["cmd"]], env=env, stdout=fh, stderr=subprocess.STDOUT,
                                     stdin=subprocess.DEVNULL, start_new_session=True)
            pgs.add(p.pid)
            try:
                out["rc"] = p.wait(timeout=args.get("timeout", 15))
            except subprocess.TimeoutExpired:
                _kill_group(p.pid, signal.SIGKILL)
                out["rc"] = "timeout"
            out["out"] = of.read_text(errors="replace")
        else:
            out["error"] = f"unknown op {op}"
        tmp = d / (req.stem + ".tmp")
        tmp.write_text(json.dumps(out, default=str))
        os.replace(tmp, d / (req.stem + ".res"))


def main() -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("install"); r.add_argument("runtime")   # noqa: E702
    r.add_argument("gw_port", type=int); r.add_argument("secs", type=float)   # noqa: E702
    r.add_argument("--engine", choices=("rs", "py"), default="rs")
    r.add_argument("--x11", choices=("off", "on"), default="off")
    r.add_argument("--transport", choices=("websockets", "webrtc"), default="websockets")
    r.add_argument("--idle", type=int, default=0)
    r.add_argument("--encoder", default="", help="pin the codec: av1|hevc|h264 (default: agent's auto order)")
    r.add_argument("--fps", type=int, default=0)
    r.add_argument("--env", action="append", default=[], metavar="K=V", help="extra env for selkies")
    r.add_argument("--workload", default="", help="html page to show in a Chrome app window on the seat (perf runs)")
    c = sub.add_parser("ctl")
    c.add_argument("install"); c.add_argument("op"); c.add_argument("b64", nargs="?", default="")   # noqa: E702
    lo = sub.add_parser("leftover")
    lo.add_argument("runtime"); lo.add_argument("install")   # noqa: E702
    a = ap.parse_args()
    if a.cmd == "leftover":
        print(json.dumps(leftover(a.runtime, a.install)))
        return 0
    if a.cmd == "ctl":
        args = json.loads(base64.b64decode(a.b64)) if a.b64 else {}
        print(json.dumps(ctl_call(Path(a.install), a.op, args)))
        return 0
    return run(a)


if __name__ == "__main__":
    sys.exit(main())
