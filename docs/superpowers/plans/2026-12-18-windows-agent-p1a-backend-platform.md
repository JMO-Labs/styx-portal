# Windows Agent P1a: Portal Platform Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Teach the portal that a workstation is `linux` or `windows`, so a Rust
Windows agent can enroll, heartbeat, get Windows-appropriate settings and updates,
and show correctly in the UI, with Linux behaviour unchanged.

**Architecture:** One new `platform` column (default `linux`) carried from
register → model → API → UI. Version, update manifest, enroll/update commands and
stream settings branch on it. Windows files (MSI, version file, `enroll.ps1`) are
served if present and 503 otherwise, so this ships before the agent exists.

**Tech Stack:** FastAPI, SQLModel, manual SQLite migrations (`backend/app/database.py`
`_run_migrations`), pytest, React + vitest.

**Spec:** `docs/superpowers/specs/2026-12-18-windows-agent-design.md`
(sections "Portal / backend changes", "Enrollment", "Updates", "Calls made").

## Global Constraints

- Linux behaviour unchanged: every existing backend and frontend test stays green
  with no edits except fixtures that now need `platform`.
- `platform ∈ {"linux","windows"}`, default `"linux"` everywhere (column, request, response).
- Windows `display_server` is `"console"`; Linux keeps `virtual|x11|wayland`.
- Windows agent version stream starts at `0.1.0`; read from
  `ARTIFACT_CACHE_DIR/styx-agent-windows.version` (one line, semver). Missing file → `""`.
- Windows MSI artifact name: `styx-agent-<ver>-x64.msi`, prebuilt, placed in
  `ARTIFACT_CACHE_DIR`, served by the existing `/api/enroll/artifacts/{name}` route.
- Windows enroll script: repo file `agent-rs/enroll.ps1`, served at
  `GET /api/enroll/script.ps1`. Absent file → 503 (P1c creates it).
- `privacy_mode` setting: Windows only, bool, default `true`.
- Backend: `cd backend && .venv/bin/python -m pytest` and
  `.venv/bin/python -m ruff check app/ tests/` pass. Frontend: `cd frontend && npm test` passes.
- Semantic commits; files stay under 500 lines (split if a touched file crosses it).

## Review Focus

- Existing rows have no `platform` → migration default `'linux'` NOT NULL; a test
  reads an old-shape row back as `linux`.
- Windows agent `0.1.0` is "older" than Linux gates (`is_v2_agent` ≥0.5,
  `supports_webrtc` ≥0.9.30, `MIN_SELF_UPDATE` 0.9.31) → Windows must bypass
  those gates, not be treated as a legacy agent. Tests in Tasks 2 and 4.
- A Linux agent must never be offered the Windows version (and vice versa) by
  auto-update or the "update outdated" admin action → per-platform tests in Task 2.
- Register with `platform="windows"` and `display_server="x11"` (or Linux with
  `"console"`) → 422, not silently stored. Test in Task 1.
- Unknown `platform` string in register → 422. Test in Task 1.

---

### Task 1: `platform` column, register validation, API output

**Files:**
- Modify: `backend/app/models.py` (Workstation, after `display_server` ~line 300)
- Modify: `backend/app/database.py` (`_run_migrations` list)
- Modify: `backend/app/schemas.py` (`WorkstationRegisterRequest` ~399, `WorkstationOut` ~325)
- Modify: `backend/app/routers/enroll.py` (`register`), `backend/app/routers/workstations.py` (`_out` ~124)
- Test: `backend/tests/test_workstation_enroll.py`, `backend/tests/test_database_migrations.py`

**Interfaces:**
- Produces: `Workstation.platform: str = "linux"`; `WorkstationRegisterRequest.platform: str = "linux"`;
  `WorkstationOut.platform: str`; constant `PLATFORMS = ("linux", "windows")` in `schemas.py`.

- [ ] **Step 1: Write failing tests** in `test_workstation_enroll.py`:

```python
async def test_register_windows(client, ...):   # reuse the file's token-mint helper
    r = await client.post("/api/enroll/register", json={**base_body, "platform": "windows",
                          "display_server": "console", "agent_version": "0.1.0"})
    assert r.status_code == 201
    ws = (await session.exec(select(Workstation))).one()
    assert ws.platform == "windows" and ws.display_server == "console"

@pytest.mark.parametrize("platform,display", [("windows", "x11"), ("linux", "console"), ("macos", "virtual")])
async def test_register_rejects_bad_platform_display(client, platform, display): ...  # -> 422

async def test_register_defaults_linux(client, ...):   # body without platform -> ws.platform == "linux"
```

  In `test_database_migrations.py`: `test_workstations_platform_backfills_linux`: create
  the table without `platform`, insert a row, run `_run_migrations`, assert the row's
  `platform == "linux"`.
- [ ] **Step 2:** Run `cd backend && .venv/bin/python -m pytest tests/test_workstation_enroll.py tests/test_database_migrations.py -v`. Expected: new tests FAIL.
- [ ] **Step 3: Implement.**
  - Model: `platform: str = "linux"  # linux | windows`.
  - Migration tuple: `("workstations", "platform", "TEXT NOT NULL DEFAULT 'linux'")`.
  - Request: `platform: str = "linux"`; replace `_valid_display` with a
    `model_validator(mode="after")`: platform in `PLATFORMS` else
    `ValueError("platform must be 'linux' or 'windows'")`; windows → display must be
    `"console"`; linux → display in `("virtual","x11","wayland")` (keep the existing message).
  - `register`: pass `platform=body.platform`. `WorkstationOut.platform`, `_out` copies it.
- [ ] **Step 4:** Run the two test files, then the full suite. Expected: PASS.
- [ ] **Step 5: Commit** `feat(workstations): add platform field (linux|windows)`.

### Task 2: Per-platform version, manifest, self-update

**Files:**
- Modify: `backend/app/services/workstations.py`, `backend/app/services/artifacts.py`
- Modify: `backend/app/routers/agent.py` (heartbeat ~62-75, update-manifest route ~152)
- Modify: `backend/app/routers/workstation_update.py` (`_outdated`, callers ~28, ~49), `backend/app/routers/workstations.py` (~117, ~172)
- Test: `backend/tests/test_agent_update.py`, new `backend/tests/test_windows_artifacts.py`

**Interfaces:**
- Consumes: `Workstation.platform` (Task 1).
- Produces:
  - `get_latest_agent_version(platform: str = "linux", agent_dir: str | None = None) -> str`
  - `build_update_manifest(platform: str = "linux") -> dict`
  - `can_self_update(version: str, platform: str = "linux") -> bool`
  - `windows_msi_name(version: str) -> str` → `f"styx-agent-{version}-x64.msi"` (artifacts.py)
  - `is_served_artifact(name: str) -> bool` (artifacts.py): `name in ARTIFACTS` or matches `^styx-agent-\d+\.\d+\.\d+-x64\.msi$`

- [ ] **Step 1: Write failing tests.** `test_windows_artifacts.py`:

```python
def test_windows_version_read_from_cache(tmp_path, monkeypatch):
    monkeypatch.setattr(settings, "ARTIFACT_CACHE_DIR", str(tmp_path))
    (tmp_path / "styx-agent-windows.version").write_text("0.1.2\n")
    assert get_latest_agent_version("windows") == "0.1.2"

def test_windows_version_missing_is_empty(tmp_path, monkeypatch): ...  # -> ""

def test_windows_manifest_lists_msi(tmp_path, monkeypatch):
    # version file 0.1.2 + styx-agent-0.1.2-x64.msi (bytes b"MSI")
    m = build_update_manifest("windows")
    assert m == {"version": "0.1.2", "deps": {}, "files": [{"remote": "styx-agent-0.1.2-x64.msi",
                 "local": "styx-agent-0.1.2-x64.msi", "sha256": sha256(b"MSI"), "size": 3}]}

def test_msi_served_and_others_rejected(): ...
    # is_served_artifact("styx-agent-0.1.2-x64.msi") True; "styx-agent-x.msi" False; "../x.msi" False

async def test_get_msi_artifact(client, tmp_path, monkeypatch): ...  # 200, media_type application/x-msi
```

  `test_agent_update.py` additions:
  - `test_can_self_update_windows_any_version`: `can_self_update("0.1.0", "windows") is True`; `can_self_update("0.1.0") is False`.
  - `test_heartbeat_offers_windows_latest_to_windows_only`: Linux latest `1.0.1`, Windows latest `0.1.2`,
    auto-update on; Windows ws at `0.1.0` gets `update == {"version": "0.1.2"}`; Linux ws at `1.0.0` gets `1.0.1`.
  - `test_update_outdated_is_per_platform`: admin action marks each ws with its own platform's latest.
  - `test_update_manifest_route_uses_caller_platform`: Windows agent token → MSI manifest.
- [ ] **Step 2:** Run the two files. Expected: FAIL.
- [ ] **Step 3: Implement.** Windows branch of `get_latest_agent_version` reads the version file
  (same mtime cache). `build_update_manifest("windows")` returns the MSI entry when the version
  file and MSI exist, else `{"version": v, "files": [], "deps": {}}`. `can_self_update` returns
  `True` for windows. Artifact route uses `is_served_artifact` and `application/x-msi` for `.msi`.
  Every `get_latest_agent_version()` caller passes `ws.platform`; `/update-manifest` passes the
  authenticated workstation's platform; `_outdated` and `update_outdated` compare per platform.
- [ ] **Step 4:** Full backend suite + ruff. Expected: PASS.
- [ ] **Step 5: Commit** `feat(agent): per-platform agent version, manifest and self-update`.

### Task 3: Windows enroll and update commands, `script.ps1` route

**Files:**
- Modify: `backend/app/services/workstations.py` (`build_enroll_command`, `build_update_command`)
- Modify: `backend/app/routers/enroll.py` (new route before the `/{name}` catch-all)
- Modify: `backend/app/schemas.py` (`EnrollTokenOut`), `backend/app/routers/workstations.py` (~65-70, ~114-120)
- Test: `backend/tests/test_workstation_admin_api.py`, `backend/tests/test_workstation_enroll.py`

**Interfaces:**
- Produces:
  - `build_enroll_command(raw_token, base, ca_pin=None, pubkey_pin=None, platform="linux") -> str`
  - `build_update_command(base, *, ca_pin=None, pubkey_pin=None, platform="linux") -> str`
  - `EnrollTokenOut.windows_lan_command: str`, `EnrollTokenOut.windows_public_command: str`
  - `GET /api/enroll/script.ps1` → `PlainTextResponse` of `agent-rs/enroll.ps1` (path:
    `Path(agent_dir()).parent / "agent-rs" / "enroll.ps1"`), 503 if missing.

- [ ] **Step 1: Write failing tests.**

```python
def test_windows_enroll_command_with_pin():
    cmd = build_enroll_command("T", "https://10.0.0.5", ca_pin="sha256:ab:CD", platform="windows")
    assert cmd == ("powershell -NoProfile -ExecutionPolicy Bypass -Command \""
                   "$p='ABCD';[Net.ServicePointManager]::ServerCertificateValidationCallback="
                   "{param($s,$c)$c.GetCertHashString('SHA256') -eq $p};"
                   "& ([scriptblock]::Create((irm https://10.0.0.5/api/enroll/script.ps1)))"
                   " -Server https://10.0.0.5 -Token T -CaPin sha256:ab:CD\"")

def test_windows_enroll_command_public_no_pin():
    cmd = build_enroll_command("T", "https://styx.example.com", platform="windows")
    assert "ServerCertificateValidationCallback" not in cmd and "-CaPin" not in cmd

def test_windows_update_command(): ...   # same shape, "-Upgrade -Server <base>", no -Token

async def test_mint_returns_windows_commands(admin_client): ...  # both windows_* fields non-empty, contain "script.ps1"
async def test_update_command_matches_platform(admin_client, session): ...  # windows ws -> powershell cmd
async def test_script_ps1_served(client, tmp_path, monkeypatch): ...      # 200 text; missing -> 503
```

- [ ] **Step 2:** Run. Expected: FAIL.
- [ ] **Step 3: Implement.** Pin normalisation: strip `sha256:` and `:`, upper-case (Windows'
  `GetCertHashString('SHA256')` is upper-case hex). Mint fills the two Windows commands from the
  same token/base/pin as the Linux ones. Update-command route picks by the workstation's platform.
- [ ] **Step 4:** Full backend suite + ruff. Expected: PASS.
- [ ] **Step 5: Commit** `feat(enroll): windows powershell enroll and update commands`.

### Task 4: Platform-aware stream settings

**Files:**
- Modify: `backend/app/services/ws_settings.py` (`resolve_stream_settings` ~91)
- Modify: `backend/app/routers/agent.py` (~95), plus any other `resolve_stream_settings` callers
- Modify: `backend/app/services/settings_store.py` (system default `WORKSTATION_PRIVACY_MODE = True`)
- Test: `backend/tests/test_ws_settings.py`

**Interfaces:**
- Produces: `resolve_stream_settings(ws_ss, sys, agent_version, platform: str = "linux") -> dict`.
  Windows result: never contains `seat_shell`, `seat_x11`, `seat_width`, `seat_height`, `engine`;
  always contains `privacy_mode: bool`; version gates (`is_v2_agent`, `supports_webrtc`) treated as passed.

- [ ] **Step 1: Write failing tests.**

```python
def test_windows_drops_seat_and_engine_keys():
    eff = resolve_stream_settings({"seat_shell": "gnome", "engine": "py"}, SYS, "0.1.0", platform="windows")
    assert not {"seat_shell", "seat_x11", "seat_width", "seat_height", "engine"} & eff.keys()

def test_windows_privacy_mode_default_and_override():
    assert resolve_stream_settings({}, SYS, "0.1.0", platform="windows")["privacy_mode"] is True
    assert resolve_stream_settings({"privacy_mode": False}, SYS, "0.1.0", platform="windows")["privacy_mode"] is False

def test_windows_010_gets_stream_and_webrtc_keys():
    eff = resolve_stream_settings({}, SYS, "0.1.0", platform="windows")
    assert "encoder" in eff and "transport" in eff

def test_linux_has_no_privacy_mode():
    assert "privacy_mode" not in resolve_stream_settings({}, SYS, "1.0.1")
```

- [ ] **Step 2:** Run `tests/test_ws_settings.py`. Expected: FAIL.
- [ ] **Step 3: Implement**, and pass `platform=ws.platform` at every call site.
- [ ] **Step 4:** Full backend suite + ruff. Expected: PASS.
- [ ] **Step 5: Commit** `feat(settings): platform-aware workstation stream settings`.

### Task 5: Frontend: platform in types, Windows enroll, hide seat settings

**Files:**
- Modify: `frontend/src/api/client.ts` (`Workstation` ~4: `platform: "linux" | "windows"`; `EnrollToken` ~80: two Windows fields)
- Modify: `frontend/src/components/system/workstations-panel.tsx` (enroll block ~93-140)
- Modify: `frontend/src/components/system/workstation-stream-settings.tsx` (seat X11 select ~47-61, ~140)
- Modify: `docs/WORKSTATIONS.md` (short "Windows (preview)" section: the one-liner, elevated PowerShell, unsigned SmartScreen note)
- Test: `frontend/src/components/system/__tests__/workstations-panel-update.test.tsx`, `.../webrtc-settings.test.tsx`

**Interfaces:**
- Consumes: `platform` in `WorkstationOut` (Task 1), `windows_*_command` (Task 3), `privacy_mode` (Task 4).

- [ ] **Step 1: Write failing tests.**
  - `workstations-panel-update.test.tsx`: `shows windows command when Windows tab selected`:
    mint mock returns `windows_lan_command: "powershell X"`; click tab labelled `Windows`; expect
    text `powershell X` visible and the Linux `curl` command not visible. Default tab is `Linux`.
  - `webrtc-settings.test.tsx`: `hides X11 apps select for windows workstation`
    (`platform: "windows"` → no element labelled `X11 apps (Xwayland)`), and
    `shows privacy mode toggle for windows` (checkbox labelled `Privacy mode`, checked by default,
    saving sends `stream_settings.privacy_mode`).
  - Update existing fixtures to include `platform: "linux"`.
- [ ] **Step 2:** `cd frontend && npm test -- workstations-panel-update webrtc-settings`. Expected: FAIL.
- [ ] **Step 3: Implement** a two-option segmented control (`Linux` / `Windows`) above the
  commands, reusing the panel's existing button styles; Windows tab shows the Windows commands and
  the line "Run in an elevated PowerShell." Seat select renders only for Linux; Privacy mode
  checkbox only for Windows with help text "Physical monitors go dark and local input is blocked
  while you stream; the PC locks when the stream ends."
- [ ] **Step 4:** `npm test` and the project's frontend lint/typecheck scripts. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): windows workstation enroll and settings`.
