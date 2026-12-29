# Linux and Windows agents compared

What each workstation agent does today, read from the code at Linux agent 1.7.0 and Windows agent 0.4.4. Update the row when a change adds or removes a difference.

## Where they differ

| Feature | Linux | Windows | State |
|---|---|---|---|
| Engine a new enrollment gets | Our patched build where the operator put it on the server, else the stock 2.3.0 release | Our patched build | [Build it](workstations-enroll.md#server-setup) before enrolling |
| Gamepads | With our patched engine, where the operator enrolled with `--gamepads` | Yes (ViGEmBus) | By design: it [opens up the local screen](workstations-enroll.md#server-setup) |
| Microphone | GNOME seat with our patched engine; locked off elsewhere | Yes, the viewer turns it on | Locked with the stock engine: it would make the seat's sound devices the whole machine's defaults |
| Hardware codecs on AMD and Intel | What the driver reports, AV1 first | H.264 only is asked for | **Gap** on Windows |
| Display sized before the stream starts | Starts at the last size; no early report from the page | Yes | By design: measured on Linux, a window of another size shows its first picture 20 to 50 ms later than one that matches |
| Still screen sharpened after opening | Yes, with an engine that has patch `linux/0005` | Yes | Same, once that engine is installed |
| Standby engine for a fast restart | GNOME seat only | No; a lost engine is started again at once | Windows is back in under a second without one |
| Portal preview | GNOME seat only, taken every minute | Sent by the page that streams, kept after it ends | **Gap** on other seats |
| Longest session | WebRTC only | WebRTC only | Same from Windows agent 0.4.4 |
| GPU use in the portal | amdgpu only | Any card | **Gap** for NVIDIA and Intel |
| `doctor` command | Yes | Yes | Same from Windows agent 0.4.4 |
| Going back a version by hand | `rollback` command | [Install the older MSI](windows-workstations.md#go-back) over the newer | By design: the copy Windows keeps is from the last portal update, which can be far older |
| Following the viewer's size | GNOME seat; mirroring keeps the monitor's own size | Yes | By design: mirroring never resizes the user's monitor |
| Second screen | GNOME seat | With privacy mode on | Each needs a virtual monitor |
| Game mode | Pins the seat's size | The page's side only | By design: the Windows display follows the page |
| Privacy mode, local takeover, sign-in screen | No | Yes | By design: a Linux seat is a session of its own, apart from the monitor |
| Uploads | Straight to the folder | Staged, then checked against the user's rights | By design: the Windows engine runs as SYSTEM |

## The same on both

WebSocket and WebRTC transports, falling back from WebRTC to WebSockets, picking the codec, asking before a takeover, view-only viewers, idle timeout, restarting a lost engine, checking for a frame before restarting a stalled one, CPU and memory in the portal, clipboard, file transfer, audio, touch scrolling, updating itself and going back after a failed update, taking portal settings without a restart, TURN with the budget pause, compressed and cached page files, icon and title, removal.

## On neither

Webcam, printing, stream figures (rate, codec, frame rate) in the portal, reading an agent's logs from the portal.
