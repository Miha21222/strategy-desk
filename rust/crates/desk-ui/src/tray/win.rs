//! The Win32 half of the tray: a hidden window on its own thread with its
//! own message loop, a notification-area icon (`Shell_NotifyIconW`), its
//! menu, a 30-second timer that asks [`super::reminder::due`], and the
//! reminder itself as the icon's balloon — Windows 10/11 shows it as a
//! regular notification, and a click on it comes back to this window
//! (`NIN_BALLOONUSERCLICK`). No COM, no WinRT, nothing to register.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, TrackPopupMenu,
    TranslateMessage, IDI_APPLICATION, MF_STRING, MSG, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

use super::reminder::{due, text_key, Reminder};
use super::{Shared, TrayEvent};
use crate::i18n::t;

const WM_TRAY: u32 = WM_APP + 1;
const WM_STOP: u32 = WM_APP + 2;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 30_000;
const ICON_ID: u32 = 1;
const CMD_OPEN: usize = 1;
const CMD_QUIT: usize = 2;

/// The running tray's state, reachable from the window procedure.
struct Live {
    shared: Arc<Shared>,
    hwnd: isize,
    /// The last reminder shown: a click on the balloon opens it.
    last: Option<Reminder>,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// The UI's handle: stopping posts a message to the tray thread.
pub struct Handle {
    hwnd: isize,
}

impl Handle {
    pub fn stop(self) {
        // SAFETY: posting to a window handle is safe even if it is gone
        // (the call then fails and nothing happens).
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_STOP, 0, 0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copy `s` into a fixed UTF-16 field, cut to fit, zero-terminated.
fn fill(dst: &mut [u16], s: &str) {
    let n = dst.len().saturating_sub(1);
    for (i, c) in s.encode_utf16().take(n).enumerate() {
        dst[i] = c;
    }
}

fn send(ev: TrayEvent) {
    if let Ok(live) = LIVE.lock() {
        if let Some(l) = live.as_ref() {
            if let Ok(tx) = l.shared.events.lock() {
                let _ = tx.send(ev);
            }
            (l.shared.wake)();
        }
    }
}

/// Start the tray thread; `None` if the window or the icon could not be made.
pub fn start(shared: Arc<Shared>) -> Option<Handle> {
    let (tx, rx) = std::sync::mpsc::channel::<isize>();
    let spawned = std::thread::Builder::new()
        .name("desk-tray".into())
        .spawn(move || run(shared, tx));
    if spawned.is_err() {
        return None;
    }
    match rx.recv() {
        Ok(hwnd) if hwnd != 0 => Some(Handle { hwnd }),
        _ => None,
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn run(shared: Arc<Shared>, ready: std::sync::mpsc::Sender<isize>) {
    // SAFETY: plain Win32 calls on this thread's own window; every pointer
    // passed lives until the call returns (the class name is a static-like
    // local that outlives the window: the loop below runs to its end here).
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("StrategyDeskTray");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let title = wide("Strategy Desk");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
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
            let _ = ready.send(0);
            return;
        }
        if let Ok(mut live) = LIVE.lock() {
            *live = Some(Live {
                shared,
                hwnd: hwnd as isize,
                last: None,
            });
        }
        // The exe's own icon (resource 1, written by the installer build);
        // Windows' generic one when there is none.
        let mut icon = LoadIconW(hinst, std::ptr::without_provenance::<u16>(1));
        if icon.is_null() {
            icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        fill(&mut nid.szTip, "Strategy Desk");
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            DestroyWindow(hwnd);
            if let Ok(mut live) = LIVE.lock() {
                *live = None;
            }
            let _ = ready.send(0);
            return;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &nid);
        SetTimer(hwnd, TIMER_ID, TIMER_MS, None);
        let _ = ready.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The timer: is a reminder due, and is the desk behind other windows?
fn tick(hwnd: HWND) {
    let mut show = None;
    if let Ok(mut live) = LIVE.lock() {
        if let Some(l) = live.as_mut() {
            if let Ok(mut plan) = l.shared.plan.lock() {
                if let Some(r) = due(chrono::Utc::now(), &plan.settings, &plan.shown) {
                    plan.shown.insert(r);
                    let in_front = l.shared.focused.load(Ordering::Relaxed);
                    tracing::info!(
                        target: "desk_ui::tray",
                        date = %r.date,
                        window = r.window.as_str(),
                        in_front,
                        "reminder due"
                    );
                    if !in_front {
                        l.last = Some(r);
                        show = Some(r);
                    }
                }
            }
        }
    }
    if let Some(r) = show {
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        fill(&mut nid.szInfoTitle, "Strategy Desk");
        fill(&mut nid.szInfo, t(text_key(r.window)));
        // SAFETY: `nid` lives across the call.
        let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) } != 0;
        tracing::info!(target: "desk_ui::tray", window = r.window.as_str(), ok, "reminder shown");
    }
}

fn menu(hwnd: HWND) {
    // SAFETY: a menu made, shown and destroyed here; the strings live across
    // the calls that read them.
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let open = wide(t("tray.open"));
        let quit = wide(t("tray.quit"));
        AppendMenuW(m, MF_STRING, CMD_OPEN, open.as_ptr());
        AppendMenuW(m, MF_STRING, CMD_QUIT, quit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Without this the menu does not close when clicked elsewhere.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(m);
        match cmd as usize {
            CMD_OPEN => send(TrayEvent::Open),
            CMD_QUIT => send(TrayEvent::Quit),
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            tick(hwnd);
            0
        }
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is the low word of lParam.
            match (lparam as u32) & 0xffff {
                NIN_SELECT | WM_LBUTTONUP => send(TrayEvent::Open),
                NIN_BALLOONUSERCLICK => {
                    let last = LIVE
                        .lock()
                        .ok()
                        .and_then(|l| l.as_ref().and_then(|l| l.last));
                    match last {
                        Some(r) => send(TrayEvent::OpenDay(r.date, r.window)),
                        None => send(TrayEvent::Open),
                    }
                }
                WM_CONTEXTMENU | WM_RBUTTONUP => menu(hwnd),
                _ => {}
            }
            0
        }
        WM_STOP => {
            // SAFETY: this thread's own window and icon.
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                let nid = icon_data(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            if let Ok(mut live) = LIVE.lock() {
                if live.as_ref().is_some_and(|l| l.hwnd == hwnd as isize) {
                    *live = None;
                }
            }
            0
        }
        // SAFETY: the default handling of every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
