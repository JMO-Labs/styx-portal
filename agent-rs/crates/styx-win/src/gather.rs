//! Bring back the windows a display took with it. A display that goes dark (a second screen
//! closed, the stream's displays given back to the physical ones) leaves the windows on it at
//! coordinates no active display covers, where nobody can reach them: Windows moves windows off
//! a display that is unplugged, not off one that is only made inactive. Run in the console
//! session (the display helper), on the user's own desktop, `Default`, which a thread of its own
//! attaches to: the desktop that takes input is the lock screen's while the console is locked,
//! as it is when a stream ends, and a process's own desktop is whatever started it named.
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_ENUMERATE, DESKTOP_READOBJECTS,
    DESKTOP_WRITEOBJECTS, GetThreadDesktop, OpenDesktopW, SetThreadDesktop,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowRect, IsHungAppWindow,
    IsIconic, IsWindowVisible, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, w};

/// Move every visible top-level window whose center no active display covers onto the primary
/// display's work area, centered and shrunk to fit. Returns how many were asked to move; hung
/// windows are left where they are.
pub fn gather() -> Result<usize, String> {
    // A fresh thread owns no window, as `SetThreadDesktop` requires; it is waited on for a
    // bounded time, since the agent holds its privacy state while the helper answers.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(on_user_desktop());
    });
    rx.recv_timeout(GATHER_WAIT)
        .map_err(|_| format!("window gathering took over {GATHER_WAIT:?}; left running"))?
}

/// How long [`gather`] waits for its thread.
const GATHER_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// [`gather_here`] with the calling thread attached to the user's desktop and then given back
/// its own.
fn on_user_desktop() -> Result<usize, String> {
    let access = DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0 | DESKTOP_ENUMERATE.0;
    // SAFETY: plain queries; the desktop opened is closed below, once the thread has left it.
    let own = unsafe { GetThreadDesktop(GetCurrentThreadId()) }
        .map_err(|e| format!("cannot read the helper's desktop: {e}"))?;
    let desk = unsafe { OpenDesktopW(w!("Default"), DESKTOP_CONTROL_FLAGS(0), false, access) }
        .map_err(|e| format!("cannot open the user's desktop: {e}"))?;
    // SAFETY: this thread has no windows or hooks; both desktops are live.
    let r = unsafe { SetThreadDesktop(desk) }
        .map_err(|e| format!("cannot attach to the user's desktop: {e}"))
        .and_then(|()| gather_here());
    // SAFETY: back on its own desktop, the thread no longer uses `desk`, which it closes.
    unsafe {
        let _ = SetThreadDesktop(own);
        let _ = CloseDesktop(desk);
    }
    r
}

/// [`gather`] on the calling thread's desktop.
fn gather_here() -> Result<usize, String> {
    let mut all: Vec<HWND> = Vec::new();
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the `Vec` below, alive and unaliased for the whole enumeration.
        unsafe { &mut *(l.0 as *mut Vec<HWND>) }.push(h);
        true.into()
    }
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut Vec<HWND> as isize)) }
        .map_err(|e| format!("cannot list windows: {e}"))?;
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries; `mi` is sized for the call.
    let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if !unsafe { GetMonitorInfoW(primary, &mut mi) }.as_bool() {
        return Err("no primary display".into());
    }
    let mut moved = 0;
    for h in all {
        // SAFETY: window queries on handles EnumWindows gave; a window gone since just fails.
        let skip = unsafe {
            !IsWindowVisible(h).as_bool()
                || IsIconic(h).as_bool()
                || IsHungAppWindow(h).as_bool()
                || GetWindow(h, GW_OWNER).is_ok()
                || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
        };
        let mut r = RECT::default();
        // SAFETY: as above; `r` is a valid out pointer.
        if skip || unsafe { GetWindowRect(h, &mut r) }.is_err() {
            continue;
        }
        let center = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        // SAFETY: plain query.
        if !unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONULL) }.is_invalid() {
            continue;
        }
        let (x, y, w, ht) = place(r, mi.rcWork);
        // Posted to the window's own thread, never waited on: the helper answers the agent
        // while it holds the privacy state, so no application may hold it.
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        // SAFETY: moves a window we enumerated; a failure (a window that refuses) is skipped.
        if unsafe { SetWindowPos(h, None, x, y, w, ht, flags) }.is_ok() {
            moved += 1;
        }
    }
    Ok(moved)
}

/// Where a window of rectangle `r` goes in work area `work`: its size, no larger than the area,
/// centered in it. `(x, y, width, height)`.
fn place(r: RECT, work: RECT) -> (i32, i32, i32, i32) {
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    let (w, h) = ((r.right - r.left).min(ww), (r.bottom - r.top).min(wh));
    (work.left + (ww - w) / 2, work.top + (wh - h) / 2, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_window_is_centered_in_the_work_area_and_never_larger_than_it() {
        let work = rect(0, 0, 1500, 820);
        assert_eq!(
            place(rect(1600, 100, 2400, 700), work),
            (350, 110, 800, 600)
        );
        assert_eq!(place(rect(1500, 0, 4000, 1400), work), (0, 0, 1500, 820));
    }
}
