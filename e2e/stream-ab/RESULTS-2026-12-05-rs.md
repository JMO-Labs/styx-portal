# selkies 2.3.0 (rs) vs 2.2.1 (py) performance, 2026-12-05

Host: GAME-01 only (RTX 4090, NVENC). **The mini (AMD Radeon 780M, VA-API) was skipped at the owner's request** (no seat,
selkies or gateway may run there; it only hosted the browser client). Branch `feat/agent-1.0-rs`, this repo's
`agent/*.py` copied into a throwaway install per run by the `e2e/parity` harness: own seat (GNOME, wayland-9<port>),
runtime dir, dbus, ports; the live agent seat (wayland-70) was not touched. Each run: seat + real gateway + selkies
(active + standby) + a Chrome app window on the seat showing `workload.html`, driven by `latency.mjs`
(headless Chromium on the mini through an `ssh -L` tunnel, key/mouse/pointer-motion -> first presented frame
showing the change, then a 15 s 60 fps animation for frame pacing).

## Settings (identical for both engines: `perf`, `ramp` and the final `resize` runs are pinned to h264 / 60 fps / 30000 kbps)

H.264 via NVENC (`encoder: h264`), 60 fps, 30000 kbps configured (admin default, CBR), seat 2556x1290 -> 2556x1440
after the client connects, `transport=websockets`, input samples n=100 per kind, 6 repetitions per engine for latency/CPU/RSS (rs 1-6, py 1-6;
py rep 3 died client-side, see below, so py has 5 valid latency runs). Reps alternate engines (rs, py, rs, py ...).
rs flags: the agent's (`--enable-sharing=false`, `--raw-pointer-motion=false`, web carrier 2.3.0-styx1).

## Method

- latency / jitter: `latency.mjs` (presented = `requestVideoFrameCallback`); jitter = std dev of the latency samples,
  frame pacing = presented-frame interval sd / stalls (>50 ms) over the 15 s animation. p50/p95 per run, pooled over runs.
- CPU % (1 core = 100) and RSS: the harness samples the selkies process group (excluding the log-timestamp bash) every
  0.5 s from `/proc` (utime+stime delta; RSS = sum of per-process RSS), windows: "load" = 10 s after `lat_start` to
  `lat_end` (input phases + animation), "anim" = the animation phase.
- cold start: harness polls `connect()` every 10 ms from `Popen` until the selkies port accepts. "first" = the two
  selkies started with the seat (active + standby), "later" = the standby respawned after a refit.
- resize recovery: the parity `resize` case pinned to H.264 60 fps (7 rounds x 3 sizes, 21 first-frame-after-reconnect times per run, 3 runs per engine, `ab3`).
- Raw data: `e2e/parity/out/{ab,ab2,ab3,ramp1-4}/` (gitignored); aggregate: `python3 parity_ab.py <dir>`; drivers `parity_ab.sh`.

## Results

reps: 9  host: 192.168.1.64

| engine | rep | input | p50 ms | p95 ms | jitter (sd) ms | miss |
|---|---|---|---|---|---|---|
| rs | 1 | key | 20.3 | 44.7 | 19.6 | 10/101 |
| rs | 1 | mouse | 34.0 | 41.9 | 13.1 | 4/101 |
| rs | 1 | motion | 34.2 | 41.8 | 33.4 | 9/102 |
| rs | 2 | key | 25.1 | 32.5 | 5.0 | 1/101 |
| rs | 2 | mouse | 30.9 | 39.1 | 5.1 | 0/101 |
| rs | 2 | motion | 16.4 | 33.2 | 8.1 | 0/102 |
| rs | 3 | key | 43.2 | 616.7 | 308.8 | 13/101 |
| rs | 3 | mouse | 59.0 | 586.6 | 191.3 | 6/101 |
| rs | 3 | motion | 57.6 | 677.7 | 207.5 | 11/102 |
| rs | 4 | key | 41.7 | 602.6 | 777.7 | 9/101 |
| rs | 4 | mouse | 58.7 | 704.5 | 828.6 | 13/101 |
| rs | 4 | motion | 55.8 | 608.2 | 183.8 | 9/102 |
| rs | 5 | key | 18.4 | 29.4 | 21.6 | 8/101 |
| rs | 5 | mouse | 32.0 | 45.2 | 22.2 | 7/101 |
| rs | 5 | motion | 32.7 | 40.5 | 21.5 | 13/102 |
| rs | 6 | key | 42.4 | 642.5 | 213.5 | 8/101 |
| rs | 6 | mouse | 58.1 | 577.2 | 176.7 | 8/101 |
| rs | 6 | motion | 58.4 | 651.1 | 240.0 | 14/102 |
| py | 1 | key | 21.4 | 29.3 | 18.5 | 10/101 |
| py | 1 | mouse | 35.0 | 66.2 | 25.5 | 8/101 |
| py | 1 | motion | 33.1 | 41.6 | 16.5 | 11/102 |
| py | 2 | key | 42.0 | 685.7 | 209.5 | 8/101 |
| py | 2 | mouse | 56.7 | 599.6 | 173.0 | 5/101 |
| py | 2 | motion | 55.4 | 570.9 | 176.0 | 16/102 |
| py | 4 | key | 43.4 | 490.7 | 156.9 | 10/101 |
| py | 4 | mouse | 57.5 | 439.6 | 160.1 | 11/101 |
| py | 4 | motion | 54.4 | 537.9 | 173.6 | 10/102 |
| py | 5 | key | 42.6 | 445.6 | 136.2 | 11/101 |
| py | 5 | mouse | 59.1 | 753.9 | 819.5 | 9/101 |
| py | 5 | motion | 57.5 | 585.4 | 192.9 | 10/102 |
| py | 6 | key | 42.5 | 575.5 | 185.8 | 9/101 |
| py | 6 | mouse | 59.6 | 649.3 | 794.7 | 10/101 |
| py | 6 | motion | 57.7 | 760.8 | 241.4 | 8/102 |

| engine | input | pooled n | pooled p50 | pooled p95 | median-of-reps p50 | median-of-reps p95 |
|---|---|---|---|---|---|---|
| rs | key | 551 | 32.5 | 540.5 | 33.4 | 323.6 |
| rs | mouse | 562 | 44.4 | 502.0 | 46.0 | 311.2 |
| rs | motion | 544 | 47.0 | 474.8 | 45.0 | 325.0 |
| py | key | 452 | 40.6 | 477.6 | 42.5 | 490.7 |
| py | mouse | 457 | 55.8 | 624.7 | 57.5 | 599.6 |
| py | motion | 445 | 53.9 | 571.5 | 55.4 | 570.9 |

Runs split by mode (the runs fall in two groups: key p95 < 100 ms = fast, else slow); median of per-run values:

| engine | mode | runs | key p50 | key p95 | mouse p50 | mouse p95 | motion p50 | motion p95 |
|---|---|---|---|---|---|---|---|---|
| rs | fast | 3 | 20.3 | 32.5 | 32.0 | 41.9 | 32.7 | 40.5 |
| rs | slow | 3 | 42.4 | 616.7 | 58.7 | 586.6 | 57.6 | 651.1 |
| py | fast | 1 | 21.4 | 29.3 | 35.0 | 66.2 | 33.1 | 41.6 |
| py | slow | 4 | 42.5 | 533.1 | 58.3 | 624.4 | 56.5 | 578.2 |

| engine | rep | fps | frame-interval sd ms | max gap ms | stalls >50 ms | CPU % load mean | CPU % anim mean | CPU % anim p95 | RSS MB anim | RSS MB max |
|---|---|---|---|---|---|---|---|---|---|---|
| rs | 1 | 60.0 | 1.363 | 33.4 | 0 | 1.3 | 3.6 | 3.9 | 371 | 371 |
| rs | 2 | 60.0 | 0.058 | 16.8 | 0 | 1.3 | 3.6 | 5.8 | 371 | 371 |
| rs | 3 | 59.9 | 0.966 | 33.4 | 0 | 1.3 | 3.6 | 5.8 | 368 | 368 |
| rs | 4 | 60.0 | 0.790 | 33.4 | 0 | 1.2 | 3.4 | 3.9 | 372 | 372 |
| rs | 5 | 60.0 | 0.056 | 16.8 | 0 | 1.3 | 3.6 | 5.8 | 370 | 370 |
| rs | 6 | 58.9 | 2.490 | 50.1 | 1 | 1.3 | 3.4 | 5.8 | 371 | 371 |
| py | 1 | 59.9 | 0.558 | 33.3 | 0 | 1.5 | 4.4 | 5.9 | 437 | 438 |
| py | 2 | 58.9 | 2.669 | 50.0 | 0 | 1.5 | 4.2 | 5.9 | 441 | 441 |
| py | 4 | 58.7 | 2.843 | 50.0 | 0 | 1.5 | 4.2 | 5.8 | 437 | 437 |
| py | 5 | 58.9 | 2.949 | 50.0 | 0 | 1.4 | 4.1 | 5.9 | 442 | 442 |
| py | 6 | 59.0 | 2.294 | 33.4 | 0 | 1.4 | 4.2 | 5.9 | 440 | 440 |

| engine | cold start first spawns s (n) | median | later spawns s (n) | median | resize recovery s (n) | median | p95 | max |
|---|---|---|---|---|---|---|---|---|
| rs | 0.58, 0.58, 0.56, 0.54, 0.57, 0.57, 0.55, 0.55, 0.55, 0.56, 0.57, 0.56 (12) | 0.56 | 0.43, 0.43, 0.45, 0.43, 0.42, 0.43 (6) | 0.43 | 63 | 0.28 | 0.33 | 0.57 |
| py | 0.78, 0.78, 0.76, 0.72, 0.77, 0.77, 0.75, 0.71, 0.78, 0.78 (10) | 0.77 | 0.60, 0.60, 0.61, 0.60, 0.60 (5) | 0.60 | 63 | 0.28 | 0.35 | 0.56 |

### rs bitrate ramp (case `ramp`: same pinned settings, rs with SELKIES_DEBUG so the 2.3 congestion-control steps are logged)

rs starts at 4000 kbps (log `starting at 4000 kbps, climbing to its target`; its `Stream settings active` line says `CBR 4000`),
probes the path while the screen is still, and steps **4000 -> 30000 kbps in one step 4-5 s after the client connects** (log
resolution 1 s; 4 runs: 5, 5, 4, 4 s). There is no intermediate 50 % / 90 % level: the step is 4000 -> 30000, so t(50 %) = t(90 %) = t(100 %).
py has no such line and runs CBR 30000 from the first frame. Time to target equals about 5 s of the 40-60 s a perf run lasts, and
the CPU/RSS windows above ("load" starts 10 s after the run's start, "anim" in the last 17 s) are entirely after the step; re-sampled
from the step on in the 4 ramp runs (debug logging on, so slightly pessimistic): CPU 2.3 % (load window), RSS 365-369 MB, animation-phase CPU 3.3-3.4 %,
the same as the non-debug runs. So the CPU/RSS rows compare at the same configured bitrate. Caveat: 30000 is a CBR cap; a mostly static
workload page does not emit 30 Mbps, so "equal bitrate" means equal rate-control setting, not equal bytes on the wire (not measured).
Image quality during the first ~5 s on rs (4 Mbps) was not compared. Reproduce: `parity_ab.sh` (case `ramp` via run.sh), `python3 parity_ab.py ramp <dirs>`.

## Gaps for the owner to accept or reject (no acceptance is claimed here)

Gate rule: rs >= py on every metric, or the gap is listed. Each item below is a gap or an unproven parity:

| # | gap | size | evidence |
|---|---|---|---|
| 1 | rs starts every session at 4000 kbps and takes 4-5 s to reach the 30000 kbps target; py is at 30000 immediately | first ~5 s of every connect at ~13 % of py's rate; effect on sharpness/first-paint not measured | `ramp` runs (4), rs congestion-control log lines; py logs show `CBR 30000` from the first settings line |
| 2 | Latency is bimodal in both engines; the engine comparison is **inconclusive at this n** | fast runs: py n=1 (rs n=3); slow runs: rs 3, py 4. p50 differences <= 3 ms but unsupported statistically | per-run table; pooled numbers (rs key p50 32.5 vs py 40.6 ms) are confounded by the mode mix |
| 3 | rs key p95 is higher in slow-mode runs | 617 vs 533 ms (+84 ms); mouse 587 vs 624, motion 651 vs 578 ms (mixed) | slow-mode table; heavy-tailed, 3 vs 4 runs |
| 4 | rs fast-mode mouse/motion p50 are ~3 ms lower, key p50 ~1 ms lower | within noise, not a claimed advantage | same table |
| 5 | rs had 1 frame-pacing stall (>50 ms gap) in 1 of 6 runs; py 0 of 5 | 1 stall of 50.1 ms max gap | pacing table |
| 6 | Mini (AMD Radeon 780M, VA-API) not measured | whole box | skipped at the owner's request |

Metrics where rs measured better or equal (not gaps): selkies CPU (anim) 3.4-3.6 % vs 4.1-4.4 % and RSS 368-372 vs 437-442 MB, **measured
after rs reached the 30000 kbps target** (see ramp); cold start spawn -> port listening 0.56 s vs 0.77 s (not spawn -> first frame);
resize recovery pinned to H.264 60 fps (3 runs x 21 per engine): median 0.28 vs 0.28 s, p95 0.33 vs 0.35, max 0.57 vs 0.56.
(The first resize runs used the agent's auto codec order, which picked AV1 on both engines here; they are superseded and not in the tables.)
Standby stays in 1.0.0 regardless (removal is a later release).

## Caveats and concerns

1. **Latency runs are bimodal for both engines.** Runs fall in a fast group (key p50 ~20 ms, p95 ~30-45 ms) and a slow one
   (key p50 ~42 ms, p95 450-700 ms, a heavy tail). rs: 3 fast / 3 slow; py: 1 fast / 4 slow. The mode is not the engine
   (both show both); suspects are the shared environment (the mini is a live workstation running the client, GAME-01's
   live seat shares the GPU; the GPU idles at 210-450 MHz; `gpu-*.txt` snapshots before each run in ab2 show 0 encoder
   sessions and 3-6 % GPU). The cause was not isolated. Because py happened to draw fewer fast runs, the pooled numbers
   (rs p50 key 32.5 vs py 40.6 ms) overstate rs; compare within a mode (table above) instead.
2. rs bitrate ramp: see gap 1 and the ramp section.
3. **Frame-interval metric is vsync-quantised** (rVFC `expectedDisplayTime`), so sd of 0.06 ms = perfect 60 Hz lock; it
   shows stalls (>50 ms gaps: rs 1 in 6 runs, py 0 in 5) but not sub-frame pacing. No server-side pacing was available on rs
   (STYX-CC ticks exist only on py), so the cc_report tick stats are 0 for rs.
4. `latency.mjs` `delivered` counters read 0 in the fullscreen seat page (bit-row probes); `sent`/`missed` are reported
   (about 5-15 % of samples miss their 3 s window on both engines, no engine pattern).
5. **py rep 3 produced no latency data**: the local Chromium died mid-run (`Target page, context or browser has been
   closed`, rc=124 after the 400 s timeout). Not retried for that rep (reps 4-6 added instead). Its resize run is included.
6. `run.sh` printed `FAILED` for rs/py perf rep 1: the harness wrote the result marker as `"pass":true` while its
   final `grep` wants `"pass": true` (fixed afterwards); both runs completed and their data is valid.
7. Mini (AMD Radeon 780M, VA-API) not measured: the brief asked for both boxes, skipped per the owner's ruling. Single GPU class only.
8. Step 0 (log regexes): `ab.py`/`soak.py` regexes use `search`, so the 2.3 `LEVEL:target:msg` prefix and the harness
   timestamp do not matter; the real 2.3 `Stream settings active` line parses (test added). `cc_report.py` gained the 2.3
   `Congestion control[..]: starting at N kbps` line (`cc_start_kbps`); the 2.3 bitrate-cut and `lost by a client` line formats
   were never produced in these runs (no impaired link), so those two regexes are unverified on rs.
9. The harness's chrome on the seat needs F11 (`latency.mjs --fullscreen`): `--kiosk` rendered a stale partial frame in the
   capture on GAME-01, and a plain window sat under the GNOME panel/dock.

## Leftover checks

Every run (12 + 6 + early debug runs) ended with `LEFTOVER []` from `stop.sh`; a final scan after the last run found no
`styx-parity` process on GAME-01 or on the mini and no mounts under the harness runtime dirs. Nothing was started on the
mini besides the client browser; `~/.local/share/styx-agent` and the live seat (wayland-70, Xwayland :0) were not touched.
