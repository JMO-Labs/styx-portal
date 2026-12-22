"""Workstation thumbnail files: {SCREENSHOT_CACHE_DIR}/ws-{id}.jpg, atomic writes."""
import os
from pathlib import Path

from app.config import Settings

_settings = Settings()
MAX_BYTES = 512 * 1024
OWNER_HEADER = "X-Styx-Uid"


def path(ws_id: str) -> Path:
    return Path(_settings.SCREENSHOT_CACHE_DIR) / f"ws-{ws_id}.jpg"


def _owner(ws_id: str) -> Path:
    return path(ws_id).with_suffix(".owner")


def write(ws_id: str, data: bytes, user_id: str | None = None) -> None:
    """`user_id`: whose stream the picture shows; None where the agent captures the seat (Linux)."""
    p = path(ws_id)
    p.parent.mkdir(parents=True, exist_ok=True)
    if owner(ws_id) != user_id:
        delete(ws_id)       # never one user's picture under another's name, even for a moment
        if user_id is not None:
            _owner(ws_id).write_text(user_id)
    tmp = p.with_name(p.name + ".tmp")
    tmp.write_bytes(data)
    os.replace(tmp, p)


def owner(ws_id: str) -> str | None:
    try:
        return _owner(ws_id).read_text()
    except OSError:
        return None


def delete(ws_id: str) -> None:
    path(ws_id).unlink(missing_ok=True)
    _owner(ws_id).unlink(missing_ok=True)
