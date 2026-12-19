import hashlib

import pytest

from app.services import artifacts
from app.services import workstations as sw
from app.services.artifacts import is_served_artifact
from app.services.workstations import build_update_manifest, get_latest_agent_version


@pytest.fixture
def cache(tmp_path, monkeypatch):
    monkeypatch.setattr(sw._settings, "ARTIFACT_CACHE_DIR", str(tmp_path))
    monkeypatch.setattr(artifacts._settings, "ARTIFACT_CACHE_DIR", str(tmp_path))
    sw._version_cache.clear()
    return tmp_path


def test_windows_version_read_from_cache(cache):
    (cache / "styx-agent-windows.version").write_text("0.1.2\n")
    assert get_latest_agent_version("windows") == "0.1.2"


def test_windows_version_missing_is_empty(cache):
    assert get_latest_agent_version("windows") == ""


def test_windows_manifest_lists_msi(cache):
    (cache / "styx-agent-windows.version").write_text("0.1.2\n")
    (cache / "styx-agent-0.1.2-x64.msi").write_bytes(b"MSI")
    m = build_update_manifest("windows")
    assert m == {"version": "0.1.2", "deps": {}, "files": [{
        "remote": "styx-agent-0.1.2-x64.msi", "local": "styx-agent-0.1.2-x64.msi",
                 "url": "/api/enroll/artifacts/styx-agent-0.1.2-x64.msi",
        "sha256": hashlib.sha256(b"MSI").hexdigest(), "size": 3}]}


def test_windows_manifest_without_msi_has_no_files(cache):
    (cache / "styx-agent-windows.version").write_text("0.1.2\n")
    assert build_update_manifest("windows") == {"version": "0.1.2", "files": [], "deps": {}}


def test_msi_served_and_others_rejected():
    assert is_served_artifact("styx-agent-0.1.2-x64.msi")
    assert is_served_artifact("wheelhouse-x86_64.tar.gz")
    assert not is_served_artifact("styx-agent-x.msi")
    assert not is_served_artifact("../x.msi")
    assert not is_served_artifact("styx-agent-0.1.2-x64.msi/../x")


@pytest.mark.asyncio
async def test_get_msi_artifact(client, cache):
    (cache / "styx-agent-0.1.2-x64.msi").write_bytes(b"MSI")
    r = await client.get("/api/enroll/artifacts/styx-agent-0.1.2-x64.msi")
    assert r.status_code == 200
    assert r.headers["content-type"].startswith("application/x-msi")
    assert r.content == b"MSI"


@pytest.mark.asyncio
async def test_missing_msi_is_503(client, cache):
    r = await client.get("/api/enroll/artifacts/styx-agent-0.1.2-x64.msi")
    assert r.status_code == 503


@pytest.mark.asyncio
async def test_get_windows_version_file(client, cache):
    """enroll.ps1 reads '<version> <msi sha256>' from here before it has any credentials."""
    (cache / "styx-agent-windows.version").write_text("0.1.2 " + "ab" * 32)
    assert is_served_artifact("styx-agent-windows.version")
    r = await client.get("/api/enroll/artifacts/styx-agent-windows.version")
    assert r.status_code == 200
    assert r.headers["content-type"].startswith("text/plain")
    assert r.text.split() == ["0.1.2", "ab" * 32]
    assert get_latest_agent_version("windows") == "0.1.2"
