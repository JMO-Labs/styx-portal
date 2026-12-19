//! Console session discovery and per-session facts.
use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSGetActiveConsoleSessionId, WTSQueryUserToken,
};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

/// The session attached to the physical console / VM display (`0xFFFFFFFF` = none).
pub fn console_session() -> Option<u32> {
    // SAFETY: no arguments, no preconditions.
    match unsafe { WTSGetActiveConsoleSessionId() } {
        0xFFFF_FFFF => None,
        id => Some(id),
    }
}

pub fn process_session(pid: u32) -> Option<u32> {
    let mut sid = 0u32;
    // SAFETY: `sid` is a valid out pointer.
    unsafe { ProcessIdToSessionId(pid, &mut sid) }
        .ok()
        .map(|()| sid)
}

/// The console user's Downloads folder. Needs SeTcbPrivilege (SYSTEM); `None` otherwise or
/// when nobody is logged on.
pub fn console_user_downloads() -> Option<PathBuf> {
    let session = console_session()?;
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out pointer; closed below.
    unsafe { WTSQueryUserToken(session, &mut token) }.ok()?;
    // SAFETY: `token` is a live user token; the returned string is CoTaskMem, freed once.
    let path = unsafe {
        let r = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, Some(token));
        let _ = CloseHandle(token);
        let p = r.ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    };
    path.map(PathBuf::from)
}
