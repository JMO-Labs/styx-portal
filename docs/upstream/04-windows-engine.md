# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `4425ced1` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0005` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004`, `0013` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0006` to `0008`, `0011` rate | The rate comes back sooner after a stall or a dip, and a page that takes over opens at its own rate. | Yes. |
| `0009`, `0010` size | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0012` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0014` swinging path | Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0015`, `0019` stalls over WebSockets | Frames left out while a lost segment held the path are no queue once it has room, so a stall cuts nothing; a cut that cleared a full path is not taken back. | Sent (selkies PR 976); upstream is writing its own version, since ours loses half its frames behind a hard 6 Mbit/s cap. |
| `0016` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0017` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0018` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |
| `0020` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0021` slow start | The path to a page is opened by what the page has counted, so a 200 kbit/s link is not handed 40 s of video before the first ack. | Yes. |
| `0022` kept decoder | Settings that change nothing no longer close the page's decoder, which froze the picture until the next key frame. | Yes. |
| `0023` gamepad blue screen | The ViGEmBus driver is not asked to wait for a new controller: one that goes during that wait takes Windows down with a blue screen. | Taken (selkies PR 1013). |
| `0024` lint | A check of our own test tool. | No. |
| `0025` picture first | The page asks for the dashboard once the stream shows, so on a slow link the picture does not wait for the panel: 29 s to 12 s at 200 kbit/s. | Taken (selkies PR 1025). |
| `0026` strict policy | The core asks for the panel as well, where a proxy's policy refuses the scripts in the page. | Theirs (4bc718d79). |
| `0027` panel in turn | On a link under about 1 Mbit/s the panel's scripts come one after another, so the stream keeps more of it: the longest pause at 200 kbit/s falls from 1.6-2.5 s to 1.0-1.3 s. | Taken (selkies PR 1038). |
| `0028` smaller core | The core's workers no longer carry their modules' comments: 212 KB gzipped for 223 KB, so the first picture comes 0.4 s sooner at 200 kbit/s. | Taken (selkies PR 1041). |

Upstream has taken our kept capture size (957), shut clipboard (958), composited cursor (980), black first picture (981) and dead WebRTC path (988), so they are patches no more. The base holds the fixes of the 2.3.2 security release (GHSA-jw9g-cp92-g9m6).

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
