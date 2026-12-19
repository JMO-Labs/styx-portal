# Windows game mode: native virtual-display modes — Implementation Plan

**Goal:** When a client goes fullscreen (game mode) on a screen whose size the Parsec virtual display
does not offer, remember that size as a Parsec custom mode so the next stream gets it natively.

**Architecture:** The gateway's `POST /styx/gamemode {active,w,h,dpr}` calls a new
`Platform::game_mode` hook. Windows stores a non-preset size in Parsec's custom-mode registry slots
(`HKLM\SOFTWARE\Parsec\vdd\0..4`, DWORDs `width`, `height`, `hz`). The driver reads them only at
adapter init, so a pending marker makes privacy mode restart the Parsec adapter (SetupAPI
`DIF_PROPERTYCHANGE`/`DICS_PROPCHANGE`, i.e. `devcon restart`) at the next stream start, before it
plugs a display. Mid-stream nothing restarts: the current stream keeps the nearest mode.

**Tech:** Rust, `windows` 0.62 (styx-win already has `Win32_System_Registry`,
`Win32_Devices_DeviceAndDriverInstallation`).

## Global constraints
- Files < 500 lines. `cargo fmt`, `clippy --all-targets --all-features -D warnings`, `cargo test --all-features` clean on Linux.
- styx-win Win32 code is `#[cfg(windows)]`; pure logic must be unit-testable on Linux (put it in a non-cfg'd module or `#[cfg(test)]`-reachable fn).
- No registry path or device id from config or the network: constants only.
- Semantic commits with the trailer lines the repo uses. Commit locally; do NOT push.

---

### Task 1: core hook

**Files:** `agent-rs/crates/styx-core/src/platform.rs`, `agent-rs/crates/styx-core/src/gateway/misc.rs`,
`agent-rs/crates/styx-core/src/gateway/server.rs:253`, `agent-rs/crates/styx-core/src/testing.rs`.

- Add to `Platform`: `fn game_mode(&self, _active: bool, _size: (u32, u32)) {}` (default no-op; doc:
  "Client entered/left fullscreen game mode at `size` physical pixels").
- `misc::gamemode(sh: Arc<Shared> /* whatever type `files::serve` takes */, req)`: after `size_ok`,
  compute `(round(w*dpr), round(h*dpr))` (dpr default 1) and call `sh.platform.game_mode(active, size)`
  inside `tokio::task::spawn_blocking` (don't await-block the response on registry I/O: spawn and
  return 204). `active` = `d["active"] == true`. Diag bodies and bad sizes call nothing.
- `FakePlatform` records calls (`Mutex<Vec<(bool,(u32,u32))>>` + accessor).
- Test `gamemode_reports_the_physical_size_to_the_platform`: POST `{active:true,w:1512,h:982,dpr:2}`
  → 204 and the fake saw `(true,(3024,1964))`; a `{diag:{}}` body → no call; `{w:0,...}` → 400, no call.
  Follow how existing gateway tests build a request (grep `gamemode` / `misc` tests).

### Task 2: Parsec custom modes (pure logic)

**File:** create `agent-rs/crates/styx-win/src/parsec_modes.rs` (logic part not cfg'd; declare in `lib.rs`
without `#[cfg(windows)]`, put the Win32 part in a `#[cfg(windows)] mod win` inside it).

- `pub const PRESETS: [(u32, u32); 27]` — exactly: 4096x2160, 3840x2160, 3840x1600, 3840x1080,
  3440x1440, 3240x2160, 3200x1800, 3000x2000, 2880x1800, 2880x1620, 2736x1824, 2560x1600, 2560x1440,
  2560x1080, 2496x1664, 2256x1504, 2048x1152, 1920x1200, 1920x1080, 1800x1200, 1680x1050, 1600x1200,
  1600x900, 1440x900, 1366x768, 1280x800, 1280x720.
- `pub const SLOTS: usize = 5;`
- `pub fn next_slots(current: &[(u32, u32)], want: (u32, u32)) -> Option<Vec<(u32, u32)>>`:
  `None` if `want` is in `PRESETS` or `current`, or either side is < 640 or > 8192; else
  `Some([want] + current)` truncated to `SLOTS` (most recent first).
- Tests: preset → None; already present → None; new → front; sixth evicts the oldest; 100x100 → None.

### Task 3: Parsec custom modes (Windows)

Same file, `#[cfg(windows)]`:
- `fn read_slots() -> Vec<(u32,u32)>`: `RegGetValueW(HKEY_LOCAL_MACHINE, "SOFTWARE\\Parsec\\vdd\\<i>", "width"/"height", RRF_RT_REG_DWORD)` for i in 0..5, skipping missing/invalid.
- `fn write_slots(slots: &[(u32,u32)], hz: u32) -> io::Result<()>`: `RegCreateKeyExW` (KEY_WOW64_64KEY|KEY_SET_VALUE) each `vdd\<i>`, `RegSetValueExW` REG_DWORD width/height/hz; `RegDeleteTreeW` slots ≥ len.
- `pub fn remember(size: (u32,u32), hz: u32, pending: &Path) -> bool`: `next_slots(&read_slots(), size)`; if Some → `write_slots`, create the `pending` marker file, log `info!("parsec custom mode {w}x{h}@{hz} saved; applies at the next stream")`, true.
- `pub fn restart_adapter_if_pending(pending: &Path)`: if the marker exists: `SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, None, None, DIGCF_PRESENT)`, enumerate `SetupDiEnumDeviceInfo`, read `SPDRP_HARDWAREID` (REG_MULTI_SZ) and match `Root\Parsec\VDA` case-insensitively; for the match `SetupDiSetClassInstallParamsW` with `SP_PROPCHANGE_PARAMS { ClassInstallHeader{cbSize, InstallFunction: DIF_PROPERTYCHANGE}, StateChange: DICS_PROPCHANGE, Scope: DICS_FLAG_CONFIGSPECIFIC, HwProfile: 0 }` then `SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set, &devinfo)`; destroy the list; remove the marker whatever happened (log failure, never retry in a loop); then sleep 2 s for the adapter to come back. Add the needed `windows` features to `crates/styx-win/Cargo.toml` only if missing.
- `#[test] #[ignore = "needs Parsec VDD and admin"] fn adapter_restarts()` calling it with a temp marker.

### Task 4: wire Windows

**Files:** `agent-rs/crates/styx-win/src/platform.rs`, `agent-rs/crates/styx-win/src/privacy.rs:190`.
- Marker path: `state_dir().join("parsec-modes-pending")`.
- `WinPlatform` gets `framerate: AtomicU32` (default 60), set in `apply_settings` from `settings["framerate"]` (number or numeric string), clamped 30..=240.
- `fn game_mode(&self, active, size)`: if `active`, `parsec_modes::remember(size, framerate.max(60), &marker)`.
- In `Privacy::blank_displays`, before `Vdd::open()`: `crate::parsec_modes::restart_adapter_if_pending(&marker)` (privacy already knows the state dir; pass it the same way it finds other state-dir files).
- Docs: one bullet in `docs/operate/windows-workstations.md` ("Game mode and native modes": presets list summary, 5 learned sizes, applies from the next stream, how to clear: delete `HKLM\SOFTWARE\Parsec\vdd`).

### Done
Linux gate green; report what could not be compiled (Windows-only code compiles in CI's windows-latest job, not locally).
