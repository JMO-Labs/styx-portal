# agent-rs

Rust workstation agent (Windows first). Design: `docs/superpowers/specs/2026-12-18-windows-agent-design.md`.

`enroll.ps1` here is served to Windows hosts at `/api/enroll/script.ps1`.

## Layout

- `crates/styx-core`: OS-neutral core (config, platform seams, portal client, gateway, supervisor, updater).
- `bins/styx-agent`: the `styx-agent` binary (`run`, `status`, `update`).

```bash
cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-features
```
