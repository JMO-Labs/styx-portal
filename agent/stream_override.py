"""Dev/harness selkies flag override shared by both engines (2.2.1 and 2.3)."""
import json
from pathlib import Path

STREAM_OVERRIDE = Path.home() / ".local/share/styx-agent/stream-override.json"


def apply_stream_override(argv: list, path: Path | None = None) -> list:
    """argv plus the selkies flags in `path` ({"args": [...]}), which win as
    the last value does. The stream A/B harness swaps encoder and bitrate this
    way and restarts only selkies, so the seat survives.
    ponytail: dev/harness hook; production settings still come from the portal."""
    try:
        extra = json.loads(Path(path or STREAM_OVERRIDE).read_text()).get("args", [])
    except (OSError, ValueError, AttributeError):
        return argv
    if not isinstance(extra, list) or not all(isinstance(a, str) for a in extra):
        return argv
    return argv + extra
