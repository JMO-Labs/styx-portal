"""Aggregate the rs-vs-py performance runs of e2e/parity (case `perf` + `resize`) into one table.

    python3 parity_ab.py <outdir> [host]      # outdir holds r1/ r2/ ... each from parity_ab.sh

Per rep and engine it reads (written by parity/run.sh --case perf):
  perf-<e>-<host>-raw.json    latency.mjs output (input -> presented latency, pacing)
  perf-<e>-<host>-state.json  harness state: spawns with listen_s (spawn -> port accepting)
  logs/<host>-<e>-perf/perf.jsonl   0.5 s samples of the selkies process group + lat_start/lat_end marks
  parity-<e>-<host>-resize.json     resize case: first frame after each reconnect
"""
import json
import re
import statistics
import sys
from pathlib import Path

import latstats  # sibling module: needs this script's dir on sys.path (plain `python3 parity_ab.py`, not -I)

HZ = 100                 # SC_CLK_TCK on Linux x86-64 (harness reads /proc ticks on the remote)
SETTLE_S = 10            # after lat_start: page load, connect, first refit
ANIM_S = (17, 2)         # the F9 animation phase = the last 17 s .. 2 s before lat_end


def read_jsonl(p: Path) -> list:
    return [json.loads(ln) for ln in p.read_text().splitlines() if ln.strip()]


def window_stats(rows: list, lo: float, hi: float) -> dict:
    """CPU % (1 core = 100) between consecutive samples of the same group inside [lo, hi], and RSS MB."""
    cpu, rss, prev = [], [], None
    for r in rows:
        if "ticks" not in r or not lo <= r["t"] <= hi:
            prev = None if "ticks" not in r else prev
            continue
        rss.append(r["rss_kb"] / 1024)
        if prev and prev["pg"] == r["pg"] and r["t"] > prev["t"]:
            cpu.append(100.0 * (r["ticks"] - prev["ticks"]) / HZ / (r["t"] - prev["t"]))
        prev = r
    return {"cpu_mean": statistics.mean(cpu) if cpu else None, "cpu_p95": latstats.pct(cpu, 95) if cpu else None,
            "rss_mean": statistics.mean(rss) if rss else None, "rss_max": max(rss) if rss else None, "n": len(cpu)}


def perf_run(d: Path, engine: str, host: str) -> dict | None:
    raw = d / f"perf-{engine}-{host}-raw.json"
    if not raw.exists():
        return None
    client = json.loads(raw.read_text())
    a = latstats.analyse(client)
    rows = read_jsonl(d / f"logs/{host}-{engine}-perf/perf.jsonl")
    marks = {r["mark"]: r["t"] for r in rows if "mark" in r}
    ls, le = marks["lat_start"], marks["lat_end"]
    spawns = json.loads((d / f"perf-{engine}-{host}-state.json").read_text())["spawns"]
    return {"lat": a, "samples": {k: [v for s in (client["samples"].get(k) or [])
                                      if (v := latstats.sample_ms(s, "pres")) is not None] for k in latstats.KINDS},
            "load": window_stats(rows, ls + SETTLE_S, le), "anim": window_stats(rows, le - ANIM_S[0], le - ANIM_S[1]),
            "cold_first": [s["listen_s"] for s in spawns if s["t"] < 5 and "listen_s" in s],
            "cold_later": [s["listen_s"] for s in spawns if s["t"] >= 5 and "listen_s" in s]}


def resize_run(d: Path, engine: str, host: str) -> list:
    p = d / f"parity-{engine}-{host}-resize.json"
    return json.loads(p.read_text())["metrics"].get("detail", []) if p.exists() else []


RAMP_START = re.compile(r"(\d\d):(\d\d):(\d\d) INFO:ws:Congestion control\[\S+\]: starting at (\d+) kbps")
RAMP_UP = re.compile(r"(\d\d):(\d\d):(\d\d) DEBUG:ws:Congestion control\[\S+\]: video bitrate (\d+) -> (\d+) kbps")


def ramp_seconds(text: str, target: int = 30000) -> int | None:
    """Seconds (1 s log resolution) from the first 'starting at' line to the first bitrate step to `target`
    in one rs selkies log (needs SELKIES_DEBUG: the step is a DEBUG line)."""
    hms = lambda m: int(m[1]) * 3600 + int(m[2]) * 60 + int(m[3])   # noqa: E731
    st = RAMP_START.search(text)
    up = next((m for m in RAMP_UP.finditer(text) if int(m[5]) == target), None)
    return (hms(up) - hms(st)) % 86400 if st and up else None


def f(v, nd=1) -> str:
    return "-" if v is None else f"{v:.{nd}f}"


def med(vals: list) -> float | None:
    vals = [v for v in vals if v is not None]
    return statistics.median(vals) if vals else None


def ramp_main(dirs: list) -> None:
    """python3 parity_ab.py ramp <ramp-out-dir>...: rs bitrate ramp (4000 -> target kbps) per `ramp` case run."""
    print("| run | start -> 30000 kbps (s, +-1) | CPU % after target | RSS MB after target |\n|---|---|---|---|")
    for d in map(Path, dirs):
        for lg in d.glob("logs/*/"):
            rows = read_jsonl(lg / "perf.jsonl")
            marks = {r["mark"]: r["t"] for r in rows if "mark" in r}
            secs = [x for p in lg.glob("selkies-*.log") if (x := ramp_seconds(p.read_text(errors="replace"))) is not None]
            post = window_stats(rows, marks["lat_start"] + SETTLE_S, marks["lat_end"])
            print(f"| {d.name} | {secs[0] if secs else 'no step'} | {f(post['cpu_mean'])} | {f(post['rss_mean'], 0)} |")


def main() -> None:
    if sys.argv[1] == "ramp":
        return ramp_main(sys.argv[2:])
    out, host = Path(sys.argv[1]), (sys.argv[2] if len(sys.argv) > 2 else "192.168.1.64")
    reps = sorted(p for p in out.glob("r*") if p.is_dir())
    data = {e: [perf_run(r, e, host) for r in reps] for e in ("rs", "py")}
    resize = {e: [x for r in reps for x in resize_run(r, e, host)] for e in ("rs", "py")}
    print(f"reps: {len(reps)}  host: {host}\n")
    print("| engine | rep | input | p50 ms | p95 ms | jitter (sd) ms | miss |\n|---|---|---|---|---|---|---|")
    for e, runs in data.items():
        for i, r in enumerate(runs, 1):
            for k in latstats.KINDS:
                if r:
                    c = r["lat"][k]["presented"]
                    print(f"| {e} | {i} | {k} | {f(c['p50'])} | {f(c['p95'])} | {f(c['std'])} | {r['lat'][k]['missed']}/{r['lat'][k]['sent']} |")
    print("\n| engine | input | pooled n | pooled p50 | pooled p95 | median-of-reps p50 | median-of-reps p95 |\n|---|---|---|---|---|---|---|")
    for e, runs in data.items():
        for k in latstats.KINDS:
            pool = [v for r in runs if r for v in r["samples"][k]]
            print(f"| {e} | {k} | {len(pool)} | {f(latstats.pct(pool, 50))} | {f(latstats.pct(pool, 95))} | "
                  f"{f(med([r['lat'][k]['presented']['p50'] for r in runs if r]))} | "
                  f"{f(med([r['lat'][k]['presented']['p95'] for r in runs if r]))} |")
    print("\nRuns split by mode (the runs fall in two groups: key p95 < 100 ms = fast, else slow); median of per-run values:\n")
    print("| engine | mode | runs | key p50 | key p95 | mouse p50 | mouse p95 | motion p50 | motion p95 |\n|---|---|---|---|---|---|---|---|---|")
    for e, runs in data.items():
        for mode, keep in (("fast", lambda r: r["lat"]["key"]["presented"]["p95"] < 100), ("slow", lambda r: r["lat"]["key"]["presented"]["p95"] >= 100)):
            sel = [r for r in runs if r and keep(r)]
            cells = [f(med([r["lat"][k]["presented"][q] for r in sel])) for k in latstats.KINDS for q in ("p50", "p95")]
            print(f"| {e} | {mode} | {len(sel)} | " + " | ".join(cells) + " |")
    print("\n| engine | rep | fps | frame-interval sd ms | max gap ms | stalls >50 ms | CPU % load mean | CPU % anim mean | CPU % anim p95 | RSS MB anim | RSS MB max |\n|---|---|---|---|---|---|---|---|---|---|---|")
    for e, runs in data.items():
        for i, r in enumerate(runs, 1):
            if r:
                p, ld, an = r["lat"]["pacing"], r["load"], r["anim"]
                print(f"| {e} | {i} | {f(p['fps'])} | {f(p['interval_std'], 3)} | {f(p['interval_max'])} | {p['stalls']} | "
                      f"{f(ld['cpu_mean'])} | {f(an['cpu_mean'])} | {f(an['cpu_p95'])} | {f(an['rss_mean'], 0)} | {f(ld['rss_max'], 0)} |")
    print("\n| engine | cold start first spawns s (n) | median | later spawns s (n) | median | resize recovery s (n) | median | p95 | max |\n|---|---|---|---|---|---|---|---|---|")
    for e, runs in data.items():
        c1 = [v for r in runs if r for v in r["cold_first"]]
        c2 = [v for r in runs if r for v in r["cold_later"]]
        rz = resize[e]
        print(f"| {e} | {', '.join(f(v, 2) for v in c1)} ({len(c1)}) | {f(med(c1), 2)} | {', '.join(f(v, 2) for v in c2)} ({len(c2)}) | "
              f"{f(med(c2), 2)} | {len(rz)} | {f(med(rz), 2)} | {f(latstats.pct(rz, 95), 2)} | {f(max(rz) if rz else None, 2)} |")


if __name__ == "__main__":
    main()
