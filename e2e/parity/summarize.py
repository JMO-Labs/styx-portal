"""Markdown table (case x host/engine) from out/parity-<engine>-<host>-<case>.json.
  python3 summarize.py [outdir]   -> also flags 'py PASS but rs not PASS' (the gate)"""
import json
import sys
from pathlib import Path

CASES = "connect resize busy viewer idle files kill rtc clip".split()
KEY = {"connect": "open_to_frame_s", "resize": "worst_s", "busy": "second_tab_close_codes",
       "viewer": "viewer_first_frame_s", "idle": "closed_after_s", "files": "bytes", "kill": "back_s",
       "rtc": "connected_after_s", "clip": "seat_to_client"}


def load(d: Path) -> dict:
    out = {}
    for f in d.glob("parity-*-*-*.json"):
        engine, host, case = f.stem.split("-", 3)[1:]
        out.setdefault((host, engine), {})[case] = json.loads(f.read_text())
    return out


def cell(r: dict | None, case: str) -> str:
    if not r:
        return "-"
    m = r.get("metrics", {})
    v = m.get(KEY[case], m.get("error"))
    return f"{'PASS' if r['pass'] else 'FAIL'} ({v})"


def main() -> int:
    d = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent / "out")
    res = load(d)
    cols = sorted(res)
    print("| case | " + " | ".join(f"{h} {e}" for h, e in cols) + " |")
    print("|---|" + "---|" * len(cols))
    for c in CASES:
        print(f"| {c} | " + " | ".join(cell(res[k].get(c), c) for k in cols) + " |")
    gate = [(h, c) for (h, e) in cols if e == "rs" for c in CASES
            if (res.get((h, "py"), {}).get(c) or {}).get("pass") and not (res[(h, e)].get(c) or {}).get("pass")]
    print("\nGATE:", "FAIL " + str(gate) if gate else "ok (every py PASS is an rs PASS)")
    return 1 if gate else 0


if __name__ == "__main__":
    sys.exit(main())
