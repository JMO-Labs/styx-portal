//! Locking the console and confirming it.
use crate::launch::spawn_as_console_user;
use crate::session::console_locked;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

const LOCK_CONFIRM: Duration = Duration::from_secs(3);

pub(crate) fn system_dir() -> Result<PathBuf, String> {
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a valid writable buffer; the call returns the length written.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("cannot find the system directory".into());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// `LockWorkStation` only locks the *calling process's* session, so it runs as the console user.
fn lock_once() -> Result<(), String> {
    if console_locked() == Some(true) {
        return Ok(());
    }
    let rundll = system_dir()?.join("rundll32.exe");
    match spawn_as_console_user(
        &rundll,
        &["user32.dll,LockWorkStation".to_string()],
        Duration::from_secs(5),
    ) {
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }
    let end = Instant::now() + LOCK_CONFIRM;
    while Instant::now() < end {
        if console_locked() == Some(true) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the session did not report locked".into())
}

/// Lock and confirm, retrying once.
pub(super) fn lock_confirmed() -> Result<(), String> {
    lock_once().or_else(|first| {
        tracing::warn!("lock not confirmed ({first}); retrying");
        lock_once()
    })
}
