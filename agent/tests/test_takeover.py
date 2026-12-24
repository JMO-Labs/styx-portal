"""A second device is asked first, then may move the stream to itself."""
import asyncio
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
gateway = pytest.importorskip("gateway")
takeover = pytest.importorskip("takeover")
from .test_gateway_busy import HDR, _closed_with, _pair  # noqa: E402


@pytest.fixture(autouse=True)
def _no_connect_quiet(monkeypatch):
    monkeypatch.setattr(gateway, "CONNECT_QUIET_S", 0)


async def _open(client, vid, *flags):
    q = "&".join((f"styx_vid={vid}", *flags))
    return await client.ws_connect(f"/api/websockets?{q}", headers=HDR)


async def _active(client, vid, dev):
    ws = await _open(client, vid, f"styx_dev={dev}")
    await ws.send_str("m2,10,10,0,0")
    await asyncio.sleep(0.05)
    return ws


@pytest.mark.asyncio
async def test_a_second_device_is_told_who_has_the_seat_then_takes_it(tmp_path):
    state = tmp_path / "gw.json"
    up, client = await _pair(state_file=str(state))
    try:
        a = await _active(client, "A", "Mac")
        watch = await _open(client, "W", "styx_dev=iPad", "role=viewer")
        b = await _open(client, "B", "styx_dev=iPhone")
        await _closed_with(b, gateway.BUSY_CODE, reason="busy:Mac")
        assert not a.closed
        told = asyncio.create_task(_closed_with(a, takeover.MOVED_CODE, reason="moved:iPhone"))
        b = await _open(client, "B", "styx_dev=iPhone", "styx_takeover=1")
        await told
        await asyncio.sleep(0.05)
        assert not b.closed and not watch.closed
        assert json.loads(state.read_text())["active_connections"] == 2
        # The old device may not snatch it straight back, nor by reconnecting on its own.
        await b.send_str("m2,10,10,0,0")
        c = await _open(client, "A", "styx_dev=Mac", "styx_takeover=1")
        await _closed_with(c, gateway.BUSY_CODE, reason="busy:iPhone")
        c = await _open(client, "A", "styx_dev=Mac")
        await _closed_with(c, gateway.BUSY_CODE, reason="busy:iPhone")
        assert not b.closed
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_a_page_without_the_script_is_told_in_words_that_stop_its_retries():
    up, client = await _pair()
    try:
        await _active(client, "A", "Mac")
        await _closed_with(await _open(client, "B"), gateway.BUSY_CODE,
                           reason="superseded: in use on another device")
    finally:
        await client.close()
        await up.close()


@pytest.mark.asyncio
async def test_a_dead_device_does_not_hold_up_the_new_one_and_the_seat_never_reads_empty(monkeypatch):
    """The supervisor applies waiting settings, and restarts the engine, once nobody is connected."""
    monkeypatch.setattr(takeover, "CLOSE_WAIT_S", 0.1)
    monkeypatch.setattr(takeover, "HELD_S", 0.3)

    class Dead:
        async def close(self, **_k):
            await asyncio.sleep(60)
    viewers = gateway.Viewers()
    viewers.connect("A", Dead())
    writes = []
    taker = takeover.Takeover(viewers, lambda: writes.append(taker.held))
    assert await asyncio.wait_for(taker.refusal("B", True, "Mac", True, 300), 1) is None
    assert taker.held == 1
    await asyncio.sleep(0.4)
    assert taker.held == 0 and writes == [0]


def test_flags_are_stripped_and_names_cleaned():
    f = takeover.split_flags
    assert f("a=1&styx_takeover=1&styx_dev=My%20Mac&b=2", "iPhone") == ("a=1&b=2", True, "My Mac", True)
    assert f("a=1&styx_takeover=0", "X11; Linux") == ("a=1", False, "Linux", False)
    assert f("styx_dev=%3Cb%3E%22%C3%A9%0A", "")[2] == "b"
    assert len(f("styx_dev=" + "x" * 80, "")[2]) == 32


def test_the_script_runs_before_any_other():
    html = takeover.inject('<html><head><script>1</script></head></html>')
    assert html.index("styx-takeover") < html.index("<script>1")


@pytest.mark.asyncio
async def test_webrtc_moves_the_same_way(tmp_path):
    from .test_gateway_webrtc import _pair as pair
    up, client, seen = await pair(tmp_path)

    async def sig(vid, *flags):
        q = "&".join((f"styx_vid={vid}", *flags))
        return await client.ws_connect(f"/api/webrtc/signaling/?{q}", headers=HDR)
    try:
        a = await sig("A", "styx_dev=Mac")
        await client.post("/styx/activity", json={"sid": "A"}, headers=HDR)
        await _closed_with(await sig("B", "styx_dev=iPad"), gateway.BUSY_CODE, reason="busy:Mac")
        told = asyncio.create_task(_closed_with(a, takeover.MOVED_CODE, reason="moved:iPad"))
        b = await sig("B", "styx_dev=iPad", "styx_takeover=1")
        await told
        assert not b.closed and not any("styx_" in q for q in seen)
        w1 = await sig("W1", "styx_dev=Mac", "role=viewer")
        told = asyncio.create_task(_closed_with(w1, takeover.MOVED_CODE, reason="moved:iPhone"))
        w2 = await sig("W2", "styx_dev=iPhone", "role=viewer")      # one watcher: the newest
        await told
        assert not w2.closed and not b.closed
    finally:
        await client.close()
        await up.close()
