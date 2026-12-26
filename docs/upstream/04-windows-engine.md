# Windows engine patches

`docs/upstream/windows/*.patch` go on selkies-project/selkies main at `e0de415d` (pinned in `scripts/build_selkies_windows.sh`). Up to agent 0.1.87 this was 89 patches on an older Windows branch; upstream has since brought its own Windows engine, built on the pipeline Linux uses, and most of ours became part of it or unnecessary.

| Patch | What it does | For upstream? |
|---|---|---|
| `0001`, `0003`, `0006` lock screen | Our engine runs as SYSTEM. Capture and input follow the desktop Windows shows, the lock screen and prompts for administrator rights included, but only where the agent sets `PIXELFLUX_SECURE_DESKTOP=true`. Upstream uses a helper process instead. | No, while the agent runs the engine as SYSTEM. |
| `0002` finger and socket path | The server draws the pointer for a finger, and a page ends a WebSocket whose path died. Also carries the browser side of upstream PR 876. | Partly offered (876). |
| `0004` size of a kept capture | A WebSockets page that grew kept a picture no larger than its first: the running capture was never told the new size. | Yes, a bug of upstream's own. |
| `0005`, `0015` Styx display | Resizes the StyxVDA display to the page's exact size and sets its scale. | No, our driver. |
| `0007` cut path | Server side of upstream PR 876. | Offered. |
| `0008` to `0010`, `0013` rate | The rate comes back sooner after a stall or a dip, and a page that takes over opens at its own rate. | Yes. |
| `0011`, `0012` | Stream size by codec, sooner after a resize; host monitor sizing on Wayland (no effect on Windows). | Yes. |
| `0014` Origin | The virtual display route takes the Origin check its siblings have. | Yes. |
| `0016` clipboard | A copy made while Windows holds the clipboard shut, as the lock screen does, is made up once it opens, both ways. | Yes. |

The agent also passes `--gamepad-driver=vigembus`: upstream uses ViGEmBus only where it is named.
