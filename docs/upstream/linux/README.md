# Linux engine patches

The Linux agent's engine is built from the same source as the Windows one: selkies main at `77a9273d`,
then every patch in [`../windows`](../windows), then the ones here.

```sh
git worktree add ../styx-linux 77a9273d && cd ../styx-linux
git am <this repo>/docs/upstream/windows/*.patch <this repo>/docs/upstream/linux/*.patch
```

What each shared patch does is in [`04-windows-engine.md`](../04-windows-engine.md). The Windows-only
ones change no file a Linux build compiles.

| Patch | What it does | Upstream |
|---|---|---|
| 0001 | Holds an AMD GPU at its peak clocks while the picture moves. Off unless `PIXELFLUX_AMD_PEAK_CLOCKS=1`. | Not offered yet |
| 0002 | Carries the clipboard through Mutter where the desktop runs without X11 | Not offered yet |
| 0003 | Leaves the local speakers and microphone the machine's defaults when a viewer turns the microphone on. The agent unlocks the microphone only on an engine that has this. | Not offered yet |
| 0004 | Keeps a viewer's keyboard, mouse and pen off `/dev/uinput`, which is the local screen's seat, unless `PIXELFLUX_KERNEL_INPUT=1`. The agent opens that device for gamepads only to an engine that has this. | Not offered yet |
| 0005 | Sharpens a screen that is already still when a stream opens. Without it the first, coarse picture stays until something moves. | [#1056](https://github.com/selkies-project/selkies/pull/1056) |

Up to 2026-12-26 this folder held five patches on an older selkies. Three are upstream
([#861](https://github.com/selkies-project/selkies/pull/861), [#862](https://github.com/selkies-project/selkies/pull/862),
[#863](https://github.com/selkies-project/selkies/pull/863)); the other two are `0009` and `0010` of the shared set.
