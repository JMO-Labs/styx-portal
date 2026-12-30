# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `b069c630` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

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
| `0021` early capture | The capture and its encoder open as the page answers, not once it is connected. The first open after a start shows its picture about 6 ms after connecting, where it took 0.09 s (relay) to 0.18 s (router) on the test VM. | Yes. |
| `0022` no media for nobody | A page that left while its capture was starting could leave it running with nobody watching, and a start that waited for the page's size could reopen a capture the service had just closed. | Yes. |

Upstream has taken our wide AV1 windows on NVIDIA (1062), faster WebRTC opens (1063), large windows behind padding (1065), a display about to sleep (1067), kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), gamepad blue screen (1013), picture before the panel (1025, 1038) smaller core (1041), slow start (1050, without our `0022`), still screen (1056) and kept rate (1057, corrected on the way in: as we had it, a path that had become slower showed 20 pictures in 12 s instead of 328), and has the two stall fixes of 976 in a version of its own, so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
