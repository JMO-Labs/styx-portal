"""WebRTC sessions: signaling tracking, busy refusal, beacons, idle/max-age cut."""
import asyncio
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
gateway = pytest.importorskip("gateway")
aiohttp = pytest.importorskip("aiohttp")
from .test_gateway import _basic  # noqa: E402
from .test_gateway_owner import _until  # noqa: E402

HDR = {"Authorization": _basic("styx", "pw")}


async def _pair(tmp_path, **kw):
    from aiohttp import web
    from aiohttp.test_utils import TestClient, TestServer
    seen = []

    async def sig(request):
        seen.append(request.query_string)
        ws = web.WebSocketResponse()
        await ws.prepare(request)
        async for _ in ws:
            pass
        return ws
    app = web.Application()
    app.router.add_get("/api/webrtc/signaling/", sig)
    up = TestClient(TestServer(app))
    await up.start_server()
    kw.setdefault("transport", "webrtc")
    client = TestClient(TestServer(gateway.create_app(
        "styx", "pw", upstream_port=up.server.port,
        state_file=str(tmp_path / "gw_state.json"), **kw)))
    await client.start_server()
    return up, client, seen


def _state(tmp_path):
    return json.loads((tmp_path / "gw_state.json").read_text())


async def _sig(client, sid):
    return await client.ws_connect(f"/api/webrtc/signaling/?styx_vid={sid}&x=1", headers=HDR)


async def _beacon(client, sid, relay=None, **extra):
    body = {"sid": sid, **({} if relay is None else {"relay_bytes": relay}), **extra}
    return await client.post("/styx/activity", json=body, headers=HDR)


@pytest.mark.asyncio
async def test_signaling_counts_as_connection_and_strips_sid(tmp_path):
    up, client, seen = await _pair(tmp_path)
    try:
        ws = await _sig(client, "A")
        await _until(lambda: _state(tmp_path)["active_connections"] == 1)
        assert _state(tmp_path)["transport"] == "webrtc"
        assert seen == ["x=1"]                            # styx_vid never reaches selkies
        await ws.close()
        await _until(lambda: _state(tmp_path)["active_connections"] == 0)
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_second_controller_refused_until_first_idle(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=300, idle_enabled=True)
    try:
        a = await _sig(client, "A")
        assert (await _beacon(client, "A")).status == 204
        b = await _sig(client, "B")
        msg = await asyncio.wait_for(b.receive(), 3)
        assert msg.type == aiohttp.WSMsgType.CLOSE and b.close_code == gateway.BUSY_CODE
        assert not a.closed
        a2 = await _sig(client, "A")                       # same page reconnecting: fine
        await asyncio.sleep(0.1)
        assert not a2.closed
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_beacon_checks_origin_and_auth(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        r = await client.post("/styx/activity", json={"sid": "A"},
                              headers={**HDR, "Origin": "https://evil.example"})
        assert r.status == 403
        r = await client.post("/styx/refit", json={"w": 1, "h": 1, "dpr": 1},
                              headers={**HDR, "Origin": "https://evil.example"})
        assert r.status == 403
        assert (await client.post("/styx/activity", json={"sid": "A"})).status == 401
        assert (await client.post("/styx/activity", data="junk", headers=HDR)).status == 204
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_idle_session_is_closed_and_selkies_restart_requested(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=1, idle_enabled=True)
    try:
        ws = await _sig(client, "A")
        msg = await asyncio.wait_for(ws.receive(), 4)       # no beacon: idle (fail-safe)
        assert msg.type == aiohttp.WSMsgType.CLOSE and ws.close_code == 4001
        assert (tmp_path / "gw_state.json.kill").read_text() == "idle"
        again = await _sig(client, "A")                    # a dead session stays dead
        await asyncio.wait_for(again.receive(), 3)
        assert again.close_code == 4001
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_beacons_keep_session_alive(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=2, idle_enabled=True)
    try:
        ws = await _sig(client, "A")
        for _ in range(4):
            await asyncio.sleep(0.7)
            await _beacon(client, "A")
        assert not ws.closed and not (tmp_path / "gw_state.json.kill").exists()
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_idle_disabled_never_cuts_but_max_session_does(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=1, idle_enabled=False, max_session_s=2)
    try:
        ws = await _sig(client, "A")
        await asyncio.sleep(1.3)
        assert not ws.closed                                # idle off
        msg = await asyncio.wait_for(ws.receive(), 3)
        assert msg.type == aiohttp.WSMsgType.CLOSE
        assert (tmp_path / "gw_state.json.kill").read_text() == "max-session"
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_relay_bytes_accumulate_positive_deltas(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        await _sig(client, "A")
        for rb, total in ((96, 96), (246, 246), (246, 246), (198, 246), (300, 300)):
            await _beacon(client, "A", rb)
            assert _state(tmp_path)["turn_bytes_total"] == total
        await _beacon(client, "ghost", 999)                  # unknown sid: ignored
        await _beacon(client, "A", -5)
        await _beacon(client, "A", "x")
        assert _state(tmp_path)["turn_bytes_total"] == 300
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_bytes_only_report_does_not_count_as_activity(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=1, idle_enabled=True)
    try:
        ws = await _sig(client, "A")
        got = asyncio.ensure_future(ws.receive())
        for _ in range(3):
            await asyncio.sleep(0.4)
            await _beacon(client, "A", 10, active=False)
        msg = await asyncio.wait_for(got, 3)
        assert msg.type == aiohttp.WSMsgType.CLOSE and ws.close_code == 4001
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_refit_beacon_feeds_size_owner_path(tmp_path):
    (tmp_path / "seat-size").write_text("1920x1080")
    up, client, _ = await _pair(tmp_path, seat_dir=str(tmp_path))
    try:
        await _sig(client, "A")
        r = await client.post("/styx/refit", json={"sid": "A", "w": 1280, "h": 647, "dpr": 2}, headers=HDR)
        assert r.status == 204
        await _until(lambda: (tmp_path / "refit-request").exists())
        assert (tmp_path / "refit-request").read_text() == "2556x1290"
        assert (await client.post("/styx/refit", json={"w": "x"}, headers=HDR)).status == 400
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_refit_dpi_publishes_owner_scale(tmp_path):
    """Phone left seat-scale at 3: a WebRTC laptop's DPI (never seen on the data
    channel) must reach the seat, or it stays zoomed."""
    (tmp_path / "seat-size").write_text("1920x1080")
    (tmp_path / "seat-scale").write_text("3")
    up, client, _ = await _pair(tmp_path, seat_dir=str(tmp_path))
    try:
        await _sig(client, "A")
        body = {"sid": "A", "w": 1280, "h": 647, "dpr": 2}
        for bad in ("96", True, 0, -96, 100000):
            assert (await client.post("/styx/refit", json={**body, "dpi": bad}, headers=HDR)).status == 204
            assert (tmp_path / "seat-scale").read_text() == "3"
        assert (await client.post("/styx/refit", json={**body, "dpi": 96}, headers=HDR)).status == 204
        assert (tmp_path / "seat-scale").read_text() == "1"
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_refit_without_seat_is_a_noop(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        await _sig(client, "A")
        r = await client.post("/styx/refit", json={"w": 1280, "h": 647, "dpr": 1}, headers=HDR)
        assert r.status == 204 and not (tmp_path / "refit-request").exists()
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_page_injection_in_both_transports(tmp_path):
    from aiohttp import web
    from aiohttp.test_utils import TestClient, TestServer
    app = web.Application()
    app.router.add_get("/", lambda r: web.Response(text="<html><head></head><body></body></html>",
                                                    content_type="text/html"))
    up = TestClient(TestServer(app))
    await up.start_server()
    out = {}
    for tr in ("webrtc", "websockets"):
        c = TestClient(TestServer(gateway.create_app("styx", "pw", upstream_port=up.server.port,
                                                     transport=tr)))
        await c.start_server()
        out[tr] = await (await c.get("/", headers=HDR)).text()
        await c.close()
    await up.close()
    # both: the sidebar may pick WebRTC on a WebSockets default; the shim arms on signaling open
    for tr in ("webrtc", "websockets"):
        assert "styx/activity" in out[tr] and "styx/refit" in out[tr]


def test_kill_flag_path_matches_agent():
    import agent_procs
    import gateway_webrtc
    assert agent_procs.KILL_SUFFIX == gateway_webrtc.KILL_SUFFIX


def test_relay_credit_capped_by_elapsed_time():
    import gateway_webrtc as gw
    g = gw.WebRTCGateway.__new__(gw.WebRTCGateway)
    g.turn_bytes = 0
    s = gw.Session("s1", 1000.0)
    g.credit(s, 10**12, now=1001.0)            # 1 TB claimed after 1 s
    assert g.turn_bytes <= 250e6 / 8 + gw.RELAY_SLACK_B
    before = g.turn_bytes
    g.credit(s, 10**12 + 5_000_000, now=1011.0)  # honest 5 MB over 10 s counts fully
    assert g.turn_bytes - before == 5_000_000


@pytest.mark.asyncio
async def test_sidebar_webrtc_allowed_on_websockets_default(tmp_path):
    up, client, seen = await _pair(tmp_path, transport="websockets")
    try:
        ws = await _sig(client, "A")
        await _until(lambda: _state(tmp_path)["active_connections"] == 1)
        assert seen == ["x=1"]
        await ws.close()
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_signaling_409_when_webrtc_off(tmp_path):
    # 409 is selkies' own "server serves WebSockets": the client flips back once
    # instead of retrying in a reload loop.
    up, client, seen = await _pair(tmp_path, transport="websockets", webrtc_off=True)
    try:
        r = await client.get("/api/webrtc/signaling/?x=1", headers={
            **HDR, "Upgrade": "websocket", "Connection": "Upgrade",
            "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==", "Sec-WebSocket-Version": "13"})
        assert r.status == 409
        assert seen == []
    finally:
        await client.close()
        await up.close()

async def _gm(client, **body):
    return await client.post("/styx/gamemode", json=body, headers=HDR)


@pytest.mark.asyncio
async def test_webrtc_refit_swallowed_while_gamemode_pinned(tmp_path):
    (tmp_path / "seat-size").write_text("1920x1080")
    up, client, _ = await _pair(tmp_path, seat_dir=str(tmp_path))
    try:
        await _sig(client, "A")
        assert (await _gm(client, active=True, w=2560, h=1440, dpr=1)).status == 204
        await _until(lambda: (tmp_path / "refit-request").read_text() == "2556x1440"
                     if (tmp_path / "refit-request").exists() else False)
        (tmp_path / "refit-request").unlink()
        r = await client.post("/styx/refit", json={"sid": "A", "w": 1280, "h": 647}, headers=HDR)
        assert r.status == 204
        await asyncio.sleep(0.5)
        assert not (tmp_path / "refit-request").exists()
        assert (await _gm(client, active=False, w=1280, h=647, dpr=1)).status == 204
        await _until(lambda: (tmp_path / "refit-request").exists())
        assert (tmp_path / "refit-request").read_text() == "1278x642"
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_gamemode_validation_and_origin(tmp_path):
    up, client, _ = await _pair(tmp_path, seat_dir=str(tmp_path))
    try:
        assert (await _gm(client, active=True, w="x", h=1)).status == 400
        assert (await _gm(client, active=True, w=0, h=1)).status == 400
        assert (await _gm(client, active=True, w=99999, h=1)).status == 400
        # the page's keyboard-lock report is logged only: no pin, no refit
        assert (await _gm(client, diag={"api": True, "lock": "NotAllowedError x"})).status == 204
        assert not (tmp_path / "refit-request").exists()
        r = await client.post("/styx/gamemode", json={"active": True, "w": 1, "h": 1},
                              headers={**HDR, "Origin": "https://evil.example"})
        assert r.status == 403
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_gamemode_shim_injected_in_both_transports(tmp_path):
    from aiohttp import web
    from aiohttp.test_utils import TestClient, TestServer
    app = web.Application()
    app.router.add_get("/", lambda r: web.Response(text="<html><head></head><body></body></html>",
                                                    content_type="text/html"))
    up = TestClient(TestServer(app))
    await up.start_server()
    for tr in ("webrtc", "websockets"):
        c = TestClient(TestServer(gateway.create_app("styx", "pw", upstream_port=up.server.port,
                                                     transport=tr)))
        await c.start_server()
        html = await (await c.get("/", headers=HDR)).text()
        await c.close()
        assert "gamingModeUpdate" in html and "requestFullscreen" in html and "styx/gamemode" in html
    await up.close()


async def _sub(client, sid, owner="A"):
    return await client.ws_connect(f"/api/webrtc/signaling/?styx_vid={sid}&styx_sub={owner}&x=1",
                                   headers=HDR)


@pytest.mark.asyncio
async def test_sub_joins_beside_owner(tmp_path):
    up, client, seen = await _pair(tmp_path, idle_timeout_s=300, idle_enabled=True)
    try:
        a = await _sig(client, "A")
        assert (await _beacon(client, "A")).status == 204
        b = await _sub(client, "B")
        await _until(lambda: len(seen) == 2)
        assert seen == ["x=1", "x=1"]                      # neither styx_vid nor styx_sub upstream
        await asyncio.sleep(0.2)
        assert not a.closed and not b.closed
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_refused_without_owner(tmp_path):
    up, client, seen = await _pair(tmp_path)
    try:
        b = await _sub(client, "B")
        msg = await asyncio.wait_for(b.receive(), 3)
        assert msg.type == aiohttp.WSMsgType.CLOSE and b.close_code == gateway.BUSY_CODE
        assert seen == []
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_closes_with_owner(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        a = await _sig(client, "A")
        b = await _sub(client, "B")
        await asyncio.sleep(0.2)
        assert not b.closed
        await a.close()
        msg = await asyncio.wait_for(b.receive(), 2)
        assert msg.type == aiohttp.WSMsgType.CLOSE
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_no_refit_no_idle(tmp_path, monkeypatch):
    connected = []
    orig = gateway.Viewers.connect
    monkeypatch.setattr(gateway.Viewers, "connect",
                        lambda self, vid, ws: connected.append(vid) or orig(self, vid, ws))
    up, client, seen = await _pair(tmp_path, idle_timeout_s=300, idle_enabled=True)
    try:
        a = await _sig(client, "A")
        await _until(lambda: _state(tmp_path)["active_connections"] == 1)
        b = await _sub(client, "B")
        await _until(lambda: len(seen) == 2)
        await asyncio.sleep(0.2)
        assert connected == ["A"]                              # sub never a viewer
        assert _state(tmp_path)["active_connections"] == 1     # sub not counted
        assert not a.closed and not b.closed
    finally:
        await client.close()
        await up.close()


def test_split_sub():
    from viewers import split_sub
    assert split_sub("x=1&styx_sub=A%201&y=2") == ("x=1&y=2", "A 1")
    assert split_sub("x=1") == ("x=1", None)
    assert split_sub("") == ("", None)
    assert split_sub("styx_sub=") == ("", "")
    assert len(split_sub("styx_sub=" + "z" * 500)[1]) == 64


async def _closed(ws, t=3):
    msg = await asyncio.wait_for(ws.receive(), t)
    assert msg.type == aiohttp.WSMsgType.CLOSE
    return ws.close_code


@pytest.mark.asyncio
async def test_sub_unknown_or_empty_owner_refused(tmp_path):
    up, client, seen = await _pair(tmp_path)
    try:
        a = await _sig(client, "A")
        for owner in ("Z", ""):
            b = await _sub(client, "B", owner)
            assert await _closed(b) == gateway.BUSY_CODE
        assert not a.closed and seen == ["x=1"]
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_refused_after_owner_session_cut(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=1, idle_enabled=True)
    try:
        a = await _sig(client, "A")
        assert await _closed(a, 4) == 4001                  # idle: session dead
        b = await _sub(client, "B")
        assert await _closed(b) == gateway.BUSY_CODE
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_closes_only_with_its_own_owner(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        a = await _sig(client, "A")
        c = await _sig(client, "C")
        b = await _sub(client, "B", "A")
        d = await _sub(client, "D", "C")
        await asyncio.sleep(0.2)
        await a.close()
        await _closed(b, 2)
        await asyncio.sleep(0.3)
        assert not d.closed and not c.closed
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_beacon_keeps_owner_from_idling(tmp_path):
    up, client, _ = await _pair(tmp_path, idle_timeout_s=2, idle_enabled=True)
    try:
        a = await _sig(client, "A")
        b = await _sub(client, "B")
        for _ in range(4):
            await asyncio.sleep(0.7)
            assert (await _beacon(client, "A", sub="B")).status == 204
        assert not a.closed and not b.closed
        assert not (tmp_path / "gw_state.json.kill").exists()
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_relay_credited_apart_from_owner(tmp_path):
    up, client, _ = await _pair(tmp_path)
    try:
        await _sig(client, "A")
        await _sub(client, "B")
        await asyncio.sleep(0.2)
        await _beacon(client, "A", 100)
        await _beacon(client, "A", 50, sub="B")
        assert _state(tmp_path)["turn_bytes_total"] == 150
        await _beacon(client, "A", 120)                     # owner's own counter: +20 only
        assert _state(tmp_path)["turn_bytes_total"] == 170
        await _beacon(client, "A", 80, sub="B")
        assert _state(tmp_path)["turn_bytes_total"] == 200
        await _beacon(client, "Z", 999, sub="B")            # unknown owner: ignored
        assert _state(tmp_path)["turn_bytes_total"] == 200
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_relay_is_not_counted_twice_across_a_reconnect(tmp_path):
    """A sub page's relay counter is cumulative for its life; its signaling
    socket reconnects on every refit, which must not credit the total again."""
    up, client, _ = await _pair(tmp_path)
    try:
        await _sig(client, "A")
        b = await _sub(client, "B")
        await asyncio.sleep(0.2)
        await _beacon(client, "A", 0)
        await _beacon(client, "A", 50, sub="B")
        assert _state(tmp_path)["turn_bytes_total"] == 50
        await b.close()
        await asyncio.sleep(0.2)
        await _sub(client, "B")                             # same page, new socket
        await asyncio.sleep(0.2)
        await _beacon(client, "A", 50, sub="B")
        assert _state(tmp_path)["turn_bytes_total"] == 50
        await _beacon(client, "A", 70, sub="B")
        assert _state(tmp_path)["turn_bytes_total"] == 70
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_sub_refusal_and_close_are_logged(tmp_path, capsys):
    up, client, _ = await _pair(tmp_path)
    try:
        b = await _sub(client, "B", "ownerid12345")
        assert await _closed(b) == gateway.BUSY_CODE
        assert "webrtc sub refused owner=ownerid1: no live owner session" in capsys.readouterr().out
        a = await _sig(client, "ownerid12345")
        c = await _sub(client, "C", "ownerid12345")
        await asyncio.sleep(0.2)
        await a.close()
        await _closed(c, 2)
        await asyncio.sleep(0.2)
        assert "webrtc sub close owner=ownerid1" in capsys.readouterr().out
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_a_pages_first_picture_is_logged_and_nonsense_is_not(tmp_path, capsys):
    up, client, _ = await _pair(tmp_path)
    try:
        for body in ({"ms": 412, "page_ms": 66, "webrtc": True, "relayed": True, "ice_ms": 300, "link_ms": "x\ny"},
                     {"ms": "x\ny", "page_ms": 1},
                     {"ms": True, "page_ms": 1}, {"ms": -1, "page_ms": 1}, {"ms": 9**9, "page_ms": 1}):
            assert (await client.post("/styx/opened", json=body, headers=HDR)).status == 204
        evil = {**HDR, "Origin": "https://evil.example"}
        assert (await client.post("/styx/opened", json={"ms": 1, "page_ms": 1}, headers=evil)).status == 403
    finally:
        await client.close()
        await up.close()
    lines = [x for x in capsys.readouterr().out.splitlines() if "first picture" in x]
    assert len(lines) == 1 and "412 ms after opening (page loaded after 66 ms, webrtc, relayed, ice 300 ms)" in lines[0]
