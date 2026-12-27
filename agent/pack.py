"""Gzip for the page's own files.

The Rust engine serves an unpacked web folder as it lies, so a first visit took 2.2 MB: 80 s on a
200 kbit/s link. Each file is compressed once and kept.
"""
import asyncio
import gzip

SUFFIXES = (".js", ".css", ".wasm", ".svg")
MAX_BYTES = 4 * 1024 * 1024
# (path, entity tag) -> gzip bytes. ponytail: a page has about a dozen; emptied when it is full.
_kept: dict[tuple[str, str], bytes] = {}
_KEEP = 64


def takes_gzip(headers) -> bool:
    for part in headers.get("Accept-Encoding", "").lower().split(","):
        name, _, q = part.partition(";")
        if name.strip() == "gzip":
            return q.replace(" ", "") not in ("q=0", "q=0.0", "q=0.00", "q=0.000")
    return False


def wanted(request, status: int, headers) -> bool:
    """Whether this answer is a file of the page that is worth packing."""
    return (request.method == "GET" and status == 200
            and request.path.endswith(SUFFIXES)
            and "Range" not in request.headers
            and "Content-Encoding" not in headers and "ETag" in headers
            and int(headers.get("Content-Length") or MAX_BYTES + 1) <= MAX_BYTES
            and takes_gzip(request.headers))


async def pack(path: str, body: bytes, headers) -> bytes:
    """The gzip of `body`, with `headers` changed to say so."""
    tag = headers["ETag"]
    packed = _kept.get((path, tag))
    if packed is None:
        packed = await asyncio.to_thread(gzip.compress, body, 6, mtime=0)
        if len(_kept) >= _KEEP:
            _kept.clear()
        _kept[(path, tag)] = packed
    headers["Content-Encoding"] = "gzip"
    if not tag.startswith("W/"):
        headers["ETag"] = "W/" + tag    # same content, other bytes
    return packed
