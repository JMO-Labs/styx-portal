# Windows agent on GAME-01: stream measurements (2026-12-19)

Host: GAME-01 reimaged to Windows 11 (build 26300), RTX 4090, Ryzen 7 5800X3D. Displays: Odyssey G9
5120x1440 (primary, HDR on, SDR white 240 nits) and PX329 2560x1440. Agent 0.1.8 with the engine swapped for
a build carrying Windows patches 0001-0016 (0014: HDR desktops stream their SDR picture). Transport
websockets, gateway on :8443, client headless Chrome on this workstation (AMD 780M iGPU) on the LAN.
Raw data: the session scratchpad (`gate/raw/`), not committed.

Baseline: `RESULTS-2026-12-05-rs.md` (GAME-01 on Linux, rs engine, H.264 60 fps 30000 kbps websockets,
client headless Chromium on the mini through an ssh tunnel). Gate: Windows no worse than Linux by 10 %.

## Verdict

| Check | Linux (rs, fast runs) | Windows | Gate |
|---|---|---|---|
| Key -> presented p50 / p95 (ms) | 20.3 / 32.5 | 72.1 / 189.4 | **fail as measured** (see Latency) |
| Mouse -> presented p50 / p95 | 32.0 / 41.9 | 71.9 / 704.0 | **fail as measured** |
| Motion -> presented p50 / p95 | 32.7 / 40.5 | 70.0 / 720.3 | **fail as measured** |
| Pacing at 60 fps (interval sd, stalls) | sd 0.06 ms, 0 | 57.9-60.0 fps, sd 1.1-5.4 ms, 0 stalls | worse; see caveats |
| Engine CPU, idle-ish desktop | 3.4-3.6 % (anim) | 1.7 % of a core (latency runs); 5-7 % at 120 fps AV1 | pass |
| Engine memory | RSS ~370 MB | working set 113-143 MB, private 470-580 MB | comparable (different meters) |
| Cold start (page load -> first frame) | 0.56 s | 0.42 s (service restart -> frame 2.07 s, ~1 s of it ssh) | pass |
| Resize -> first frame at new size | 0.28 s | 0.60-0.68 s median (virtual display) | fail (2.2x) |

## Latency

`latency.mjs --n=100 --vw=1816 --vh=510` (the client's aspect matches the 32:9 desktop; a 16:9 viewport
letterboxes and every probe point misses), 3 reps, H.264 60 fps 30000 kbps, 4096x1152 encode (NVENC H.264
caps a side at 4096; the 5120x1440 desktop is scaled).

| Rep | Key p50/p95 | Mouse p50/p95 | Motion p50/p95 | Misses k/m/mo | Pacing |
|---|---|---|---|---|---|
| r1 | 73.7 / 186.1 | 71.4 / 538.7 | 70.8 / 602.3 | 4 / 13 / 8 | 59.7 fps, sd 1.11 |
| r2 | 71.6 / 101.2 | 71.8 / 703.8 | 70.2 / 727.4 | 4 / 9 / 8 | 57.9 fps, sd 3.53 |
| r3 | 71.1 / 238.3 | 72.1 / 675.9 | 69.0 / 720.7 | 3 / 8 / 10 | 60.0 fps, sd 5.39 |

Every event was delivered (sent = delivered). Where the time goes (medians, new `recv` stamp: when the
matched frame's bytes reached `VideoDecoder.decode`):

| | t0 -> recv (network, injection, app, capture, encode) | recv -> decoded | decoded -> presented |
|---|---|---|---|
| key | 29.2 | 16.4 | 25.9 |
| mouse | 28.6 | 16.0 | 26.6 |
| motion | 27.7 | 15.3 | 26.1 |

Ruled out (n=30 each, key/mouse/motion p50 within 3 ms of the reps above): the engine without the HDR
patch (FP16 duplication and shader off), 120 fps instead of 60, the earlier 2560x720 viewport (n=300, 70.7 /
71.3 / 68.3).

Reading: the host's share is ~28 ms. About 42 ms is the client decoding a 4096x1152 H.264 stream in
software-composited headless Chrome on an iGPU and presenting it, a client the Linux baseline did not use
(the mini, smaller frames). The gate compares different clients and frame sizes, so it is not a
like-for-like verdict. Next: repeat on the Linux baseline's client and at an equal encode size, or record
the Linux host's `t0 -> recv` with the same stamp.

The p95 tails (500-700 ms on mouse and motion) match the Linux "slow mode" runs (587-651 ms). Their cause is
unisolated on both systems.

## 120 fps soak

`soak.mjs soak120-av1 600`: encoder auto (NVENC AV1), 120 fps, Edge kiosk drawing a WebGL raymarch
(`gpuload.html?iters=400&passes=3`, 4090 at ~280 W).

| Frames | Avg fps | Interval sd | 10 s windows min / median | Starved windows | Gaps > 50 ms (max) |
|---|---|---|---|---|---|
| 71619 | 118.92 | 3.76 ms | 110.2 / 119.8 | 0 | 5 (417.6 ms) |

Engine CPU 4.3-7.5 % of a core; working set 142.5 MB and private 498.3 MB flat for 10 minutes (no
growth). NVENC 117-122 fps, encoder utilization 38-44 %.

## Cold start and resize

Cold start (`cold.mjs`, 5 reps): `Restart-Service StyxAgent` 1.46-1.51 s; gateway answering 1.47-1.51 s;
page load -> first decoded frame 0.41-0.43 s; restart -> frame 2.06-2.10 s.

Resize (`resize.mjs`, privacy mode, so the Parsec virtual display is the only output and follows the
client): 1280x720 / 1600x900 / 1920x1080 x 7 rounds. Two runs (original engine and HDR build): 42/42,
medians 636-693 / 580-621 / 595-616 ms. A first run lost the last round (3 of 21: no frame at the new size,
duplication failing with E_FAIL until the client left); not reproduced in 42 further resizes or a 90 s
locked hold.

Physical monitors cannot be resized: the engine keeps their mode and logs that it clamps to it.

## Privacy mode (physical monitors)

- Streaming: the only output is the virtual display (`DISPLAY5 1920x1080 dyn=true`); both physical
  monitors are detached.
- Client gone: the workstation locks (LogonUI up), then the saved layout is replayed.
- Service killed mid-stream: the service restarts, logs `a privacy session was interrupted; locking and
  restoring displays`, and the still-connected client keeps streaming.
- The lock screen and the password prompt stream through the virtual display; remote mouse and keyboard
  reach them (Space raised the prompt).
- **Caveat:** the Odyssey G9 drops off DisplayPort in deep standby once it is detached, so the replayed
  layout comes back with the PX329 alone. Windows reapplies the saved layout when the monitor reappears.
  Reconnecting the G9 needs the monitor itself (power button, or its standby setting off).

## Caveats

- The client differs from the baseline's (above). The baseline was measured with Linux on the same
  hardware, which is no longer installed, so it cannot be rerun.
- The view-only harness (`g01w/lib2.mjs`) blocks the client's `SETTINGS` message, and the server then
  waits ~14.7 s for it before the first frame. The cold-start and privacy figures above use a client that
  sends everything.
