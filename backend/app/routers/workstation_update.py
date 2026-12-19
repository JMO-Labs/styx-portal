"""Admin routes that order workstation agents to self-update, or hand a Windows
privacy-mode console back to the person at the machine.

Registered before the main workstations router so the literal
/agent-update-outdated path is not captured by /{ws_id}.
"""
from fastapi import APIRouter, Depends, HTTPException, Request, status
from sqlmodel import select
from sqlmodel.ext.asyncio.session import AsyncSession

from app.database import get_session
from app.models import User, Workstation
from app.schemas import PLATFORMS, WorkstationOut
from app.security.deps import require_admin
from app.services.audit import audit_request
from app.services.workstations import can_self_update, get_latest_agent_version, request_agent_update

router = APIRouter()


def _outdated(ws: Workstation, latest: str) -> bool:
    return bool(latest) and ws.agent_version not in ("", latest)


@router.post("/agent-update-outdated")
async def update_outdated(request: Request,
                          admin: User = Depends(require_admin),
                          session: AsyncSession = Depends(get_session)):
    latest = {p: get_latest_agent_version(p) for p in PLATFORMS}
    rows = (await session.exec(select(Workstation).where(
        Workstation.status == "online"))).all()
    n = 0
    for ws in rows:
        want = latest.get(ws.platform, "")
        if _outdated(ws, want) and can_self_update(ws.agent_version, ws.platform):
            request_agent_update(ws, want)
            session.add(ws)
            n += 1
    await audit_request(session, request, "workstation.agent_update_outdated",
                        user_id=admin.id, detail={"requested": n, "version": latest["linux"],
                                                  "versions": latest})
    await session.commit()
    return {"requested": n}


@router.post("/{ws_id}/agent-update", response_model=WorkstationOut)
async def update_one(ws_id: str, request: Request,
                     admin: User = Depends(require_admin),
                     session: AsyncSession = Depends(get_session)):
    from app.routers.workstations import _allowed_ids, _get_or_404, _out
    ws = await _get_or_404(session, ws_id)
    latest = get_latest_agent_version(ws.platform)
    if not latest:
        raise HTTPException(status.HTTP_409_CONFLICT, "Latest agent version unknown")
    if ws.agent_version == latest:
        raise HTTPException(status.HTTP_409_CONFLICT, "Agent is already up to date")
    if not can_self_update(ws.agent_version, ws.platform):
        raise HTTPException(status.HTTP_409_CONFLICT,
                            "Agent too old to update itself; run the manual update command once")
    request_agent_update(ws, latest)
    session.add(ws)
    await audit_request(session, request, "workstation.agent_update",
                        user_id=admin.id, resource=ws.id, detail={"version": latest})
    await session.commit()
    return _out(ws, await _allowed_ids(session, ws.id), latest_version=latest)


async def _order_hold(ws_id: str, cmd: str, request: Request, admin: User,
                      session: AsyncSession) -> WorkstationOut:
    from app.routers.workstations import _allowed_ids, _get_or_404, _out
    ws = await _get_or_404(session, ws_id)
    if ws.platform != "windows":
        raise HTTPException(status.HTTP_409_CONFLICT,
                            "Only Windows workstations hand the console back")
    ws.hold_cmd = cmd
    session.add(ws)
    await audit_request(session, request, f"workstation.hold_{cmd}",
                        user_id=admin.id, resource=ws.id)
    await session.commit()
    return _out(ws, await _allowed_ids(session, ws.id))


@router.post("/{ws_id}/release-to-local", response_model=WorkstationOut)
async def release_to_local(ws_id: str, request: Request,
                           admin: User = Depends(require_admin),
                           session: AsyncSession = Depends(get_session)):
    """End remote streams and privacy mode; refuse streams until the console is
    unlocked and locked again, or allow-remote."""
    return await _order_hold(ws_id, "release", request, admin, session)


@router.post("/{ws_id}/allow-remote", response_model=WorkstationOut)
async def allow_remote(ws_id: str, request: Request,
                       admin: User = Depends(require_admin),
                       session: AsyncSession = Depends(get_session)):
    return await _order_hold(ws_id, "resume", request, admin, session)
