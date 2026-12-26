# Engine parity suite

Runs the same cases against selkies 2.3.0 (Rust, `rs`) and 2.2.1 (`py`) on an
**isolated GNOME seat**: own temp install (this repo's `agent/*.py`), own
`XDG_RUNTIME_DIR`, own dbus session, own ports. The real gateway, real selkies
(active + standby, built by `engine.build_selkies_cmd`) and a supervisor copying
the agent's refit/promote path run on it; a Playwright client drives it. It never
touches a live agent (`~/.local/share/styx-agent` is only symlinked read-only as
the Python venv).

```
./run.sh --engine rs|py --case <name>|all [--host user@ip] [--key ssh-key] [--out dir]
python3 summarize.py [out]        # table + the gate (every py PASS must be an rs PASS)
python3 -m pytest e2e/parity/test_harness.py
```

Work dir: `$XDG_RUNTIME_DIR/styx-parity` (fallback `~/.cache/styx-parity`; `PARITY_DIR` overrides), created 700 and
refused if not ours / not 700 / a symlink (the harness control channel runs shell commands). The gateway password
is random per run (stdin to `serve.sh`, env `PARITY_PW` to the client). Known gap: the gateway binds 0.0.0.0
(hardcoded in `agent/gateway.py`), so on a remote host the per-run password is the only guard on the LAN port.
`run.sh` traps INT/TERM/EXIT (kills client + tunnel, runs `stop.sh`) and exits non-zero unless the case passed.

Output: `out/parity-<engine>-<host|local>-<case>.json` = `{case, pass, metrics}`,
logs in `out/logs/` (both gitignored).

| case | passes when |
|---|---|
| connect | first frame within 3 s of the socket opening |
| resize | 7 rounds of 2556x1290 / 1272x1278 / 1914x948, 2 s apart: picture at the new size <= 3 s, in place or over a new socket |
| busy | a second browser (after input in the first) is closed with 4003; the first stays up |
| viewer | `#shared` tab gets frames; its resizes leave the seat size alone |
| idle | harness runs `--idle 20`: socket closed 4001 and never reopened |
| files | 5 MB `api/upload` then `api/files/<name>`: byte-identical |
| kill | SIGKILL of the active selkies: frames back <= 20 s |
| rtc | harness runs `transport=webrtc`: peer connected and frames decoded |
| perf | not a gate: `../stream-ab/parity_ab.sh` (latency.mjs through the gateway, H.264 60 fps pinned, workload page in a Chrome app window on the seat, process-group CPU/RSS sampled by the harness, spawn -> port listening); summary `python3 ../stream-ab/parity_ab.py <out>` |
| clip | seat runs with x11 ON from a cold start: selkies got DISPLAY/XAUTHORITY, `wl-copy`/`xclip` text reaches the client, client text reaches the seat's X11 clipboard |

## Needs

- `PARITY_RS` selkies 2.3.0 (dir with `bin/selkies`, or the release tarball) and
  `PARITY_WEB` the `selkies-web-2.3.0-styx1` carrier tarball (remote: the rs dir
  is `PARITY_REMOTE_RS`, default `~/.local/share/styx-engines/selkies-2.3.0-x86_64-linux-gnu`).
- `PARITY_NODE_MODULES`: a `node_modules` with `playwright` (default `e2e/node_modules`);
  Chrome at `/usr/bin/google-chrome` (`PARITY_CHROME` overrides).
- `--host`: the harness runs there (ssh, key `--key`), the client runs here through an
  `ssh -L` tunnel (plain http over the LAN is not a secure context). `agent/*.py` and the
  harness are copied over, so the run tests the checked-out code.

## Safety

Every child starts in its own session. On exit (normal, error, SIGINT, SIGTERM)
`harness.teardown()` kills each process group, sweeps anything whose environ has our
runtime dir, and lazily unmounts `<rt>/doc`, `<rt>/gvfs` (plus any mount under `<rt>`).
`stop.sh` then lists leftovers (runtime dir or temp install in environ/cmdline), kills
only those, and prints `LEFTOVER []` when clean.
