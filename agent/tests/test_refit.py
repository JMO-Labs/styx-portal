import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import refit  # noqa: E402


def test_clamp_bounds_and_even():
    assert refit.clamp(320, 200) == (642, 480)
    assert refit.clamp(9000, 5000) == (8190, 4350)
    assert refit.clamp(2553, 1295) == (2550, 1290)


def test_parse_resize():
    assert refit.parse_resize("r,2550x1290,primary") == (2550, 1290)
    assert refit.parse_resize("r,1920x1080") == (1920, 1080)
    for bad in ("r,1920,1080", "r,axb", "kd,65", "r,99999999x1", b"r,1x1", None):
        assert refit.parse_resize(bad) is None


def test_decide_tolerance_and_unknown_current():
    assert refit.decide((2560, 1300), (2550, 1290), 0, 100) is None      # within 16 px
    assert refit.decide((2550, 1290), (1920, 1080), 0, 100) == (2550, 1290)
    assert refit.decide((2550, 1290), None, 0, 100) == (2550, 1290)       # no seat-size yet
    assert refit.decide((100, 100), (642, 480), 0, 100) is None           # clamps to current


def test_decide_rate_limited():
    assert refit.decide((2550, 1290), (1920, 1080), 98, 100) == 1.0       # 2 s after last: wait 1 s
    assert refit.decide((2550, 1290), (1920, 1080), 96, 100) == (2550, 1290)
    assert refit.decide((1920, 1080), (1920, 1080), 98, 100) is None       # same size: nothing


def test_size_file_roundtrip_and_request(tmp_path):
    f = tmp_path / "seat-size"
    assert refit.read_size(f) is None
    refit.write_size(f, 2550, 1290)
    assert refit.read_size(f) == (2550, 1290)
    r = tmp_path / "refit-request"
    assert not refit.pending(r)
    refit.request(r, 1920, 1080)
    assert refit.pending(r) and refit.read_size(r) == (1920, 1080)
    refit.clear_request(r)
    refit.clear_request(r)                                              # idempotent
    assert not refit.pending(r)


def test_wait_for_request_returns_request_or_times_out(tmp_path):
    r = tmp_path / "refit-request"
    t = {"now": 0.0}
    clock = lambda: t["now"]                                            # noqa: E731

    def sleep(s):
        t["now"] += s
    assert refit.wait_for_request(r, 1.0, sleep=sleep, clock=clock) is None
    assert t["now"] >= 1.0
    refit.request(r, 1920, 1080)
    assert refit.wait_for_request(r, 1.0, sleep=sleep, clock=clock) == (1920, 1080)


def test_wait_for_request_clears_garbage(tmp_path):
    r = tmp_path / "refit-request"
    r.write_text("garbage")
    t = {"now": 0.0}
    assert refit.wait_for_request(r, 0.5, sleep=lambda s: t.update(now=t["now"] + s),
                                  clock=lambda: t["now"]) is None
    assert not r.exists()


def test_inject_reload():
    html = "<html><head></head><body></body></html>"
    out = refit.inject_reload(html, True)
    assert 'id="styx-refit"' in out and out.index("styx-refit") < out.index("</head>")
    assert "q.delete('socket_worker')" in out    # an older shim pinned the page socket; undo it
    assert "Resizing" in refit.HOLD_HTML
    assert refit.inject_reload(html, False) == html
    assert refit.inject_reload("<p>no head</p>", True) == "<p>no head</p>"


def test_differs():
    assert refit.differs((2550, 1290), (1920, 1080)) is True
    assert refit.differs((2560, 1300), (2550, 1290)) is False
    assert refit.differs((2550, 1290), None) is True


def test_hold_page_waits_instead_of_blind_reload():
    assert "styxWait()" in refit.HOLD_HTML and "X-Styx-Hold" in refit.HOLD_HTML
    assert "location.reload()},500" not in refit.HOLD_HTML


def test_wait_for_request_stops_early(tmp_path):
    t = {"now": 0.0}
    assert refit.wait_for_request(tmp_path / "r", 30, sleep=lambda s: t.update(now=t["now"] + s),
                                  clock=lambda: t["now"], stop=lambda: True) is None
    assert t["now"] == 0.0


def test_tagger_wraps_worker_postmessage_and_websocket():
    js = refit.RELOAD_JS
    assert "Worker.prototype.postMessage" in js and "window.WebSocket" in js and "styx_vid" in js
    for gone in ("new WebSocket(m.url)", "styx-resizing", "styx-busy"):
        assert gone not in js
    assert not hasattr(refit, "MARKER") and not hasattr(refit, "CLOSE_CODE")


def test_size_owner_first_viewer_wins_until_it_leaves():
    o = refit.SizeOwner()
    assert o.claim("a") and not o.claim("b") and o.claim("a")
    o.release("b")
    assert o.owner == "a"
    o.release("a")
    assert o.claim("b")


def test_reload_js_has_viewer_id_and_no_takeover():
    assert "styx_vid" in refit.RELOAD_JS
    assert "styx-takeover" not in refit.RELOAD_JS and "Fit to my window" not in refit.RELOAD_JS


def test_sizes_land_on_the_scale_grid():
    assert refit.clamp(4096, 2304) == (4092, 2304)  # Mutter offers 1.5x here, not at 4096
    assert refit.clamp(3344, 2304) == (3342, 2304)
    assert refit.differs((4096, 2304), (4096, 2304))  # a seat left off-grid gets refit
    assert not refit.differs((4096, 2304), (4092, 2304))  # and then stays put


def test_live_resize_keeps_the_pages_size_on_the_scales_step():
    assert [refit.grid_for(s) for s in (1.0, 1.5, 2.0, 3.0)] == [2, 6, 2, 6]
    assert refit.live_resize("r,2560x1288,primary", 2) == "r,2560x1288,primary"
    assert refit.live_resize("r,2560x1288", 6) == "r,2556x1284"
    assert refit.live_resize("r,100x100,primary", 2) == "r,642x480,primary"
    assert refit.decide((2560, 1288), (2560, 1288), 0, 100, 2) is None    # as asked: no refit


def test_live_settings_fit_the_size_a_page_opens_at():
    got = refit.live_settings({"initialClientWidth": 2561, "initialClientHeight": "9000", "x": 1}, 2)
    assert got == {"initialClientWidth": 2560, "initialClientHeight": 4352, "x": 1}
    for odd in ({}, {"initialClientWidth": None, "initialClientHeight": 5}, {"initialClientWidth": "a"}):
        assert refit.live_settings(odd, 2) == odd


def test_a_webrtc_page_that_scaled_its_stream_down_keeps_it():
    """2026-12-26: a 4112 px wide window streamed at 4080 and was refitted every 3 s."""
    assert refit.page_capped((4112, 2338), (4080, 2318))
    assert refit.page_capped((3840, 2560), (3760, 2506))            # by the picture's area
    for current in (None, (4112, 2338), (2560, 1456), (4080, 2000), (1920, 1092)):
        assert not refit.page_capped((4112, 2338), current)
