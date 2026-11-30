//! The work journal, the window's half: what the owner saw and did that
//! desk-app cannot see, as `tracing` events with targets `desk_ui::*`.
//! desk-app owns the subscriber, the file, redaction, `session_start` /
//! `session_end` and every `Command` (CONTRACTS «Журнал работы»); main.rs
//! calls `desk_app::journal::init` and ends the session with [`end_reason`].
//!
//! Levels: info stays in a normal journal; debug only in a detailed one
//! (`settings.journal_detailed`, desk-app switches it). Never said here: a
//! chat message, an answer, a note, the sessionid, a typed path.
//!
//! The per-frame cost is one sample into a preallocated ring and a few
//! comparisons of `Copy` values and `Arc` pointers. A string is built only
//! when something changed, or once a minute for the summary.
//!
//! Targets: `desk_ui::startup` (the phases, `perf::trace`), `desk_ui::env`
//! (monitor, scale, renderer), `desk_ui::frames` (the minute summary, each
//! very slow frame), `desk_ui::memory`, `desk_ui::window` (focus, minimise,
//! size), `desk_ui::nav` (screens, days, tiles, shots, wizard pages),
//! `desk_ui::action` (presses that send no command), `desk_ui::shown`
//! (errors and notices in the words shown), `desk_ui::update`,
//! `desk_ui::tray`, `desk_ui::session`.

pub mod card;
pub mod frames;
#[cfg(windows)]
mod win;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use desk_app::chat::ChatItem;
use desk_app::{Command, Snapshot};
use desk_core::windows::WindowId;
use desk_core::wizard::StepId;
use eframe::egui;

use crate::chat::ChatsView;
use crate::i18n::tf;
use crate::update::{UpdateState, UpdateView};

pub use frames::{FrameSummary, Summary};

/// A summary of the frames every minute.
pub const SUMMARY_EVERY: Duration = Duration::from_secs(60);
/// Private memory every five minutes.
pub const MEMORY_EVERY: Duration = Duration::from_secs(300);
/// A new window size is journaled once it held this long (a drag is one line).
const RESIZE_SETTLE_S: f64 = 1.0;

// ---------------------------------------------------------------- screens

/// What fills the main area, as the journal names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Day,
    /// A screenshot open over the day.
    Shot,
    Chat,
    Settings,
    Diagnostics,
    Wizard,
    Help,
}

impl Screen {
    pub const ALL: [Screen; 7] = [
        Screen::Day,
        Screen::Shot,
        Screen::Chat,
        Screen::Settings,
        Screen::Diagnostics,
        Screen::Wizard,
        Screen::Help,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Screen::Day => "day",
            Screen::Shot => "shot",
            Screen::Chat => "chat",
            Screen::Settings => "settings",
            Screen::Diagnostics => "diagnostics",
            Screen::Wizard => "wizard",
            Screen::Help => "help",
        }
    }
}

// ---------------------------------------------------------------- the end

/// Why the window's session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EndReason {
    /// The window's × (or Alt+F4).
    WindowClosed = 0,
    /// «Выход» in the tray menu.
    TrayQuit = 1,
    /// «Установить»: the desk ends for the installer.
    UpdateInstall = 2,
    /// Windows is shutting down or the owner signs out (the session watch
    /// ends the journal itself: the process is not let back to `main`).
    OsShutdown = 3,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::WindowClosed => "window closed",
            EndReason::TrayQuit => "tray quit",
            EndReason::UpdateInstall => "update install",
            EndReason::OsShutdown => "os shutdown",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => EndReason::TrayQuit,
            2 => EndReason::UpdateInstall,
            3 => EndReason::OsShutdown,
            _ => EndReason::WindowClosed,
        }
    }
}

static END_REASON: AtomicU8 = AtomicU8::new(EndReason::WindowClosed as u8);

/// The reason the end will carry. A shutdown is never overwritten.
pub fn set_end_reason(r: EndReason) {
    // An explicit CAS loop: `fetch_update` is deprecated (renamed `try_update`)
    // on the newer toolchain Windows CI runs, and `try_update` is missing on ours.
    let mut cur = END_REASON.load(Ordering::SeqCst);
    while let Some(next) = next_reason(EndReason::from_u8(cur), r) {
        match END_REASON.compare_exchange(cur, next as u8, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => break,
            Err(seen) => cur = seen,
        }
    }
}

/// `r` replaces `cur`, except over a shutdown (`None` = keep).
fn next_reason(cur: EndReason, r: EndReason) -> Option<EndReason> {
    (cur != EndReason::OsShutdown).then_some(r)
}

pub fn end_reason() -> EndReason {
    EndReason::from_u8(END_REASON.load(Ordering::SeqCst))
}

/// Start what listens for the end of the Windows session (a hidden window:
/// WM_QUERYENDSESSION / WM_ENDSESSION). Nothing elsewhere.
pub fn watch_os_session() {
    #[cfg(windows)]
    win::start();
}

/// A command leaves: desk-app journals it (`command {cmd, …}`); the window
/// only notes what ends the process from inside desk-app.
pub fn on_command(cmd: &Command) {
    if matches!(cmd, Command::InstallUpdate) {
        // Unless it is blocked, desk-app starts the installer and ends the
        // process (`end_process("update: installer started")`).
        set_end_reason(EndReason::UpdateInstall);
    }
}

// ---------------------------------------------------------------- the observer

/// What the window shows this frame, as the observer compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    pub screen: Screen,
    pub date: Option<NaiveDate>,
    pub win: Option<WindowId>,
    /// The open screenshot: which list (`eu`/`us`/…), its index.
    pub shot: Option<(ShotList, usize)>,
    pub wizard_step: Option<StepId>,
}

/// A shot list's name, kept `Copy` (the lists are `eu`, `us`, `review`…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShotList([u8; 8]);

impl ShotList {
    pub fn new(s: &str) -> Self {
        let mut b = [0u8; 8];
        for (d, c) in b
            .iter_mut()
            .zip(s.bytes().filter(u8::is_ascii_alphanumeric))
        {
            *d = c;
        }
        Self(b)
    }

    pub fn as_str(&self) -> &str {
        let n = self.0.iter().position(|&c| c == 0).unwrap_or(8);
        std::str::from_utf8(&self.0[..n]).unwrap_or("")
    }
}

/// Watches the window from frame to frame and journals what changed.
#[derive(Default)]
pub struct Observer {
    frames: FrameSummary,
    since: Option<Instant>,
    memory_thread: bool,
    env_done: bool,
    seen: Option<Seen>,
    focused: Option<bool>,
    minimized: Option<bool>,
    size: Option<egui::Vec2>,
    size_pending: Option<(egui::Vec2, f64)>,
    errors: usize,
    errors_ptr: usize,
    tasks_ptr: usize,
    tasks: BTreeMap<&'static str, (bool, Option<bool>)>,
    update_ptr: usize,
    update: Option<(std::mem::Discriminant<UpdateState>, String)>,
    chats_ptr: usize,
    tvfix_ptr: usize,
    tvfix: Option<(&'static str, String)>,
    report_ptr: usize,
    report: Option<&'static str>,
    notices: BTreeMap<String, usize>,
}

fn ptr<T>(a: &Arc<T>) -> usize {
    Arc::as_ptr(a) as usize
}

impl Observer {
    /// Once per frame, at the top of `App::logic`: `cpu_ms` is the previous
    /// frame's CPU time, drawn on the screen this observer saw last.
    pub fn on_frame(&mut self, ctx: &egui::Context, cpu_ms: Option<f32>) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        if !self.memory_thread {
            self.memory_thread = true;
            start_memory_thread();
        }
        let screen = self.seen.map_or(Screen::Day, |s| s.screen);
        if let Some(ms) = cpu_ms {
            if self.frames.push(ms, screen) {
                tracing::warn!(
                    target: "desk_ui::frames",
                    ms = round1(ms),
                    screen = screen.as_str(),
                    "frames: very slow frame"
                );
            }
        }
        if now.duration_since(since) >= SUMMARY_EVERY {
            let window_s = now.duration_since(since).as_secs();
            self.since = Some(now);
            let s = self.frames.take();
            tracing::info!(
                target: "desk_ui::frames",
                window_s,
                frames = s.frames,
                p50 = round1(s.p50),
                p95 = round1(s.p95),
                p99 = round1(s.p99),
                max_ms = round1(s.max_ms),
                slow = s.slow,
                very_slow = s.very_slow,
                very_slow_on = %s.very_slow_on,
                "frames: summary"
            );
        }
        self.window(ctx);
    }

    /// Monitor, scale, theme, renderer: once, on the first frame.
    pub fn env(&mut self, ctx: &egui::Context, gl: Option<(String, String)>) {
        if self.env_done {
            return;
        }
        self.env_done = true;
        let (monitor, native_ppp, inner) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.monitor_size,
                v.native_pixels_per_point,
                v.inner_rect.map(|r| r.size()),
            )
        });
        let (renderer, version) = gl.unwrap_or_default();
        tracing::info!(
            target: "desk_ui::env",
            monitor = ?monitor.map(|m| [m.x.round(), m.y.round()]),
            dpi_scale = native_ppp,
            window = ?inner.map(|m| [m.x.round(), m.y.round()]),
            theme = ?ctx.theme(),
            font_scale = ctx.zoom_factor(),
            backend = BACKEND,
            gl_renderer = %renderer,
            gl_version = %version,
            "env: display"
        );
    }

    fn window(&mut self, ctx: &egui::Context) {
        const T: &str = "desk_ui::window";
        let (focused, minimized, size, time) = ctx.input(|i| {
            let v = i.viewport();
            (
                i.focused,
                v.minimized,
                v.inner_rect.map(|r| r.size()),
                i.time,
            )
        });
        if self.focused.is_some_and(|f| f != focused) {
            if focused {
                tracing::debug!(target: T, "window: focus");
            } else {
                tracing::debug!(target: T, "window: blur");
            }
        }
        self.focused = Some(focused);
        if let Some(m) = minimized {
            if self.minimized.is_some_and(|was| was != m) {
                if m {
                    tracing::info!(target: T, "window: minimized");
                } else {
                    tracing::info!(target: T, "window: restored");
                }
            }
            self.minimized = Some(m);
        }
        // A size is journaled once it held still; the first one is in `env`.
        if let Some(size) = size.filter(|s| s.x > 0.0 && s.y > 0.0) {
            match (self.size, self.size_pending) {
                (None, _) => self.size = Some(size),
                (Some(cur), None) if cur != size => self.size_pending = Some((size, time)),
                (Some(_), Some((p, _))) if p != size => self.size_pending = Some((size, time)),
                _ => {}
            }
            if let Some((p, t0)) = self.size_pending {
                if time - t0 >= RESIZE_SETTLE_S {
                    self.size_pending = None;
                    if self.size != Some(p) {
                        self.size = Some(p);
                        tracing::debug!(
                            target: T,
                            width = p.x.round(),
                            height = p.y.round(),
                            "window: resized"
                        );
                    }
                } else {
                    ctx.request_repaint_after(Duration::from_secs_f64(RESIZE_SETTLE_S));
                }
            }
        }
    }

    /// After the frame's logic: what is on screen, and what desk-app said.
    pub fn after(&mut self, seen: Seen, snap: &Snapshot, chats: &Arc<ChatsView>) {
        self.nav(seen);
        self.errors(snap);
        self.tasks(snap);
        self.update(&snap.update);
        self.chats(chats);
    }

    fn nav(&mut self, s: Seen) {
        const T: &str = "desk_ui::nav";
        let Some(was) = self.seen.replace(s) else {
            tracing::info!(target: T, screen = s.screen.as_str(), "nav: screen");
            return;
        };
        if was == s {
            return;
        }
        if was.screen != s.screen && !(was.screen == Screen::Shot || s.screen == Screen::Shot) {
            tracing::info!(target: T, screen = s.screen.as_str(), from = was.screen.as_str(), "nav: screen");
        }
        if was.date != s.date {
            if let Some(d) = s.date {
                tracing::info!(target: T, date = %d, "nav: day");
            }
        }
        if was.win != s.win {
            if let Some(w) = s.win {
                tracing::debug!(target: T, window = w.as_str(), "nav: tile");
            }
        }
        if was.shot != s.shot {
            match s.shot {
                Some((list, index)) => {
                    tracing::debug!(target: T, list = list.as_str(), index, "nav: shot open")
                }
                None => tracing::debug!(target: T, "nav: shot closed"),
            }
        }
        if was.wizard_step != s.wizard_step {
            if let Some(step) = s.wizard_step {
                tracing::info!(target: T, step = step.as_str(), "nav: wizard page");
            }
        }
    }

    /// The red strip over the day: each new error, in the words shown.
    fn errors(&mut self, snap: &Snapshot) {
        if ptr(&snap.errors) == self.errors_ptr {
            return;
        }
        self.errors_ptr = ptr(&snap.errors);
        if snap.errors.len() < self.errors {
            self.errors = 0; // trimmed
        }
        for e in &snap.errors[self.errors..] {
            let vars: Vec<(&str, &dyn std::fmt::Display)> = e
                .vars
                .iter()
                .map(|(k, v)| (k.as_str(), v as &dyn std::fmt::Display))
                .collect();
            let text = tf(&e.key, &vars);
            tracing::warn!(target: "desk_ui::shown", key = %e.key, text = %text, "shown: error");
        }
        self.errors = snap.errors.len();
    }

    fn tasks(&mut self, snap: &Snapshot) {
        const T: &str = "desk_ui::shown";
        if ptr(&snap.tasks) == self.tasks_ptr {
            return;
        }
        self.tasks_ptr = ptr(&snap.tasks);
        for (id, tv) in &snap.tasks.tasks {
            let now = (tv.running, tv.ok);
            let was = self.tasks.insert(id.as_str(), now);
            if was == Some(now) {
                continue;
            }
            let task = id.as_str();
            // desk-app journals the run itself; the window adds the words
            // the owner read under the task.
            if now == (false, Some(false)) {
                let text = crate::connect::diag::task_failure(tv);
                tracing::warn!(
                    target: T,
                    task,
                    key = %tv.error_key,
                    text = %text,
                    "shown: task failed"
                );
            }
        }
    }

    fn update(&mut self, up: &Arc<UpdateView>) {
        // `current` is empty until desk-app's first snapshot: nothing to say yet.
        if ptr(up) == self.update_ptr || up.current.is_empty() {
            return;
        }
        self.update_ptr = ptr(up);
        let (name, version) = update_name(&up.state);
        let key = (std::mem::discriminant(&up.state), version.to_owned());
        if self.update.as_ref() == Some(&key) {
            return;
        }
        self.update = Some(key);
        const T: &str = "desk_ui::update";
        match &up.state {
            UpdateState::Failed { error_key, detail } => {
                tracing::warn!(target: T, state = name, key = %error_key, detail = %detail, "update: block")
            }
            UpdateState::Blocked { reason, .. } => {
                // The installer did not start: the desk goes on.
                if end_reason() == EndReason::UpdateInstall {
                    set_end_reason(EndReason::WindowClosed);
                }
                tracing::info!(target: T, state = name, version, reason = ?reason, "update: block")
            }
            _ => {
                tracing::info!(target: T, state = name, version, current = %up.current, "update: block")
            }
        }
    }

    /// Every notice a chat shows (desk-app journals the turns).
    fn chats(&mut self, chats: &Arc<ChatsView>) {
        const T: &str = "desk_ui::shown";
        if ptr(chats) == self.chats_ptr {
            return;
        }
        self.chats_ptr = ptr(chats);
        for (id, tr) in &chats.transcripts {
            let notices = tr
                .items
                .iter()
                .filter(|i| matches!(i, ChatItem::Notice { .. }));
            let n = notices.clone().count();
            let seen = self.notices.insert(id.clone(), n);
            // The first look at a transcript is history, not news.
            let Some(seen) = seen else { continue };
            for item in notices.skip(seen) {
                if let ChatItem::Notice { key, vars } = item {
                    let vars: Vec<(&str, &dyn std::fmt::Display)> = vars
                        .iter()
                        .map(|(k, v)| (k.as_str(), v as &dyn std::fmt::Display))
                        .collect();
                    let text = tf(key, &vars);
                    tracing::warn!(target: T, chat = %id, key = %key, text = %text, "shown: chat notice");
                }
            }
        }
    }
}

impl Observer {
    /// The TradingView ladder and the report's sending, as they change.
    pub fn fixes(
        &mut self,
        tvfix: &Arc<crate::tvfix::TvFixView>,
        report: &Arc<crate::report::ReportView>,
    ) {
        use crate::report::ReportState;
        use crate::tvfix::TvFixState;
        if ptr(tvfix) != self.tvfix_ptr {
            self.tvfix_ptr = ptr(tvfix);
            let (name, step) = match &tvfix.state {
                TvFixState::Idle => ("idle", ""),
                TvFixState::Running { step } => ("running", step.as_str()),
                TvFixState::NeedsConfirm { question_key, .. } => {
                    ("needs_confirm", question_key.as_str())
                }
                TvFixState::Fixed { how_key, .. } => ("fixed", how_key.as_str()),
                TvFixState::Failed { summary_key, .. } => ("failed", summary_key.as_str()),
            };
            let key = (name, step.to_owned());
            if self.tvfix.as_ref() != Some(&key) {
                if self.tvfix.is_some() || name != "idle" {
                    match &tvfix.state {
                        TvFixState::Failed {
                            summary_key, vars, ..
                        } => {
                            let text = crate::tvfix::view::summary_text(summary_key, vars);
                            tracing::warn!(target: "desk_ui::shown", key = %summary_key, text = %text, "tvfix: failed")
                        }
                        _ => {
                            tracing::info!(target: "desk_ui::tvfix", state = name, step, "tvfix: state")
                        }
                    }
                }
                self.tvfix = Some(key);
            }
        }
        if ptr(report) != self.report_ptr {
            self.report_ptr = ptr(report);
            let name = match &report.state {
                ReportState::Idle => "idle",
                ReportState::Sending => "sending",
                ReportState::Sent { .. } => "sent",
                ReportState::Failed { .. } => "failed",
                ReportState::Saved { .. } => "saved",
            };
            if self.report != Some(name) {
                if self.report.is_some() || name != "idle" {
                    match &report.state {
                        ReportState::Sent { id } => {
                            tracing::info!(target: "desk_ui::report", id = %id, "report: sent")
                        }
                        ReportState::Failed { error_key, .. } => {
                            tracing::warn!(target: "desk_ui::report", key = %error_key, "report: failed")
                        }
                        _ => {
                            tracing::info!(target: "desk_ui::report", state = name, "report: state")
                        }
                    }
                }
                self.report = Some(name);
            }
        }
    }
}

/// The update state's name and version ("" without one).
pub fn update_name(s: &UpdateState) -> (&'static str, &str) {
    match s {
        UpdateState::Idle => ("idle", ""),
        UpdateState::Checking => ("checking", ""),
        UpdateState::UpToDate => ("up_to_date", ""),
        UpdateState::Available { version, .. } => ("available", version),
        UpdateState::Downloading { version, .. } => ("downloading", version),
        UpdateState::Ready { version } => ("ready", version),
        UpdateState::Blocked { version, .. } => ("blocked", version),
        UpdateState::Failed { .. } => ("failed", ""),
    }
}

#[cfg(feature = "glow")]
const BACKEND: &str = "glow";
#[cfg(not(feature = "glow"))]
const BACKEND: &str = "wgpu";

/// GL_RENDERER and GL_VERSION of the glow context (none under wgpu).
pub fn gl_strings(frame: &eframe::Frame) -> Option<(String, String)> {
    #[cfg(feature = "glow")]
    {
        use eframe::glow::HasContext as _;
        let gl = frame.gl()?;
        // SAFETY: two string queries on the context eframe made current for
        // this frame; nothing is written.
        let (r, v) = unsafe {
            (
                gl.get_parameter_string(eframe::glow::RENDERER),
                gl.get_parameter_string(eframe::glow::VERSION),
            )
        };
        Some((r, v))
    }
    #[cfg(not(feature = "glow"))]
    {
        let _ = frame;
        None
    }
}

fn round1(v: f32) -> f64 {
    (f64::from(v) * 10.0).round() / 10.0
}

/// Private memory every [`MEMORY_EVERY`], on its own thread: a minimised
/// window draws no frames, and memory is the thing to watch while it sits.
fn start_memory_thread() {
    let spawned = std::thread::Builder::new()
        .name("desk-journal-mem".into())
        .spawn(|| loop {
            let m = crate::perf::mem();
            tracing::info!(
                target: "desk_ui::memory",
                private_mb = m.private_mb.map(|v| (v * 10.0).round() / 10.0),
                ws_mb = m.ws_mb.map(|v| (v * 10.0).round() / 10.0),
                "memory: sample"
            );
            std::thread::sleep(MEMORY_EVERY);
        });
    if let Err(e) = spawned {
        tracing::warn!(target: "desk_ui::memory", error = %e, "no memory thread");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_shutdown_is_never_overwritten() {
        use EndReason::*;
        assert_eq!(next_reason(WindowClosed, TrayQuit), Some(TrayQuit));
        assert_eq!(next_reason(UpdateInstall, WindowClosed), Some(WindowClosed));
        assert_eq!(next_reason(OsShutdown, WindowClosed), None);
        for r in [WindowClosed, TrayQuit, UpdateInstall, OsShutdown] {
            assert_eq!(EndReason::from_u8(r as u8), r);
        }
        assert_eq!(OsShutdown.as_str(), "os shutdown");
    }

    /// Every event of `f`, as `target message k=v …` lines.
    pub(crate) fn capture(f: impl FnOnce()) -> Vec<String> {
        use std::sync::Mutex;
        use tracing::field::{Field, Visit};
        use tracing::span::{Attributes, Id, Record};
        use tracing::{Event, Metadata};

        struct Lines(String);
        impl Visit for Lines {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!(" {}={:?}", field.name(), value));
            }
        }
        #[derive(Default)]
        struct Capture(Arc<Mutex<Vec<String>>>);
        impl tracing::Subscriber for Capture {
            fn enabled(&self, _: &Metadata<'_>) -> bool {
                true
            }
            fn new_span(&self, _: &Attributes<'_>) -> Id {
                Id::from_u64(1)
            }
            fn record(&self, _: &Id, _: &Record<'_>) {}
            fn record_follows_from(&self, _: &Id, _: &Id) {}
            fn event(&self, e: &Event<'_>) {
                let mut l = Lines(e.metadata().target().to_owned());
                e.record(&mut l);
                self.0.lock().unwrap().push(l.0);
            }
            fn enter(&self, _: &Id) {}
            fn exit(&self, _: &Id) {}
        }
        let c = Capture::default();
        let lines = Arc::clone(&c.0);
        tracing::subscriber::with_default(c, f);
        let out = lines.lock().unwrap().clone();
        out
    }

    #[test]
    fn a_failed_task_and_an_error_are_journaled_in_the_words_shown() {
        use desk_app::tasks::{TaskId, TaskState};
        let mut snap = Snapshot::default();
        let mut o = Observer::default();
        let chats = Arc::new(ChatsView::default());
        let seen = Seen {
            screen: Screen::Settings,
            date: None,
            win: None,
            shot: None,
            wizard_step: None,
        };
        o.after(seen, &snap, &chats); // the first look is not news
        let mut tasks = (*snap.tasks).clone();
        tasks.tasks.insert(
            TaskId::SessionCheck,
            TaskState {
                ok: Some(false),
                error_key: "task.error.failed".into(),
                error_detail: "exit 3".into(),
                ..Default::default()
            },
        );
        snap.tasks = Arc::new(tasks);
        snap.errors = Arc::new(vec![desk_app::UserError::new("chat.error.no_vault")]);
        let lines = capture(|| o.after(seen, &snap, &chats));
        let all = lines.join("\n");
        assert_eq!(lines.len(), 2, "{all}");
        assert!(
            all.contains("shown: task failed") && all.contains("exit 3"),
            "{all}"
        );
        assert!(
            all.contains("shown: error") && all.contains("chat.error.no_vault"),
            "{all}"
        );
        let again = capture(|| o.after(seen, &snap, &chats));
        assert!(again.is_empty(), "said once: {again:?}");
    }

    #[test]
    fn the_summary_and_the_slow_frame_reach_the_journal() {
        let ctx = egui::Context::default();
        let mut o = Observer::default();
        let lines = capture(|| {
            o.on_frame(&ctx, Some(150.0));
            o.since = Some(Instant::now() - SUMMARY_EVERY);
            o.on_frame(&ctx, Some(2.0));
        });
        let frames: Vec<_> = lines
            .iter()
            .filter(|l| l.starts_with("desk_ui::frames"))
            .collect();
        assert_eq!(frames.len(), 2, "{lines:?}");
        assert!(
            frames[0].contains("frames: very slow frame") && frames[0].contains("screen=\"day\"")
        );
        assert!(frames[1].contains("frames=2") && frames[1].contains("very_slow_on=day:1"));
    }

    #[test]
    fn shot_lists_stay_short_and_plain() {
        assert_eq!(ShotList::new("eu").as_str(), "eu");
        assert_eq!(ShotList::new("review").as_str(), "review");
        assert_eq!(ShotList::new("a/b..c-long-name").as_str(), "abclongn");
    }
}
