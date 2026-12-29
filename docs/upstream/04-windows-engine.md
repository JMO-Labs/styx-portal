# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `6e6009e2` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0005` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004`, `0013` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0006` to `0008`, `0011` rate | The rate comes back sooner after a stall or a dip, and a page that takes over opens at its own rate: at 4 Mbit/s or less, and higher only once the first frames show that its path carries it. | Yes. |
| `0009`, `0010` size | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0012` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0014` swinging path | Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0015` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0016` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0017` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |
| `0018` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0019` kept decoder | Settings that change nothing no longer close the page's decoder, which froze the picture until the next key frame. | Yes. |
| `0020` lint | A check of our own test tool. | No. |
| `0021` wide AV1 | A window a little wider than 4096 pixels stays on NVIDIA's encoder. The driver refused it, and Windows' own encoder took over at a low rate. | Yes, as selkies 1062. |
| `0022` window behind padding | Right after connecting, what is on its way to the page is limited. Padding counted as a picture there, so a large window that opened over a still screen waited about 0.5 s; it takes 0.13 s at 20 ms each way. | Yes. |
| `0023` router and relay | The engine sat on a working WebRTC path: 0.5 s through a router, 2 s through a relay. A router's path is used at once now. A relay's waits 0.5 s, or four round trips on a slow path, so that a direct one can answer first. | Yes, as selkies 1063. |
| `0024` shorter handshake | WebRTC encryption starts one round trip sooner. The step left out proves the browser's address, which the path check has done. With `0023`, a repeat open at 30 ms each way shows its picture after 0.84 s instead of 1.40 s through a router, and 1.33 s instead of 2.84 s through a relay. | Yes, as selkies 1063. |
| `0025` lost first reply | A lost first reply of the encryption handshake is sent again when the browser asks, where the engine waited a second. | Yes, as selkies 1063. |

Upstream has taken our kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), gamepad blue screen (1013), picture before the panel (1025, 1038) smaller core (1041), slow start (1050, without our `0022`), still screen (1056) and kept rate (1057, corrected on the way in: as we had it, a path that had become slower showed 20 pictures in 12 s instead of 328), and has the two stall fixes of 976 in a version of its own, so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
