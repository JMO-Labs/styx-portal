# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `ac3d326b` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0005` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004`, `0011` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0006`, `0009`, `0012` rate | The stream climbs back out of a dip to what the path carried before it, and a page that takes over opens at its own rate: at 4 Mbit/s or less, and higher only once the first frames show that its path carries it. Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0007`, `0008` size | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0010` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0013` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0014` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0015` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |
| `0016` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0017` kept decoder | Settings that change nothing no longer close the page's decoder, which froze the picture until the next key frame. | Yes. |
| `0018`, `0019`, `0020` WebRTC opens | The picture comes over the path the page's encryption came in on, before ICE selects one, and the page asks for its session and its relay sooner. Through coturn on the test VM Chrome shows the picture after 0.66 s instead of 1.00 (60 ms there and back) and 1.92 s instead of 2.79 (200 ms); Firefox 1.01 instead of 1.07 and 2.55 instead of 2.75. | Offered in 1129 and 1130. |
| `0021`, `0022` WebRTC opens | The page opens its signaling socket while it asks for the ICE servers, and asks for those while its client still loads; the server holds a socket that comes while it starts. In Chrome, medians: direct 552 to 499 ms at 60 ms round trip and 1477 to 1258 ms at 200 ms; through coturn 656 to 590 ms and 1927 to 1722 ms. | Yes, once 1130 is merged. |
| `0023` lint | A check of our own test tool. | No. |
| `0024` size after the answer | The screen takes the page's size once its answer starts the picture, and not before the offer. The agent lets the offer pass while the private display is switched on and holds the page's answer until it is, so nothing is sized, captured or typed before. Medians of first opens on the test VM at 60 ms round trip: 1.20 to 1.10 s; at 200 ms 1.79 to 1.73 s. | Yes. |

Upstream has taken our early capture (1087), no media for a page that is gone (1088), wide AV1 windows on NVIDIA (1062, tested on Direct3D in 1084), faster WebRTC opens (1063), large windows behind padding (1065), a display about to sleep (1067), kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), gamepad blue screen (1013), picture before the panel (1025, 1038) smaller core (1041), slow start (1050), still screen (1056) and kept rate (1057, corrected on the way in: as we had it, a path that had become slower showed 20 pictures in 12 s instead of 328), and has the two stall fixes of 976 in a version of its own, so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

Our patch that restored the rate a stall had cut was dropped at `ab56d462`: upstream now asks the path what it carries after a queue cut the rate. `0006` and `0012` are offered upstream in 1114 and are here as they stand there, with the maintainer's mends to the hold. Measured against upstream without them, six runs of two minutes each on the test VM over WebRTC: on a path whose rate swings, 4.3 s frozen instead of 6.6 and a third fewer lost packets, at 7.3 Mbit/s instead of 8.1; on one that drops from 16 to 3 Mbit/s again and again, 11.0 s instead of 13.8. The age of the picture did not differ.

A third rate patch, which released a deep WebRTC brake early, was in agents 0.3.4 to 0.4.13 and is gone: measured alone upstream it about doubled the age of the picture on such paths (95th percentile). Count the age as well as the frozen time when judging a rate change.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
