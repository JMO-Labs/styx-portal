"""Agent artifact cache, served LAN-only to enrolling workstations.

Two kinds of artifacts:
- URL-backed: downloaded once from a pinned upstream URL, then cached.
- Prebuilt:   produced by scripts/build_agent_artifacts.sh on the server
  host and pre-placed in ARTIFACT_CACHE_DIR (the wheelhouse needs a
  manylinux build env). Never downloaded here.
"""
import asyncio
import hashlib
import re
from pathlib import Path

import httpx

from app.config import Settings

_settings = Settings()
_lock = asyncio.Lock()

# name -> upstream URL (None = prebuilt, must be pre-placed)
ARTIFACTS: dict[str, str | None] = {
    "wheelhouse-x86_64.tar.gz": None,
    # nwg-drawer (app grid) + nwg-dock binaries — built on the server because
    # they are absent from some distro repos (e.g. Ubuntu 24.04).
    "nwg-shell-x86_64.tar.gz": None,
    # selkies 2.3.0 Rust engine (upstream release, sha256 pinned below).
    "selkies-2.3.0-x86_64-linux-gnu.tar.gz":
        "https://github.com/selkies-project/selkies/releases/download/2.3.0/"
        "selkies-2.3.0-x86_64-linux-gnu.tar.gz",
    # The same version with docs/upstream applied and its web client in web/;
    # scripts/build_selkies_linux.sh. enroll.sh takes it before the upstream one.
    "selkies-2.3.0-styx-x86_64-linux-gnu.tar.gz": None,
    # Upstream 2.3.0 web client + PR #694; scripts/build_selkies_web.sh.
    # Remove once a selkies release contains #694.
    "selkies-web-2.3.0-styx1.tar.gz": None,
}

# name -> sha256 for URL-backed artifacts (from the release's SHA256SUMS)
ARTIFACT_SHA256: dict[str, str] = {
    "selkies-2.3.0-x86_64-linux-gnu.tar.gz":
        "ff9a276e0396d4630eb2d54311bfda35bba62ca0bdb717cba520e755d1a42530",
}


_MSI_RE = re.compile(r"^styx-agent-\d+\.\d+\.\d+-x64\.msi$")


def windows_msi_name(version: str) -> str:
    return f"styx-agent-{version}-x64.msi"


# "<version> <msi sha256>", written by agent-rs/installer/build-msi.ps1; enroll.ps1 reads it
# to learn which MSI to fetch (the portal's own manifest needs an agent token).
WINDOWS_VERSION_FILE = "styx-agent-windows.version"


def is_served_artifact(name: str) -> bool:
    return name in ARTIFACTS or name == WINDOWS_VERSION_FILE or bool(_MSI_RE.match(name))


class ArtifactMissing(Exception):
    pass


async def _download(url: str, dest: Path) -> None:
    async with httpx.AsyncClient(timeout=600, follow_redirects=True) as client:
        async with client.stream("GET", url) as resp:
            resp.raise_for_status()
            with open(dest, "wb") as f:
                async for chunk in resp.aiter_bytes():
                    f.write(chunk)


async def ensure_artifact(name: str) -> Path:
    if not is_served_artifact(name):
        raise ArtifactMissing(f"Unknown artifact: {name!r}")
    dest = Path(_settings.ARTIFACT_CACHE_DIR) / name
    if dest.is_file() and dest.stat().st_size > 0:
        return dest
    url = ARTIFACTS.get(name)  # MSIs and the version file are prebuilt: not in ARTIFACTS
    if url is None:
        raise ArtifactMissing(
            f"{name} not found in {_settings.ARTIFACT_CACHE_DIR}. Run "
            "scripts/build_agent_artifacts.sh on the server host to build it.")
    async with _lock:
        if dest.is_file() and dest.stat().st_size > 0:  # re-check under lock
            return dest
        dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = dest.with_suffix(".part")
        try:
            await _download(url, tmp)
            want = ARTIFACT_SHA256.get(name)
            if want and hashlib.sha256(tmp.read_bytes()).hexdigest() != want:
                raise ArtifactMissing(f"{name}: sha256 mismatch, download discarded")
            tmp.rename(dest)
        finally:
            tmp.unlink(missing_ok=True)
    return dest
