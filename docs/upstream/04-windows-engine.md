# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `77a9273d` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0005` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004`, `0013` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0006` to `0008`, `0011` rate | The rate comes back sooner after a stall or a dip, and a page that takes over opens at its own rate. | Yes. |
| `0009`, `0010` size | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0012` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0014` swinging path | Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0015` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0016` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0017` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |
| `0018` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0019` slow start | The path to a page is opened by what the page has counted, so a 200 kbit/s link is not handed 40 s of video before the first ack. Never without `0022` to `0024`. | Yes, as selkies 1050. |
| `0020` kept decoder | Settings that change nothing no longer close the page's decoder, which froze the picture until the next key frame. | Yes. |
| `0021` lint | A check of our own test tool. | No. |
| `0022` to `0024` slow start, corrected | With `0019` alone, a large window that opened over a still screen in the first ten seconds came up to a second late, on fast links too. One frame of any size now goes when no other is on its way, padding does not count as one, and frames left out meanwhile are not read as a full path. | With `0019`, offered as selkies 1050. Upstream's own version replaces all four. |
| `0025` kept rate | A returning browser opens at the bitrate it last held even if the first picture goes out before the network answered. Without it most opens over a real network start at 4 Mbit/s. | Yes, as selkies 1057. |

Upstream has taken our kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), gamepad blue screen (1013), picture before the panel (1025, 1038) and smaller core (1041), and has the two stall fixes of 976 in a version of its own, so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
