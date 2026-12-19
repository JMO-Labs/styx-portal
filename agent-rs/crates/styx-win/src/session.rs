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

/// Is the console session's workstation locked? `Some(true)` also when nobody is logged on
/// (the login screen is what a passer-by sees). `None` when the state can't be read.
pub fn console_locked() -> Option<bool> {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW,
        WTSSessionInfoEx,
    };
    use windows::core::PWSTR;
    let session = console_session()?;
    let mut buf = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: valid out pointers; the buffer is WTS-allocated and freed below.
    unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            session,
            WTSSessionInfoEx,
            &mut buf,
            &mut len,
        )
    }
    .ok()?;
    let r = if (len as usize) < std::mem::size_of::<WTSINFOEXW>() {
        None
    } else {
        // SAFETY: the API returned a WTSINFOEXW of at least that size (checked above).
        let info = unsafe { std::ptr::read_unaligned(buf.0.cast::<WTSINFOEXW>()) };
        if info.Level != 1 {
            None
        } else {
            // SAFETY: Level 1 selects the `WTSInfoExLevel1` union member.
            let flags = unsafe { info.Data.WTSInfoExLevel1 }.SessionFlags;
            // WTS_SESSIONSTATE_LOCK = 0, UNLOCK = 1; anything else is unknown.
            match flags {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        }
    };
    // SAFETY: `buf` came from WTSQuerySessionInformationW.
    unsafe { WTSFreeMemory(buf.0.cast()) };
    r
}
