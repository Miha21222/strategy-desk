//! The work journal, the window's half: what the owner saw and pressed, as
//! `tracing` events with targets `desk_ui::*`. desk-app owns the subscriber,
//! the file, the redaction and `session_start` (`desk_app::journal`, CONTRACTS
//! «Журнал работы»); this module decides WHAT the window says.
//!
//! What is never said: the sessionid, a chat message, an answer or a note
//! (only that it was sent), a login code, a chat's new title, any path the
//! owner typed except the vault's.
//!
//! The per-frame cost is one sample into a preallocated ring and a few
//! comparisons of `Copy` values and `Arc` pointers. A string is built only
//! when something changed, or once a minute for the summary.
//!
//! Targets: `desk_ui::session` (the end and its reason), `desk_ui::startup`
//! (the phases, `perf::trace`), `desk_ui::env` (monitor, scale, renderer),
//! `desk_ui::frames` (the minute summary, each very slow frame),
//! `desk_ui::memory`, `desk_ui::window` (focus, minimise, size),
//! `desk_ui::nav` (screens, days, tiles, shots, wizard pages),
//! `desk_ui::action` (commands by name), `desk_ui::shown` (errors and notices
//! the owner saw), `desk_ui::tasks`, `desk_ui::update`, `desk_ui::tray`.

pub mod card;
pub mod frames;
#[cfg(windows)]
mod win;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use desk_app::chat::{ChatCommand, ChatItem};
use desk_app::{Command, Snapshot};
use desk_core::settings::Settings;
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
    /// Windows is shutting down or the owner signs out.
    OsShutdown = 3,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::WindowClosed => "window_closed",
            EndReason::TrayQuit => "tray_quit",
            EndReason::UpdateInstall => "update_install",
            EndReason::OsShutdown => "os_shutdown",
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

/// «Подробный журнал»: presses, screens, the window and tasks that went
/// well. Off leaves the start, the end, errors, summaries and memory.
static DETAILED: AtomicBool = AtomicBool::new(true);

pub fn set_detailed(on: bool) {
    DETAILED.store(on, Ordering::Relaxed);
}

pub fn detailed() -> bool {
    DETAILED.load(Ordering::Relaxed)
}

static END_REASON: AtomicU8 = AtomicU8::new(EndReason::WindowClosed as u8);
static ENDED: AtomicBool = AtomicBool::new(false);
/// What flushes the journal's file (main.rs sets it with the journal's guard).
static FLUSH: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The reason the end will carry. A shutdown is never overwritten.
pub fn set_end_reason(r: EndReason) {
    let _ = END_REASON.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
        next_reason(EndReason::from_u8(cur), r).map(|r| r as u8)
    });
}

/// `r` replaces `cur`, except over a shutdown (`None` = keep).
fn next_reason(cur: EndReason, r: EndReason) -> Option<EndReason> {
    (cur != EndReason::OsShutdown).then_some(r)
}

pub fn end_reason() -> EndReason {
    EndReason::from_u8(END_REASON.load(Ordering::SeqCst))
}

/// How to push the journal to disk when the process is about to be ended
/// from outside (a Windows shutdown does not wait for `main` to return).
pub fn set_flush(f: Box<dyn Fn() + Send + Sync>) {
    let _ = FLUSH.set(f);
}

/// Journal the end once, with its reason, and flush.
pub fn session_end() {
    if ENDED.swap(true, Ordering::SeqCst) {
        return;
    }
    let reason = end_reason().as_str();
    tracing::info!(target: "desk_ui::session", reason, "session end");
    if let Some(f) = FLUSH.get() {
        f();
    }
}

/// Start what listens for the end of the Windows session (a hidden window:
/// WM_QUERYENDSESSION / WM_ENDSESSION). Nothing elsewhere.
pub fn watch_os_session() {
    #[cfg(windows)]
    win::start();
}

// ---------------------------------------------------------------- commands

/// Journal one command by its name. Contents never: no chat text, no
/// answers, no sessionid, no login code, no typed path but the vault.
pub fn command(cmd: &Command, before: &Settings) {
    const T: &str = "desk_ui::action";
    if matches!(cmd, Command::InstallUpdate) {
        // If it is not blocked, desk-app ends the process right after
        // starting the installer: the reason must already be set.
        set_end_reason(EndReason::UpdateInstall);
    }
    if !detailed() {
        return;
    }
    match cmd {
        Command::OpenDay(d) => tracing::info!(target: T, date = %d, "open_day"),
        Command::Today => tracing::info!(target: T, "today"),
        Command::WriteHumanRead {
            date,
            region,
            side,
            before_scale,
        } => tracing::info!(
            target: T,
            date = %date,
            region = ?region,
            side = ?side,
            before_scale,
            "write_human_read"
        ),
        Command::WriteDayAnswers { date, .. } => {
            tracing::info!(target: T, date = %date, "write_day_answers")
        }
        Command::LoadShot(_) => tracing::debug!(target: T, "load_shot"),
        Command::SetVault(v) => tracing::info!(target: T, vault = %v.display(), "set_vault"),
        Command::Chat(c) => chat_command(c),
        Command::CheckStatus => tracing::debug!(target: T, "check_status"),
        Command::LaunchTradingView => tracing::info!(target: T, "launch_tradingview"),
        Command::RunTask(id) => tracing::info!(target: T, task = id.as_str(), "run_task"),
        Command::TaskInput { id, .. } => {
            tracing::info!(target: T, task = id.as_str(), "task_input")
        }
        Command::StopTask(id) => tracing::info!(target: T, task = id.as_str(), "stop_task"),
        Command::SaveSettings(next) => {
            let changed = changed_settings(before, next);
            let vault =
                (before.vault != next.vault).then(|| next.vault.clone().unwrap_or_default());
            tracing::info!(
                target: T,
                changed = %changed,
                theme = ?next.theme,
                scale = next.scale,
                vault = vault.as_deref(),
                "save_settings"
            )
        }
        Command::SetTvSession(_) => tracing::info!(target: T, "set_tv_session"),
        Command::ClearTvSession => tracing::info!(target: T, "clear_tv_session"),
        Command::ClearRuntime => tracing::info!(target: T, "clear_runtime"),
        Command::RunPreflight => tracing::info!(target: T, "run_preflight"),
        Command::SkipStep(s) => tracing::info!(target: T, step = s.as_str(), "skip_step"),
        Command::FinishWizard => tracing::info!(target: T, "finish_wizard"),
        Command::CheckUpdate => tracing::info!(target: T, "check_update"),
        Command::DownloadUpdate => tracing::info!(target: T, "download_update"),
        Command::InstallUpdate => tracing::info!(target: T, "install_update"),
    }
}

fn chat_command(c: &ChatCommand) {
    const T: &str = "desk_ui::action";
    match c {
        ChatCommand::New { kind } => tracing::info!(target: T, kind = ?kind, "chat.new"),
        ChatCommand::OpenMacro { date } => {
            tracing::info!(target: T, date = %date, "chat.open_macro")
        }
        ChatCommand::Open { chat_id } => tracing::info!(target: T, chat = %chat_id, "chat.open"),
        ChatCommand::Send { chat_id, .. } => {
            tracing::info!(target: T, chat = %chat_id, "chat.send")
        }
        ChatCommand::SendMacro { date, .. } => {
            tracing::info!(target: T, date = %date, "chat.send_macro")
        }
        ChatCommand::Run { window, date } => {
            tracing::info!(target: T, window = window.as_str(), date = %date, "chat.run")
        }
        ChatCommand::Stop { chat_id } => tracing::info!(target: T, chat = %chat_id, "chat.stop"),
        ChatCommand::Rename { chat_id, .. } => {
            tracing::info!(target: T, chat = %chat_id, "chat.rename")
        }
        ChatCommand::Delete { chat_id } => {
            tracing::info!(target: T, chat = %chat_id, "chat.delete")
        }
    }
}

/// The names of the settings a save changes (`theme scale`), values never.
pub fn changed_settings(a: &Settings, b: &Settings) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut f = |changed: bool, name: &'static str| {
        if changed {
            out.push(name);
        }
    };
    f(a.vault != b.vault, "vault");
    f(a.claude_bin != b.claude_bin, "claude_bin");
    f(a.tvmcp_path != b.tvmcp_path, "tvmcp_path");
    f(a.cdp_port != b.cdp_port, "cdp_port");
    f(a.theme != b.theme, "theme");
    f(a.scale != b.scale, "scale");
    f(a.macro_mcp != b.macro_mcp, "macro_mcp");
    f(a.schedule != b.schedule, "schedule");
    f(a.setup_skipped != b.setup_skipped, "setup_skipped");
    f(
        a.setup_completed_at != b.setup_completed_at,
        "setup_completed_at",
    );
    f(a.tv_desktop_exe != b.tv_desktop_exe, "tv_desktop_exe");
    f(
        a.tv_session_verified_at != b.tv_session_verified_at,
        "tv_session_verified_at",
    );
    f(a.update_check != b.update_check, "update_check");
    f(a.tray_reminder != b.tray_reminder, "tray_reminder");
    out.join(" ")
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
    busy: BTreeMap<String, bool>,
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
                    "very slow frame"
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
                "frame summary"
            );
        }
        if detailed() {
            self.window(ctx);
        }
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
            "display"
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
                tracing::debug!(target: T, "focus");
            } else {
                tracing::debug!(target: T, "blur");
            }
        }
        self.focused = Some(focused);
        if let Some(m) = minimized {
            if self.minimized.is_some_and(|was| was != m) {
                if m {
                    tracing::info!(target: T, "minimize");
                } else {
                    tracing::info!(target: T, "restore");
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
                            "resize"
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
        let was = self.seen.replace(s);
        if !detailed() {
            return;
        }
        let Some(was) = was else {
            tracing::info!(target: T, screen = s.screen.as_str(), "screen");
            return;
        };
        if was == s {
            return;
        }
        if was.screen != s.screen && !(was.screen == Screen::Shot || s.screen == Screen::Shot) {
            tracing::info!(target: T, screen = s.screen.as_str(), from = was.screen.as_str(), "screen");
        }
        if was.date != s.date {
            if let Some(d) = s.date {
                tracing::info!(target: T, date = %d, "day");
            }
        }
        if was.win != s.win {
            if let Some(w) = s.win {
                tracing::info!(target: T, window = w.as_str(), "tile");
            }
        }
        if was.shot != s.shot {
            match s.shot {
                Some((list, index)) => {
                    tracing::info!(target: T, list = list.as_str(), index, "shot open")
                }
                None => tracing::info!(target: T, "shot close"),
            }
        }
        if was.wizard_step != s.wizard_step {
            if let Some(step) = s.wizard_step {
                tracing::info!(target: T, step = step.as_str(), "wizard page");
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
            tracing::warn!(target: "desk_ui::shown", key = %e.key, text = %text, "error");
        }
        self.errors = snap.errors.len();
    }

    fn tasks(&mut self, snap: &Snapshot) {
        const T: &str = "desk_ui::tasks";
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
            match now {
                (true, _) if detailed() => tracing::info!(target: T, task, "task started"),
                (false, Some(true)) if detailed() => tracing::info!(target: T, task, "task done"),
                (false, Some(false)) => {
                    let text = crate::connect::diag::task_failure(tv);
                    tracing::warn!(
                        target: T,
                        task,
                        key = %tv.error_key,
                        text = %text,
                        "task failed"
                    )
                }
                _ => {}
            }
        }
    }

    fn update(&mut self, up: &Arc<UpdateView>) {
        if ptr(up) == self.update_ptr {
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
                tracing::warn!(target: T, state = name, key = %error_key, detail = %detail, "update")
            }
            UpdateState::Blocked { reason, .. } => {
                // The installer did not start: the desk goes on.
                if end_reason() == EndReason::UpdateInstall {
                    set_end_reason(EndReason::WindowClosed);
                }
                tracing::info!(target: T, state = name, version, reason = ?reason, "update")
            }
            _ => tracing::info!(target: T, state = name, version, current = %up.current, "update"),
        }
    }

    /// Turns starting and ending, and every notice a chat shows.
    fn chats(&mut self, chats: &Arc<ChatsView>) {
        const T: &str = "desk_ui::shown";
        if ptr(chats) == self.chats_ptr {
            return;
        }
        self.chats_ptr = ptr(chats);
        for m in &chats.list {
            let was = match self.busy.get_mut(&m.id) {
                Some(b) => Some(std::mem::replace(b, m.busy)),
                None => {
                    self.busy.insert(m.id.clone(), m.busy);
                    None
                }
            };
            if !detailed() {
                continue;
            }
            if was.is_some_and(|b| b != m.busy) || (was.is_none() && m.busy) {
                if m.busy {
                    tracing::info!(target: "desk_ui::chat", chat = %m.id, "turn started");
                } else {
                    tracing::info!(
                        target: "desk_ui::chat",
                        chat = %m.id,
                        cost_usd = m.cost_usd,
                        "turn ended"
                    );
                }
            }
        }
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
                    tracing::warn!(target: T, chat = %id, key = %key, text = %text, "chat notice");
                }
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
                "memory"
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
        assert_eq!(OsShutdown.as_str(), "os_shutdown");
    }

    #[test]
    fn a_save_names_fields_not_values() {
        let a = Settings::default();
        let mut b = a.clone();
        b.tvmcp_path = "C:\\Users\\someone\\secret-place".into();
        b.scale = 1.25;
        let s = changed_settings(&a, &b);
        assert_eq!(s, "tvmcp_path scale");
        assert!(!s.contains("someone"));
    }

    /// Tests that touch the «Подробный журнал» global take this.
    pub(crate) static DETAILED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    fn commands_are_named_and_never_carry_what_was_typed() {
        use desk_app::chat::ChatKind;
        use desk_app::tasks::TaskId;
        let before = Settings::default();
        let mut next = before.clone();
        next.tvmcp_path = "D:\\typed\\by-owner".into();
        next.vault = Some("C:\\Vault".into());
        let date = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        let cmds = [
            Command::SetTvSession("sid-SECRET-1".into()),
            Command::TaskInput {
                id: TaskId::ClaudeLogin,
                text: "LOGIN-CODE-2".into(),
            },
            Command::Chat(ChatCommand::Send {
                chat_id: "c1".into(),
                text: "CHAT-TEXT-3".into(),
            }),
            Command::Chat(ChatCommand::SendMacro {
                date,
                text: "CHAT-TEXT-4".into(),
            }),
            Command::Chat(ChatCommand::Rename {
                chat_id: "c1".into(),
                title: "TITLE-5".into(),
            }),
            Command::Chat(ChatCommand::New {
                kind: ChatKind::Ask,
            }),
            Command::SaveSettings(Box::new(next)),
            Command::InstallUpdate,
        ];
        let _g = DETAILED_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_detailed(true);
        let lines = capture(|| {
            for c in &cmds {
                command(c, &before);
            }
        });
        let all = lines.join("\n");
        for secret in [
            "SECRET",
            "LOGIN-CODE",
            "CHAT-TEXT",
            "TITLE-5",
            "typed",
            "by-owner",
        ] {
            assert!(!all.contains(secret), "{secret} leaked:\n{all}");
        }
        assert_eq!(lines.len(), cmds.len(), "{all}");
        assert!(lines[0].contains("set_tv_session"), "{all}");
        assert!(
            lines[1].contains("task_input") && lines[1].contains("claude-login"),
            "{all}"
        );
        assert!(
            lines[6].contains("vault tvmcp_path") && lines[6].contains("C:\\\\Vault"),
            "{all}"
        );
        assert!(
            lines.iter().all(|l| l.starts_with("desk_ui::action")),
            "{all}"
        );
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
        assert!(frames[0].contains("very slow frame") && frames[0].contains("screen=\"day\""));
        assert!(frames[1].contains("frames=2") && frames[1].contains("very_slow_on=day:1"));
    }

    #[test]
    fn shot_lists_stay_short_and_plain() {
        assert_eq!(ShotList::new("eu").as_str(), "eu");
        assert_eq!(ShotList::new("review").as_str(), "review");
        assert_eq!(ShotList::new("a/b..c-long-name").as_str(), "abclongn");
    }
}
