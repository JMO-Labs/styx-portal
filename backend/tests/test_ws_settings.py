from app.services.ws_settings import is_v2_agent, resolve_stream_settings

SYS = {"WORKSTATION_IDLE_TIMEOUT_S": 900, "WORKSTATION_IDLE_WARN_LEAD_S": 60,
       "WORKSTATION_IDLE_TIMEOUT_ENABLED": True, "WORKSTATION_SEAT_WIDTH": 2560,
       "WORKSTATION_SEAT_HEIGHT": 1440}


def test_is_v2_agent():
    assert is_v2_agent("0.5.0") and is_v2_agent("0.6.2") and is_v2_agent("1.0.0")
    assert not is_v2_agent("0.4.11") and not is_v2_agent(None) and not is_v2_agent("junk")


def test_defaults_fill_and_overrides_win():
    eff = resolve_stream_settings({"framerate": 60, "idle_timeout_s": 300}, SYS, "0.5.0")
    assert eff["framerate"] == 60
    assert eff["idle_timeout_s"] == 300            # override wins
    assert eff["idle_warn_lead_s"] == 60           # default fills
    assert eff["seat_shell"] == "gnome"
    assert eff["seat_x11"] == "auto"
    assert (eff["seat_width"], eff["seat_height"]) == (2560, 1440)
    assert "cursor_workaround" not in eff


def test_old_h264_keys_alias_to_video_keys_for_v2():
    eff = resolve_stream_settings({"h264_crf": 22, "h264_streaming_mode": True,
                                   "h264_paintover_crf": 18}, SYS, "0.5.0")
    assert eff["video_crf"] == 22
    assert eff["video_streaming_mode"] is True
    assert eff["video_paintover_crf"] == 18


def test_new_video_key_beats_old_alias():
    eff = resolve_stream_settings({"h264_crf": 22, "video_crf": 30}, SYS, "0.5.0")
    assert eff["video_crf"] == 30


def test_v1_agent_gets_todays_shape_only():
    eff = resolve_stream_settings({"h264_crf": 22}, SYS, "0.4.11")
    assert eff["h264_crf"] == 22
    for k in ("seat_shell", "seat_x11", "seat_width", "video_crf"):
        assert k not in eff
    assert eff["idle_timeout_s"] == 900


def test_bad_seat_shell_falls_back_to_gnome():
    eff = resolve_stream_settings({"seat_shell": "kde"}, SYS, "0.5.0")
    assert eff["seat_shell"] == "gnome"


def test_removed_cursor_setting_row_is_ignored():
    """Old DBs still hold WORKSTATION_CURSOR_WORKAROUND; it must not leak or crash."""
    sys_settings = {**SYS, "WORKSTATION_CURSOR_WORKAROUND": True}
    eff = resolve_stream_settings({}, sys_settings, "0.6.0")
    assert "cursor_workaround" not in eff


def test_seat_x11_whitelist():
    assert resolve_stream_settings({"seat_x11": "off"}, SYS, "0.5.0")["seat_x11"] == "off"
    assert resolve_stream_settings({"seat_x11": "bogus"}, SYS, "0.5.0")["seat_x11"] == "auto"


def test_engine_defaults_to_rs():
    assert resolve_stream_settings({}, SYS, "0.5.0")["engine"] == "rs"


def test_engine_system_default_py():
    eff = resolve_stream_settings({}, {**SYS, "WORKSTATION_ENGINE": "py"}, "0.5.0")
    assert eff["engine"] == "py"


def test_engine_workstation_override_wins():
    eff = resolve_stream_settings({"engine": "py"}, {**SYS, "WORKSTATION_ENGINE": "rs"}, "0.5.0")
    assert eff["engine"] == "py"


def test_engine_bad_value_falls_back():
    eff = resolve_stream_settings({"engine": "x"}, {**SYS, "WORKSTATION_ENGINE": "py"}, "0.5.0")
    assert eff["engine"] == "py"


def test_windows_drops_seat_and_engine_keys():
    eff = resolve_stream_settings({"seat_shell": "gnome", "engine": "py"}, SYS, "0.1.0",
                                  platform="windows")
    assert not {"seat_shell", "seat_x11", "seat_width", "seat_height", "engine"} & eff.keys()


def test_windows_privacy_mode_default_and_override():
    assert resolve_stream_settings({}, SYS, "0.1.0", platform="windows")["privacy_mode"] is True
    assert resolve_stream_settings({"privacy_mode": False}, SYS, "0.1.0",
                                   platform="windows")["privacy_mode"] is False
    sys_off = {**SYS, "WORKSTATION_PRIVACY_MODE": False}
    assert resolve_stream_settings({}, sys_off, "0.1.0", platform="windows")["privacy_mode"] is False


def test_windows_010_gets_stream_and_webrtc_keys():
    eff = resolve_stream_settings({}, SYS, "0.1.0", platform="windows")
    assert "encoder" in eff and "transport" in eff


def test_windows_privacy_grace_follows_the_system_setting():
    assert resolve_stream_settings({}, SYS, "0.1.0", platform="windows")["privacy_grace_s"] == 120
    sys30 = {**SYS, "WORKSTATION_PRIVACY_GRACE_S": 30}
    assert resolve_stream_settings({}, sys30, "0.1.0", platform="windows")["privacy_grace_s"] == 30


def test_linux_has_no_privacy_mode():
    assert "privacy_mode" not in resolve_stream_settings({}, SYS, "1.0.1")
