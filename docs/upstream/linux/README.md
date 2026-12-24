# Linux engine patches

Changes to selkies that the Linux agent's engine is built with and that are not upstream yet.
They apply in order to selkies main at `246da556`. Windows has its own set in [`../windows`](../windows).

| Patch | Applies to | What it does | Upstream |
|---|---|---|---|
| 0001 | engine | A resize sizes the seat's virtual monitor over the open stream (`PIXELFLUX_SIZE_HOST_MONITOR=1`) | Held back: needs a proper setting |
| 0002 | web client | Asks for a resize after 250 ms; streams wider than 4096 where the codec allows | Not offered yet |
| 0003 | engine | Sharpens a still screen captured from a host compositor | [#862](https://github.com/selkies-project/selkies/pull/862) |
| 0004 | engine | Measures the path by pings the page answers | [#861](https://github.com/selkies-project/selkies/pull/861), [#863](https://github.com/selkies-project/selkies/pull/863) |
| 0005 | engine | Review findings on the three upstream contributions | in the same three |
