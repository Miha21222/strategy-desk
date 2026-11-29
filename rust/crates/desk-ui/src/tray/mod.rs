//! The tray reminder (TZ item 24): a tray icon with «Открыть» / «Выход», and
//! at the start of each window a Windows notification; a click opens the
//! window on that day. Off by default (`tray_reminder`).
//!
//! The icon lives on its own thread with its own message loop (Win32,
//! `win.rs`), which also keeps the time: a minimised egui window is not
//! redrawn, so it could not. The UI hands it the settings and whether the
//! window is in front, and reads its events. Elsewhere than Windows there
//! is no tray: [`Tray::start`] does nothing.

pub mod reminder;
#[cfg(windows)]
mod win;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use chrono::NaiveDate;
use desk_core::settings::Settings;
use desk_core::windows::WindowId;

pub use reminder::Reminder;

/// What the tray asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// «Открыть» or a click on the icon.
    Open,
    /// A click on a reminder: this window of this day.
    OpenDay(NaiveDate, WindowId),
    /// «Выход».
    Quit,
}

/// What the tray thread reads (the UI writes).
#[derive(Debug, Default)]
pub struct Plan {
    pub settings: Settings,
    pub shown: BTreeSet<Reminder>,
}

/// Shared between the UI and the tray thread.
pub struct Shared {
    pub plan: Mutex<Plan>,
    /// The desk is in front: no reminder (it would only interrupt).
    pub focused: AtomicBool,
    pub events: Mutex<mpsc::Sender<TrayEvent>>,
    pub wake: Box<dyn Fn() + Send + Sync>,
}

/// The UI's side of the tray.
#[derive(Default)]
pub struct Tray {
    shared: Option<Arc<Shared>>,
    rx: Option<mpsc::Receiver<TrayEvent>>,
    #[cfg(windows)]
    handle: Option<win::Handle>,
    #[cfg(windows)]
    failed: bool,
}

impl Tray {
    pub fn running(&self) -> bool {
        self.shared.is_some()
    }

    /// Start or stop with the setting; keep the plan and the focus fresh.
    pub fn sync(&mut self, ctx: &eframe::egui::Context, on: bool, settings: &Settings) {
        match (on, self.running()) {
            (true, false) => self.start(ctx),
            (false, true) => self.stop(),
            _ => {}
        }
        if let Some(sh) = &self.shared {
            let focused = ctx.input(|i| i.focused);
            sh.focused.store(focused, Ordering::Relaxed);
            if let Ok(mut plan) = sh.plan.lock() {
                if plan.settings != *settings {
                    plan.settings = settings.clone();
                }
            }
        }
    }

    #[cfg(windows)]
    fn start(&mut self, ctx: &eframe::egui::Context) {
        // A failed start (no notification area) is not retried every frame.
        if self.failed {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        let shared = Arc::new(Shared {
            plan: Mutex::new(Plan::default()),
            focused: AtomicBool::new(false),
            events: Mutex::new(tx),
            wake: Box::new(move || c.request_repaint()),
        });
        match win::start(Arc::clone(&shared)) {
            Some(h) => {
                tracing::info!(target: "desk_ui::tray", "tray on");
                self.handle = Some(h);
                self.shared = Some(shared);
                self.rx = Some(rx);
            }
            None => {
                tracing::warn!(target: "desk_ui::tray", "no tray icon (no notification area?)");
                self.failed = true
            }
        }
    }

    /// No tray outside Windows.
    #[cfg(not(windows))]
    fn start(&mut self, _ctx: &eframe::egui::Context) {}

    pub fn stop(&mut self) {
        #[cfg(windows)]
        if let Some(h) = self.handle.take() {
            tracing::info!(target: "desk_ui::tray", "tray off");
            h.stop();
        }
        #[cfg(windows)]
        {
            self.failed = false;
        }
        self.shared = None;
        self.rx = None;
    }

    /// Events since the last frame.
    pub fn poll(&mut self) -> Vec<TrayEvent> {
        self.rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.stop();
    }
}
