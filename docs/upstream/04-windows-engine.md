# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `fe521ed4` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0005` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004`, `0012` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0006`, `0007`, `0010`, `0013` rate | WebRTC ends a deep brake once the path reads clear. WebSockets climb back out of a dip to what the path carried before it, and a page that takes over opens at its own rate: at 4 Mbit/s or less, and higher only once the first frames show that its path carries it. Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0008`, `0009` size | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0011` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0014` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0015` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0016` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |
| `0017` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0018` kept decoder | Settings that change nothing no longer close the page's decoder, which froze the picture until the next key frame. | Yes. |
| `0019` lint | A check of our own test tool. | No. |

Upstream has taken our early capture (1087), no media for a page that is gone (1088), wide AV1 windows on NVIDIA (1062, tested on Direct3D in 1084), faster WebRTC opens (1063), large windows behind padding (1065), a display about to sleep (1067), kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), gamepad blue screen (1013), picture before the panel (1025, 1038) smaller core (1041), slow start (1050), still screen (1056) and kept rate (1057, corrected on the way in: as we had it, a path that had become slower showed 20 pictures in 12 s instead of 328), and has the two stall fixes of 976 in a version of its own, so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

Our patch that restored the rate a stall had cut was dropped at `ab56d462`: upstream now asks the path what it carries after a queue cut the rate. `0006`, `0007` and `0013` were measured against that upstream alone, three runs each on the test VM. Over WebRTC on a path whose rate swings they gave 10 to 11 freezes in two minutes where upstream alone gave 15 to 21, 3.4 to 4.0 s frozen instead of 6.7 to 7.5, and about a third fewer lost packets, at 7.1 Mbit/s instead of 8.4. Over WebSockets the two did about the same. Each alone gives little of this, so keep them together; they are offered upstream in 1114.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
