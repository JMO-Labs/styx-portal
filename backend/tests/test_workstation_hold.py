"""Release a privacy-mode workstation to the person at the machine, and let remote streams back."""
import pytest

from tests.test_agent_update import _hb, _ws


@pytest.mark.asyncio
async def test_release_is_a_one_shot_order_the_next_heartbeat_carries(admin_client, session):
    ws = await _ws(session, platform="windows")
    r = await admin_client.post(f"/api/workstations/{ws.id}/release-to-local")
    assert r.status_code == 200, r.text
    assert r.json()["hold_cmd"] == "release"
    assert (await _hb(client=admin_client))["hold"] == "release"
    assert (await _hb(client=admin_client))["hold"] is None


@pytest.mark.asyncio
async def test_the_agent_reports_who_holds_the_console(admin_client, session):
    ws = await _ws(session, platform="windows")
    await _hb(admin_client, health={"local_hold": "local"})
    j = next(w for w in (await admin_client.get("/api/workstations")).json() if w["id"] == ws.id)
    assert j["local_hold"] == "local"
    await _hb(admin_client, health={"local_hold": "bogus"})
    await session.refresh(ws)
    assert ws.local_hold is None
    await _hb(admin_client, health={})
    await session.refresh(ws)
    assert ws.local_hold is None


@pytest.mark.asyncio
async def test_allow_remote_orders_a_resume(admin_client, session):
    ws = await _ws(session, platform="windows", local_hold="admin")
    r = await admin_client.post(f"/api/workstations/{ws.id}/allow-remote")
    assert r.status_code == 200, r.text
    assert (await _hb(admin_client))["hold"] == "resume"


@pytest.mark.asyncio
async def test_only_windows_workstations_take_a_hold(admin_client, session):
    ws = await _ws(session)
    r = await admin_client.post(f"/api/workstations/{ws.id}/release-to-local")
    assert r.status_code == 409


@pytest.mark.asyncio
async def test_hold_routes_are_admin_only(client, session):
    ws = await _ws(session, platform="windows")
    for path in ("release-to-local", "allow-remote"):
        r = await client.post(f"/api/workstations/{ws.id}/{path}")
        assert r.status_code in (401, 403), (path, r.status_code)
