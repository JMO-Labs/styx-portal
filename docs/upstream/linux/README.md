# Linux engine patches

Changes to selkies 2.3.0 that the Linux agent uses and that are not upstream yet.
The bitrate fixes shared with Windows are in [`../windows`](../windows).

| Patch | Applies to | What it does |
|---|---|---|
| 0001 | engine source | A resize sizes the seat's virtual monitor over the open stream (`PIXELFLUX_SIZE_HOST_MONITOR=1`) |
| 0002 | web client | Asks for a resize after 250 ms; streams wider than 4096 where the codec allows |
