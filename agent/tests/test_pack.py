"""The page's files go out compressed, and their copies are kept."""
import gzip
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
pytest.importorskip("gateway")
pytest.importorskip("aiohttp")
import pack  # noqa: E402
from .test_gateway_misc import HDR, _gw  # noqa: E402

JS = b"const a = 1;\n" * 5000


async def _pair():
    from aiohttp import web
    from aiohttp.test_utils import TestClient, TestServer

    async def js(request):
        if request.headers.get("If-None-Match", "").removeprefix("W/") == '"v1"':
            return web.Response(status=304, headers={"ETag": '"v1"'})
        return web.Response(body=JS, content_type="text/javascript", headers={"ETag": '"v1"'})

    async def api(_request):
        return web.json_response({"a": "b" * 5000})

    async def page(_request):
        return web.Response(text="<html><head></head>" + "x" * 5000, content_type="text/html")
    app = web.Application()
    app.router.add_get("/assets/main-1.js", js)
    app.router.add_get("/selkies-core.js", js)
    app.router.add_get("/api/status", api)
    app.router.add_get("/", page)
    up = TestClient(TestServer(app), auto_decompress=False)
    await up.start_server()
    gw = await _gw(up)
    gw.session._auto_decompress = False
    return up, gw


@pytest.mark.asyncio
async def test_a_file_is_packed_for_a_browser_that_takes_it():
    pack._kept.clear()
    up, gw = await _pair()
    try:
        for _ in range(2):
            r = await gw.get("/assets/main-1.js", headers=HDR | {"Accept-Encoding": "gzip, br"})
            body = await r.read()
            assert r.headers["Content-Encoding"] == "gzip" and gzip.decompress(body) == JS
            assert int(r.headers["Content-Length"]) == len(body) < len(JS) / 10
            assert r.headers["ETag"] == 'W/"v1"' and r.headers["Vary"] == "Accept-Encoding"
            assert "immutable" in r.headers["Cache-Control"]
            assert r.content_type == "text/javascript"
        assert len(pack._kept) == 1
        r = await gw.get("/", headers=HDR | {"Accept-Encoding": "gzip"})
        assert b"<html>" in gzip.decompress(await r.read())
    finally:
        await gw.close()
        await up.close()


@pytest.mark.asyncio
async def test_what_is_not_to_be_packed_goes_as_it_is():
    up, gw = await _pair()
    try:
        for enc in ("identity", "gzip;q=0"):
            r = await gw.get("/selkies-core.js", headers=HDR | {"Accept-Encoding": enc})
            assert "Content-Encoding" not in r.headers and await r.read() == JS
            assert "Cache-Control" not in r.headers and r.headers["Vary"] == "Accept-Encoding"
        r = await gw.get("/api/status", headers=HDR | {"Accept-Encoding": "gzip"})
        assert "Content-Encoding" not in r.headers
        r = await gw.get("/selkies-core.js",
                         headers=HDR | {"Accept-Encoding": "gzip", "If-None-Match": 'W/"v1"'})
        assert r.status == 304
    finally:
        await gw.close()
        await up.close()
