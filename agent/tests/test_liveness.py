"""A stream is cut only when it is wedged: never for a still screen or a hidden tab."""
import asyncio
import base64
import json

import gateway
import liveness
import pytest
from aiohttp import web
from aiohttp.test_utils import TestClient, TestServer


async def _seat(tmp_path, answers: bool):
    """A gateway before an engine that draws one frame, and one more per key frame asked of it."""
    asked = []

    async def engine(request):
        ws = web.WebSocketResponse()
        await ws.prepare(request)
        await ws.send_bytes(b"\x04frame")
        async for m in ws:
            if m.data == liveness.PROBE:
                asked.append(m.data)
                if answers:
                    await ws.send_bytes(b"\x04key frame")
        return ws

    upstream = web.Application()
    upstream.router.add_get("/api/websockets", engine)
    up = TestServer(upstream)
    await up.start_server()
    state = tmp_path / "gw_state.json"
    client = TestClient(TestServer(gateway.create_app(
        "styx", "pw", upstream_port=up.port, state_file=str(state))))
    await client.start_server()
    auth = {"Authorization": "Basic " + base64.b64encode(b"styx:pw").decode()}
    ws = await client.ws_connect("/websocket", headers=auth)
    await ws.receive()

    async def close():
        await client.close()
        await up.close()
    return ws, asked, lambda: json.loads(state.read_text())["stream_starving"], close


@pytest.fixture(autouse=True)
def quick(monkeypatch):
    monkeypatch.setattr(liveness, "STALL_REARM_S", 0.05)
    monkeypatch.setattr(liveness, "PROBE_AFTER_S", 0.1)


@pytest.mark.asyncio
@pytest.mark.parametrize("answers", [True, False])
async def test_input_that_draws_nothing_asks_before_it_counts_as_a_wedge(tmp_path, answers):
    ws, asked, starving, close = await _seat(tmp_path, answers)
    try:
        await asyncio.sleep(0.1)
        await ws.send_str("kd,65")
        await asyncio.sleep(0.05)
        assert starving() and not asked, "not at once: most input draws its own frame"
        await ws.send_str("ku,65")
        await asyncio.sleep(0.25)
        assert asked == [liveness.PROBE], "once"
        assert starving() is not answers
    finally:
        await close()


@pytest.mark.asyncio
async def test_a_hidden_tab_waits_for_nothing(tmp_path):
    ws, asked, starving, close = await _seat(tmp_path, False)
    try:
        await ws.send_str("STOP_VIDEO")
        await asyncio.sleep(0.1)
        await ws.send_str("kd,65")
        await asyncio.sleep(0.25)
        assert not starving() and not asked
        await ws.send_str("START_VIDEO")
        await asyncio.sleep(0.05)
        assert starving(), "shown again, it waits for its first frame"
    finally:
        await close()


def test_a_page_that_connects_hidden_is_not_waiting_but_another_still_is():
    live = liveness.Liveness()
    live.opened("a")
    assert live.starving
    live.message("a", "STOP_VIDEO")
    assert not live.starving
    live.opened("b")
    assert live.starving
    live.closed("b")
    assert not live.starving
