# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `edbf31cc` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0006` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. | Yes. |
| `0004` size of a kept capture | A WebSockets page that grew kept a picture no larger than its first: the running capture was never told the new size. | Yes, a bug of upstream's own. |
| `0005`, `0014` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0007` to `0009`, `0012` rate | The rate comes back sooner after a stall or a dip, and a page that takes over opens at its own rate. | Yes. |
| `0010`, `0011` | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0013` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0015` clipboard | A copy made while Windows holds the clipboard shut, as the lock screen does, is made up once it opens, both ways. | Yes. |
| `0016`, `0020` black first picture | A desktop that is black because Windows has not drawn it yet is no first picture for 1.5 s: no black flash when a capture restarts, no second of black on a first connect. Once the stream has shown a picture, a capture that opens again waits 0.25 s. | Yes. |
| `0017` swinging path | Where cuts land far apart within 30 s, the climb holds under the lower rate instead of overrunning it again and again. | Yes. |
| `0018`, `0019` stalls over WebSockets | Frames left out while a lost segment held the path are no queue once it has room, so a stall cuts nothing; a cut that cleared a full path is not taken back. | Yes. |
| `0021` WebTransport | Not offered by an engine on the loopback, which no page's UDP reaches. | Yes. |
| `0022` pointer in the picture | A page that asked for the pointer painted into the picture, as a phone does, ends that request with its socket; the next page saw two pointers. | Merged, with `0025` (selkies PR 980). |
| `0023` first picture | One log line per capture says how long its first picture took. | Maybe. |
| `0024` quiet stream's cut | Corrects `0019`: a cut is kept or taken back by what the encoder made, frames left out included. `0019` alone kept the cut of a quiet desktop. | Yes, with `0019` (selkies PR 976). |
| `0025` every page's cursor request | Completes `0022`: the cursor stays while any page asks for it, and `p,1` counts as asking. Our page sends both messages; upstream's newer one sends `p,1` alone on a Windows desktop. | Merged, with `0022`. |
| `0026` dead WebRTC path | A path that gave packets steadily and then nothing for 3 s, while the server answers a request, is replaced at once: 3.5 s without a picture instead of 7 to 8. | Sent (selkies PR 988). |
| `0027` dead WebSocket | On a path that was steady for 8 s, four silent seconds have the page try a second socket. Refused at once, the network is up and the first one's path is dead: about 4 s without a picture instead of 6. | Yes. |
| `0028` very slow links | At 200 kbit/s the page dropped a working connection 8 s in, and the server another 25 s in. The first picture now goes in pieces, and what the page counts is progress to the server. | Yes. |

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.

After moving the patches to a newer upstream, type-check the page (`npx tsc -b` in `web/selkies-web-core`; the bundler does not) and compare every line the old patches added with the new tree. A conflict settled by taking one whole side drops the hunks around it without a word.
