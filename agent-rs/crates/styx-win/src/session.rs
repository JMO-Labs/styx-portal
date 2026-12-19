//! Console session discovery and per-session facts.
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSGetActiveConsoleSessionId, WTSQueryUserToken,
};

/// Owned kernel handle.
pub(crate) struct Owned(pub HANDLE);
// SAFETY: kernel handles are process-wide ids, usable from any thread.
unsafe impl Send for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: we own the handle and close it exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Primary token of the console user. Needs SeTcbPrivilege (SYSTEM); `None` otherwise or
/// when nobody is logged on.
pub(crate) fn console_user_token() -> Option<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: valid out pointer; owned by the returned guard.
    unsafe { WTSQueryUserToken(console_session()?, &mut token) }.ok()?;
    Some(Owned(token))
}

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
