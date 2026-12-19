//! `styx-agent privacy-hook`: swallow physical keyboard and mouse input while a stream is active.
//!
//! Low-level hooks see every event system-wide on this desktop. Events injected through
//! `SendInput` (which is how the engine delivers the viewer's input) carry the injected flag and
//! pass; everything else is the person at the machine and is dropped. Ctrl+Alt+Del cannot be
//! intercepted by design, and the secure desktop is out of reach of any hook.
//!
//! Fail to locked: the hook never hands input back to an unlocked console. When the agent dies
//! it locks the workstation itself, keeps blocking, and exits only once the console is confirmed
//! locked. A hook whose agent is gone (marker removed by the restarted agent's recovery) exits as
//! soon as the console is locked.
use crate::session::console_locked;
use windows::Win32::Foundation::{HANDLE, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED,
    MSG, MSLLHOOKSTRUCT, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
};

/// Drop the event when it is real (not injected) input.
fn swallow(injected: bool) -> bool {
    !injected
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to a KBDLLHOOKSTRUCT valid for this call.
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if swallow(k.flags.0 & LLKHF_INJECTED.0 != 0) {
            return LRESULT(1);
        }
    }
    // SAFETY: forwarding the unchanged arguments.
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to an MSLLHOOKSTRUCT valid for this call.
        let m = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        if swallow(m.flags & LLMHF_INJECTED != 0) {
            return LRESULT(1);
        }
    }
    // SAFETY: forwarding the unchanged arguments.
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// How often the hook re-checks the lock and marker.
const POLL_MS: u32 = 500;

/// Install both hooks and pump messages until process `parent` exits (then lock, and exit once
/// locked) or until the console is locked and the privacy marker is gone.
pub fn run(parent: u32) -> Result<(), String> {
    // SAFETY: plain handle open; closed by process exit.
    let parent: HANDLE =
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent) }.map_err(|e| e.to_string())?;
    // SAFETY: the procs are `extern "system"` with the HOOKPROC signature; module = this exe.
    let (kb, ms) = unsafe {
        (
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0),
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0),
        )
    };
    let (kb, ms) = (
        kb.map_err(|e| e.to_string())?,
        ms.map_err(|e| e.to_string())?,
    );
    let marker = crate::privacy::marker_path();
    let mut parent_dead = false;
    loop {
        // SAFETY: wakes for the parent exiting (until it has), a queued message, or the poll tick.
        let r = unsafe {
            let handles: &[HANDLE] = if parent_dead { &[] } else { &[parent] };
            MsgWaitForMultipleObjects(Some(handles), false, POLL_MS, QS_ALLINPUT)
        };
        let locked = console_locked() == Some(true);
        if !parent_dead && r == WAIT_OBJECT_0 {
            // The agent is gone. Never release input onto an unlocked console.
            parent_dead = true;
            if !locked {
                // SAFETY: no arguments; locks the session this process runs in.
                let _ = unsafe { LockWorkStation() };
            }
        }
        if parent_dead {
            if locked {
                break;
            }
        } else if locked && !marker.exists() {
            break; // orphaned: the restarted agent's recovery locked and cleared the marker
        }
        let mut msg = MSG::default();
        // SAFETY: standard message pump; LL hooks run inside PeekMessage/GetMessage.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: `msg` was just filled in.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    // SAFETY: handles from SetWindowsHookExW, unhooked once.
    unsafe {
        let _ = UnhookWindowsHookEx(kb);
        let _ = UnhookWindowsHookEx(ms);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_injected_input_passes() {
        assert!(super::swallow(false));
        assert!(!super::swallow(true));
    }
}
