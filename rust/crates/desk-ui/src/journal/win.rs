//! The end of the Windows session, for the journal. Windows asks every
//! top-level window (a hidden one too, but not a message-only one) with
//! WM_QUERYENDSESSION and then ends the process soon after WM_ENDSESSION,
//! without waiting for `main` to return; winit does not pass either message
//! on. So a hidden window of our own, on its own thread, ends the journal
//! (`desk_app::journal::end_process`, which flushes) right there.

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    TranslateMessage, MSG, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW,
};

use super::{end_reason, set_end_reason, EndReason};

/// `lParam` of the two messages: the owner signs out rather than shuts down.
const ENDSESSION_LOGOFF: u32 = 0x8000_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Start the listener; a failure is journaled and nothing else happens.
pub fn start() {
    let spawned = std::thread::Builder::new()
        .name("desk-session-watch".into())
        .spawn(run);
    if let Err(e) = spawned {
        tracing::warn!(target: "desk_ui::session", error = %e, "no session watch");
    }
}

fn run() {
    // SAFETY: plain Win32 calls on this thread's own window; the class name
    // lives until the loop below ends, which is the end of the thread.
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("StrategyDeskSession");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            tracing::warn!(target: "desk_ui::session", "no session watch window");
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let logoff = (lparam as u32) & ENDSESSION_LOGOFF != 0;
    match msg {
        WM_QUERYENDSESSION => {
            tracing::info!(target: "desk_ui::session", logoff, "session: the OS asks to end it");
            1 // never in the way of a shutdown
        }
        WM_ENDSESSION => {
            if wparam != 0 {
                set_end_reason(EndReason::OsShutdown);
                tracing::info!(target: "desk_ui::session", logoff, "session: the OS ends it");
                // The process may be gone right after this returns: the end
                // and the flush happen here, not in `main`.
                let reason = if logoff {
                    "os logoff"
                } else {
                    end_reason().as_str()
                };
                desk_app::journal::end_process(reason);
            } else {
                tracing::info!(target: "desk_ui::session", "session: the OS goes on");
            }
            0
        }
        // SAFETY: the default handling of every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
