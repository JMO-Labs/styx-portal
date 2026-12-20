# Windows workstation: ask-then-take-over for a second device

**Goal:** a second device connecting while another streams sees "In use on <device> — Take over / Watch"; Take over moves the stream to it, the old device sees "Moved to another device — Take back".

**Architecture:** gateway (Rust, `agent-rs/crates/styx-core/src/gateway`) plus one page shim; no engine patch. The engine already lets the newest controller supersede the old one and resize to it (`--enable-sharing=false`).

**Decided by the user:** ask then take over; resolution follows the controlling device.

## Facts (verified)
- `ws.rs:107-120`: a new vid is refused with `BUSY_CODE` 4003 "superseded: in use on another device" when `viewers.busy()` (another non-shared vid with a live socket had input within `cfg.hold()`); `role=viewer` (`is_shared`) skips it.
- `webrtc.rs:~168-180`: same refusal in signaling, no viewer exemption, attaches as not shared. The WebRTC page treats 4003 as retryable, so it reconnects in a loop (bug).
- Identity is `styx_vid` only (`viewers.rs` `split_vid`, `Rec` at `viewers.rs:50`); no device label.
- Old page close handling: WS page stops reconnecting on a close reason containing "superseded"; WebRTC page stops on 4000/4001.
- Engine limits: >3 takeovers in 5 s refuses with 4000; two connects from 127.0.0.1 within 500 ms get 4029.
- Shims live in `agent/shim_*.js`, injected by `gateway/index.rs` (order test in `index.rs` tests).

## Tasks

### 1. Device label + busy reason (gateway)
- `Rec` gets `label: String`. Label = query param `styx_dev` (shim-supplied, sanitized: ASCII letters, digits, space, `-`, `.`; max 32 chars) else derived from `User-Agent` (`iPhone`, `iPad`, `Android`, `Windows`, `Mac`, `Linux`, else `another device`).
- Busy refusal reason becomes `busy:<label of the busy vid>` (keep code 4003; reason < 123 bytes). Add `Viewers::busy_label(...) -> Option<String>` returning the busy vid's label.
- Tests in `viewers.rs`: label sanitizing; `busy_label` returns the active vid's label.

### 2. Take over (gateway)
- Query `styx_takeover=1` skips the busy check in both `ws.rs` and `webrtc.rs`.
- Before connecting upstream, close every downstream socket of the other non-shared vids with code 4004, reason `moved:<new label>`. Needs a per-vid set of cancel senders in `Viewers` (or the gateway runtime) that the socket tasks select on, then send the close frame themselves.
- Apply the takeover only after a short guard: if a takeover happened < 1.5 s ago, refuse with 4003 `busy:<label>` (stays inside the engine's 3-in-5 s limit).
- WebRTC signaling gets the `is_shared` viewer exemption so Watch works there.
- Tests: takeover skips busy; old vid's sockets receive 4004 with the new label; rapid second takeover refused.

### 3. Page shim `agent/shim_takeover.js`
- Wraps the WebSocket constructor the same way the other shims do (see `shim_refit.js`); adds `styx_dev=<short platform label>` to the gateway URLs it opens.
- On close 4003 with reason `busy:X`: stop the page's reconnect (replace `onclose`/`onerror` before the page sees them), show an overlay "In use on X" with buttons **Take over** (reload with `styx_takeover=1` added to the page URL, which the shim forwards on its sockets) and **Watch** (reload with `role=viewer`).
- On close 4004 with reason `moved:X`: same suppression; overlay "Moved to X" with **Take back** (reload with `styx_takeover=1`).
- Overlay: centered card, matches existing shim styling (look at `shim_idle.js` overlay), keyboard and touch accessible, no external assets.
- Inject in `index.rs` before the refit/webrtc shims; update the order test and `docs/build/agent-contract.md` shim table.

### 4. Verify
- `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p styx-core --all-features` in `agent-rs`.
- Commit: `feat(agent): ask before a second device takes over a Windows stream` with the repo's commit trailer.

## Review focus
- WebRTC page must not loop on 4003 any more.
- A shared viewer (`role=viewer`) must never be closed by a takeover.
- Privacy mode must not end during a handover (connection count never hits 0 — keep the new socket's registration before closing the old ones).
- Same device reloading (same `styx_vid`) is never "busy" against itself.
