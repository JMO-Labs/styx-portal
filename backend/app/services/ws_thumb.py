"""Workstation thumbnail files: {SCREENSHOT_CACHE_DIR}/ws-{id}.jpg, atomic writes."""
import os
from pathlib import Path

from app.config import Settings

_settings = Settings()
MAX_BYTES = 512 * 1024


def path(ws_id: str) -> Path:
    return Path(_settings.SCREENSHOT_CACHE_DIR) / f"ws-{ws_id}.jpg"


def write(ws_id: str, data: bytes) -> None:
    p = path(ws_id)
    p.parent.mkdir(parents=True, exist_ok=True)
    tmp = p.with_name(p.name + ".tmp")
    tmp.write_bytes(data)
    os.replace(tmp, p)


def _owner(ws_id: str) -> Path:
    return path(ws_id).with_suffix(".owner")


def claim(ws_id: str, user_id: str) -> None:
    """The next picture is of `user_id`'s stream; one of somebody else's goes now."""
    if owner(ws_id) == user_id:
        return
    delete(ws_id)
    _owner(ws_id).parent.mkdir(parents=True, exist_ok=True)
    _owner(ws_id).write_text(user_id)


def owner(ws_id: str) -> str | None:
    """Whose stream the picture shows; None where the agent captures it itself (Linux seat)."""
    try:
        return _owner(ws_id).read_text()
    except OSError:
        return None


def delete(ws_id: str) -> None:
    path(ws_id).unlink(missing_ok=True)
    _owner(ws_id).unlink(missing_ok=True)
