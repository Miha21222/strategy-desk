//! `AppHandle` / `Command` / `Snapshot` (CONTRACTS.md «desk-app ↔ desk-ui»).
//!
//! The UI never waits on anything: `send()` pushes onto an unbounded channel,
//! `snapshot()` clones a handful of `Arc`s under a read lock that is only ever
//! held for a field assignment. All work happens on a tokio runtime in one
//! background thread; disk reads, writes and `load_day` run on the blocking pool.
//!
//! Wired: `OpenDay` / `Today` (desk-core's `load_day` over `day_files`), the
//! watcher (only the changed file is read again), the day strip
//! (`MacroIndex`), `LoadShot`, the owner's two writes and `SetVault`. Chat,
//! status, TradingView and tasks answer `error.not_implemented`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{NaiveDate, Utc};
use desk_core::day::load_day;
use desk_core::vault::DayAnswerRegions;
use desk_core::{Day, DayInput, HumanSide, MacroIndex, Region};
use tokio::sync::mpsc;

use crate::chat::manager::{ChatMsg, Chats, Forward};
use crate::chat::store::{default_data_dir, ChatStore};
use crate::chat::{ChatCommand, ChatsView, ClaudeLaunch};
use crate::day::{self, DayMark};
use crate::diagnose;
use crate::fetch::Http;
use crate::ops::{next_prewindow, Ops};
use crate::paths;
use crate::secrets::{KeyringStore, SecretStore};
use crate::shots::{self, LoadedShot, ShotRefused};
use crate::status::{self, StatusLights};
use crate::tasks::{Forward as TaskForward, TaskEvent, TaskId, TasksView};
use crate::tv_launch::{self, LaunchError, Launched};
use crate::update::{self as upd, logic::Busy, Launcher, Step, UpdateEvent, UpdateView, Updater};
use crate::vault_write::{self, WriteError};
use crate::watch::{Changed, StateWatcher, WatchOptions};
use desk_core::preflight::{build_checks, Check};
use desk_core::settings::Settings;
use desk_core::wizard::{should_open_wizard, StepId};

/// How many errors the snapshot keeps (oldest dropped first).
pub const ERRORS_KEPT: usize = 20;

/// Bench hook (CONTRACTS «Хуки для замеров»): one stderr JSON line per new rev.
pub const BENCH_WATCH_ENV: &str = "DESK_BENCH_WATCH";

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    OpenDay(NaiveDate),
    Today,
    /// «Твой взгляд» → `state/human_read_<D>_<region>.json`.
    WriteHumanRead {
        date: NaiveDate,
        region: Region,
        side: HumanSide,
        before_scale: bool,
    },
    /// «Твой день» → `state/day_answers_<D>.json`.
    WriteDayAnswers {
        date: NaiveDate,
        regions: DayAnswerRegions,
        note: String,
    },
    /// Read a screenshot the open day names (vault-relative, a `MacroShot.path`)
    /// into `Snapshot::shots`, off the UI thread.
    LoadShot(String),
    /// Read another vault: watcher, day strip and the open day follow.
    SetVault(PathBuf),
    Chat(ChatCommand),
    /// Refresh the lights (on focus, on the button).
    CheckStatus,
    LaunchTradingView,
    /// Ids, never commands (rule of the old app).
    RunTask(TaskId),
    /// One line into a running `claude_login` (the code from the login page).
    TaskInput {
        id: TaskId,
        text: String,
    },
    StopTask(TaskId),
    /// «Настройки»: the whole settings; a changed vault is opened.
    SaveSettings(Box<Settings>),
    /// The TradingView sessionid, into the Credential Manager only.
    SetTvSession(String),
    ClearTvSession,
    /// «Очистить рантайм» (after the UI asked).
    ClearRuntime,
    /// «Проверить заново»: the whole check list (`Snapshot::checks`).
    RunPreflight,
    /// «Пропустить» on a wizard page (saved in the settings).
    SkipStep(StepId),
    /// «Готово»: the wizard does not open by itself again.
    FinishWizard,
    /// «Проверить обновления» (the daily check runs by itself when `update_check` is on).
    CheckUpdate,
    /// Download the version `Snapshot::update` offers, verified by its sha256.
    DownloadUpdate,
    /// Start the downloaded installer and end the desk, unless a chat turn, a
    /// task or a scheduled review is running (then `UpdateState::Blocked`).
    InstallUpdate,
    /// «Автоисправление TradingView» (0.4.0): the ladder of `tv_fix`.
    FixTradingView,
    /// The owner's answer to `TvFixState::NeedsConfirm`.
    TvFixConfirm(bool),
    /// A page in the default browser, allowlist only (`open_url`).
    OpenUrl(String),
    /// «Отчёт об ошибке»: one POST to the relay (`report`).
    SendBugReport(Box<crate::report::BugReport>),
    /// The same report as a zip at the chosen path.
    SaveBugReport(Box<crate::report::BugReport>, PathBuf),
}

impl Command {
    /// The journal's name of the command.
    pub fn name(&self) -> &'static str {
        match self {
            Command::OpenDay(_) => "OpenDay",
            Command::Today => "Today",
            Command::WriteHumanRead { .. } => "WriteHumanRead",
            Command::WriteDayAnswers { .. } => "WriteDayAnswers",
            Command::LoadShot(_) => "LoadShot",
            Command::SetVault(_) => "SetVault",
            Command::Chat(c) => c.name(),
            Command::CheckStatus => "CheckStatus",
            Command::LaunchTradingView => "LaunchTradingView",
            Command::RunTask(_) => "RunTask",
            Command::TaskInput { .. } => "TaskInput",
            Command::StopTask(_) => "StopTask",
            Command::SaveSettings(_) => "SaveSettings",
            Command::SetTvSession(_) => "SetTvSession",
            Command::ClearTvSession => "ClearTvSession",
            Command::ClearRuntime => "ClearRuntime",
            Command::RunPreflight => "RunPreflight",
            Command::SkipStep(_) => "SkipStep",
            Command::FinishWizard => "FinishWizard",
            Command::CheckUpdate => "CheckUpdate",
            Command::DownloadUpdate => "DownloadUpdate",
            Command::InstallUpdate => "InstallUpdate",
            Command::FixTradingView => "FixTradingView",
            Command::TvFixConfirm(_) => "TvFixConfirm",
            Command::OpenUrl(_) => "OpenUrl",
            Command::SendBugReport(_) => "SendBugReport",
            Command::SaveBugReport(..) => "SaveBugReport",
        }
    }

    /// Small arguments for the journal. Never a secret, never chat text or
    /// the owner's note (their lengths only); the owner's answers as ids.
    pub fn log_args(&self) -> String {
        match self {
            Command::OpenDay(d) => format!("date={d}"),
            Command::WriteHumanRead {
                date,
                region,
                side,
                before_scale,
            } => format!(
                "date={date} region={} side={side:?} before_scale={before_scale}",
                region.as_str()
            ),
            Command::WriteDayAnswers {
                date,
                regions,
                note,
            } => format!(
                "date={date} regions={} note_len={}",
                serde_json::to_string(regions).unwrap_or_default(),
                note.chars().count()
            ),
            Command::LoadShot(rel) => format!("path={rel}"),
            Command::SetVault(v) => format!("vault={}", v.display()),
            Command::Chat(c) => c.log_args(),
            Command::RunTask(id) | Command::StopTask(id) => format!("task={}", id.as_str()),
            Command::TaskInput { id, text } => {
                format!("task={} len={}", id.as_str(), text.chars().count())
            }
            Command::SetTvSession(v) => format!("len={}", v.trim().chars().count()),
            Command::SkipStep(id) => format!("step={id:?}"),
            Command::TvFixConfirm(yes) => format!("yes={yes}"),
            Command::OpenUrl(u) => format!("url={u}"),
            // Sizes and switches only: never the owner's text.
            Command::SendBugReport(r) | Command::SaveBugReport(r, _) => format!(
                "subject_len={} body_len={} reply_to={} screenshots={} journal={} context={}",
                r.subject.chars().count(),
                r.body.chars().count(),
                r.reply_to.as_deref().is_some_and(|a| !a.trim().is_empty()),
                r.screenshots.len(),
                r.include_journal,
                r.context.is_some()
            ),
            _ => String::new(),
        }
    }
}

/// A screenshot as the UI may find it in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotState {
    Ready(Arc<LoadedShot>),
    /// Not shown (missing, not a PNG, outside `indices-kb/shots/`); the tile stays empty.
    Refused(ShotRefused),
}

/// An error for the UI: an i18n key plus variables, never a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserError {
    pub key: String,
    pub vars: Vec<(String, String)>,
}

impl UserError {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            vars: Vec::new(),
        }
    }

    pub fn var(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.vars.push((k.into(), v.into()));
        self
    }
}

/// The picture the UI draws. Cheap to clone: `Arc`s and a counter.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub day: Option<Arc<Day>>,
    pub days_index: Arc<Vec<DayMark>>,
    /// The `MacroIndex` behind `days_index`; carries `no-vault` / `no-state-dir`.
    pub index: Arc<MacroIndex>,
    /// Screenshots asked for with `LoadShot`, by vault-relative path. Only
    /// the open day's are kept.
    pub shots: Arc<HashMap<String, ShotState>>,
    pub chats: Arc<ChatsView>,
    pub status: Arc<StatusLights>,
    pub tasks: Arc<TasksView>,
    pub settings: Arc<Settings>,
    /// «Диагностика» / the wizard's list, from `desk_core::preflight::build_checks`.
    pub checks: Arc<Vec<Check>>,
    /// When `checks` was gathered (ms); 0 = not yet.
    pub checks_at: i64,
    /// The wizard was never finished: open it by itself.
    pub first_run: bool,
    /// The only thing about the sessionid that leaves desk-app.
    pub has_tv_session: bool,
    /// The updater (stage 7, CONTRACTS «Обновления»).
    pub update: Arc<UpdateView>,
    /// «Автоисправление TradingView» (0.4.0).
    pub tv_fix: Arc<crate::tv_fix::TvFixView>,
    /// «Отчёт об ошибке» (0.4.0).
    pub report: Arc<crate::report::ReportView>,
    pub errors: Arc<Vec<UserError>>,
    /// Bumps on every change.
    pub rev: u64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            day: None,
            days_index: Arc::default(),
            index: Arc::new(no_vault_index()),
            shots: Arc::default(),
            chats: Arc::default(),
            status: Arc::default(),
            tasks: Arc::default(),
            settings: Arc::default(),
            checks: Arc::default(),
            checks_at: 0,
            first_run: false,
            has_tv_session: false,
            update: Arc::default(),
            tv_fix: Arc::default(),
            report: Arc::default(),
            errors: Arc::default(),
            rev: 0,
        }
    }
}

fn no_vault_index() -> MacroIndex {
    MacroIndex::new("", None::<std::iter::Empty<&str>>)
}

/// i18n keys this module produces (plus `WriteError::key`).
pub mod keys {
    pub const NOT_IMPLEMENTED: &str = "error.not_implemented";
    pub const VAULT_NOT_SET: &str = "error.vault.not_set";
    pub const VAULT_READ_FAILED: &str = "error.vault.read_failed";
    pub const VAULT_WRITE_FAILED: &str = "error.vault.write_failed";
    pub const WATCH_FAILED: &str = "error.vault.watch_failed";
}

/// What the background starts with. TODO(stage 6): read from the store.
#[derive(Debug, Clone, Default)]
pub struct AppConfig {
    pub vault: Option<PathBuf>,
    pub watch: WatchOptions,
    /// Where chats are stored; `None` = `<platform data dir>/strategy-desk-rs`.
    pub data_dir: Option<PathBuf>,
    /// How a chat's `claude` is started (tests and benches; empty in production).
    pub claude: ClaudeLaunch,
    /// The credential store; `None` = the OS one (keyring). Tests pass a
    /// `MemoryStore`.
    pub secrets: Option<Arc<dyn SecretStore>>,
    /// `strategy-desk.exe` for the scheduled jobs; `None` = this process's exe.
    pub exe: Option<PathBuf>,
    /// The Electron `config.json` imported on the first start. `None` = the
    /// platform's one when `data_dir` is the default, nothing otherwise (a
    /// test's temp data dir must not read the owner's real config).
    pub import_from: Option<PathBuf>,
    /// The updater's network and process side; `None` = the real ones.
    pub update: Option<UpdateDeps>,
}

/// Test seams of the updater (and of the uv download, which shares `http`).
#[derive(Clone)]
pub struct UpdateDeps {
    pub http: Arc<dyn Http>,
    pub launcher: Arc<dyn Launcher>,
    /// «This is an installed desk» (the automatic check and the install).
    pub installed: bool,
    /// The running version.
    pub current: String,
}

impl std::fmt::Debug for UpdateDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateDeps")
            .field("installed", &self.installed)
            .field("current", &self.current)
            .finish_non_exhaustive()
    }
}

/// Chat snapshots are published at most this often (≤ 30/s, CONTRACTS).
pub const CHAT_FRAME: Duration = Duration::from_millis(34);

type Repaint = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    snap: RwLock<Snapshot>,
    repaint: RwLock<Option<Repaint>>,
    bench_watch: bool,
    /// Publishes (and chat events folded into them) since the last journal
    /// summary, which is written at most once a minute.
    stats: std::sync::Mutex<PublishStats>,
}

struct PublishStats {
    since: std::time::Instant,
    publishes: u64,
    chat_events: u64,
}

impl Default for PublishStats {
    fn default() -> Self {
        Self {
            since: std::time::Instant::now(),
            publishes: 0,
            chat_events: 0,
        }
    }
}

/// How often the journal gets the snapshot summary.
const PUBLISH_SUMMARY: Duration = Duration::from_secs(60);

impl Shared {
    /// Apply a change and wake the UI. Callers only call this with a real
    /// change, so `rev` and the repaint move together.
    fn publish(&self, f: impl FnOnce(&mut Snapshot)) {
        let rev = {
            // A poisoned lock means a panic mid-assignment of Arcs; the
            // snapshot is still a valid value, keep serving it.
            let mut s = self.snap.write().unwrap_or_else(|e| e.into_inner());
            f(&mut s);
            s.rev += 1;
            s.rev
        };
        self.count_publish(rev);
        if self.bench_watch {
            let ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            eprintln!("{}", bench_line(rev, ms));
        }
        let cb = self
            .repaint
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cb) = cb {
            cb();
        }
    }

    fn count_publish(&self, rev: u64) {
        let mut st = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        st.publishes += 1;
        if st.since.elapsed() >= PUBLISH_SUMMARY {
            tracing::debug!(
                publishes = st.publishes,
                chat_events = st.chat_events,
                rev,
                secs = st.since.elapsed().as_secs(),
                "snapshot: publishes (chat events coalesced into them)"
            );
            *st = PublishStats::default();
        }
    }

    fn count_chat_event(&self) {
        self.stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .chat_events += 1;
    }

    fn read<T>(&self, f: impl FnOnce(&Snapshot) -> T) -> T {
        f(&self.snap.read().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The update state in a few words (no release notes in the journal).
fn update_state_name(s: &upd::UpdateState) -> String {
    use upd::UpdateState as U;
    match s {
        U::Idle => "idle".into(),
        U::Checking => "checking".into(),
        U::UpToDate => "up_to_date".into(),
        U::Available { version, .. } => format!("available {version}"),
        U::Downloading {
            version,
            done,
            total,
        } => format!("downloading {version} {done}/{total}"),
        U::Ready { version } => format!("ready {version}"),
        U::Blocked { version, reason } => format!("blocked {version} {reason:?}"),
        U::Failed { error_key, detail } => format!("failed {error_key}: {detail}"),
    }
}

/// `{"bench":"watch","rev":N,"t_unix_ms":…}` (docs/rust/PERF.md).
fn bench_line(rev: u64, t_unix_ms: u128) -> String {
    format!(r#"{{"bench":"watch","rev":{rev},"t_unix_ms":{t_unix_ms}}}"#)
}

enum Msg {
    Cmd(Command),
    Chat(ChatMsg),
    Status(StatusLights),
    Preflight(Vec<Check>, i64),
    Task(TaskEvent),
    TvLaunched(Result<Launched, LaunchError>),
    Update(UpdateEvent),
    TvFix(crate::tv_fix::TvFixEvent),
    Report(crate::report::ReportState),
    /// A watcher's report; `gen` names the vault it watched.
    Changed(u64, Changed),
}

/// The UI's only door into desk-app.
pub struct AppHandle {
    tx: Option<mpsc::UnboundedSender<Msg>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl AppHandle {
    /// The desk on one vault (desk-ui passes `--vault` / `DESK_VAULT`).
    pub fn new(vault: PathBuf) -> std::io::Result<Self> {
        Self::start(AppConfig {
            vault: Some(vault),
            ..AppConfig::default()
        })
    }

    /// Start the background thread and its runtime.
    pub fn start(cfg: AppConfig) -> std::io::Result<Self> {
        let bench_watch = std::env::var_os(BENCH_WATCH_ENV).is_some_and(|v| v == "1");
        let shared = Arc::new(Shared {
            snap: RwLock::new(Snapshot::default()),
            repaint: RwLock::new(None),
            bench_watch,
            stats: std::sync::Mutex::new(PublishStats::default()),
        });
        let (tx, rx) = mpsc::unbounded_channel();
        // current_thread: the app's own work is small and mostly waiting;
        // blocking file I/O goes to tokio's blocking pool.
        let rt = tokio::runtime::Builder::new_current_thread()
            // Blocking work is file reads and process waits: a few threads are
            // plenty, and each idle one keeps its stack committed (owner's memory budget).
            .max_blocking_threads(4)
            .enable_all()
            .build()?;
        let vault_override = cfg.vault.is_some();
        let actor = Actor {
            shared: Arc::clone(&shared),
            vault: cfg.vault,
            watch_opts: cfg.watch,
            vault_override,
            import_from: cfg.import_from.or_else(|| {
                cfg.data_dir
                    .is_none()
                    .then(paths::electron_config)
                    .flatten()
            }),
            secrets: cfg.secrets,
            exe: cfg.exe,
            update_deps: cfg.update,
            updater: None,
            started_at: Utc::now().timestamp_millis(),
            ops: None,
            status_busy: false,
            status_again: false,
            preflight_busy: false,
            preflight_again: false,
            data_dir: cfg.data_dir,
            launch: cfg.claude,
            chats: None,
            // Weak: the loop must end when the UI drops its handle.
            weak: tx.downgrade(),
            watcher: None,
            watch_gen: 0,
            open: None,
            input: DayInput::new(),
            keys: HashSet::new(),
            errors: Vec::new(),
            errors_total: 0,
            tv_fix_answers: None,
        };
        let thread = std::thread::Builder::new()
            .name("desk-app".into())
            .spawn(move || {
                rt.block_on(actor.run(rx));
                // Child processes are `kill_on_drop`; give tasks a moment.
                rt.shutdown_timeout(std::time::Duration::from_secs(1));
            })?;
        Ok(Self {
            tx: Some(tx),
            shared,
            thread: Some(thread),
        })
    }

    /// Never blocks. After shutdown the command is dropped.
    pub fn send(&self, cmd: Command) {
        if let Some(tx) = &self.tx {
            if tx.send(Msg::Cmd(cmd)).is_err() {
                tracing::warn!("app: command after the background stopped");
            }
        }
    }

    /// The latest picture.
    pub fn snapshot(&self) -> Snapshot {
        self.shared.read(Snapshot::clone)
    }

    /// Called (from the background thread) after every `rev` change.
    pub fn set_repaint(&self, f: Box<dyn Fn() + Send + Sync>) {
        *self
            .shared
            .repaint
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::from(f));
    }
}

impl Drop for AppHandle {
    fn drop(&mut self) {
        // Closing the channel ends the actor (everything else holds only a
        // weak sender), then the thread is joined.
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Actor {
    shared: Arc<Shared>,
    vault: Option<PathBuf>,
    watch_opts: WatchOptions,
    data_dir: Option<PathBuf>,
    launch: ClaudeLaunch,
    /// `AppConfig::vault` was given: the settings' vault does not apply.
    vault_override: bool,
    import_from: Option<PathBuf>,
    secrets: Option<Arc<dyn SecretStore>>,
    exe: Option<PathBuf>,
    update_deps: Option<UpdateDeps>,
    /// Built with the ops (it needs the data dir).
    updater: Option<Updater>,
    /// When this desk started (ms): the first automatic check waits a minute.
    started_at: i64,
    /// Settings, secrets, tasks, runtime; built at the start of the loop.
    ops: Option<Ops>,
    status_busy: bool,
    status_again: bool,
    preflight_busy: bool,
    preflight_again: bool,
    /// Built inside the runtime (its writer is a task).
    chats: Option<Chats>,
    weak: mpsc::WeakUnboundedSender<Msg>,
    watcher: Option<StateWatcher>,
    /// Bumped per watcher, so a late report about the previous vault is dropped.
    watch_gen: u64,
    open: Option<NaiveDate>,
    /// The open day's files, kept so a change re-reads one file only.
    input: DayInput,
    /// `day_files(open)` as a set.
    keys: HashSet<String>,
    errors: Vec<UserError>,
    /// Every error ever pushed (the list above is capped): a command's outcome.
    errors_total: u64,
    /// The running auto-fix ladder's answer channel (`TvFixConfirm`).
    tv_fix_answers: Option<mpsc::UnboundedSender<bool>>,
}

impl Actor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>) {
        let t0 = std::time::Instant::now();
        tracing::info!(
            vault = ?self.vault,
            vault_override = self.vault_override,
            data_dir = ?self.data_dir,
            "app: background loop starting"
        );
        self.start_ops();
        self.start_watcher();
        self.refresh_index().await;
        self.start_chats().await;
        // The lights and the checks: once at start, then on events (no polling loop).
        self.refresh_all();
        tracing::info!(
            ms = t0.elapsed().as_millis() as u64,
            vault = ?self.vault,
            "app: background loop ready"
        );
        let mut last_chat_publish = tokio::time::Instant::now() - CHAT_FRAME;
        loop {
            let dirty = self.chats.as_ref().is_some_and(|c| c.is_dirty())
                || self.ops.as_ref().is_some_and(|o| o.tasks_dirty);
            let due =
                dirty.then(|| (last_chat_publish + CHAT_FRAME).max(tokio::time::Instant::now()));
            let prewindow = self.prewindow_instant();
            let update_due = self.update_instant();
            tokio::select! {
                // Biased: under a flood of driver events the frame still comes.
                biased;
                _ = async { tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)).await }, if due.is_some() => {
                    self.publish_chats();
                    self.publish_tasks();
                    last_chat_publish = tokio::time::Instant::now();
                }
                _ = async { tokio::time::sleep_until(update_due.unwrap_or_else(tokio::time::Instant::now)).await }, if update_due.is_some() => {
                    self.update_press(Command::CheckUpdate);
                }
                _ = async { tokio::time::sleep_until(prewindow.unwrap_or_else(tokio::time::Instant::now)).await }, if prewindow.is_some() => {
                    self.refresh_status();
                    // Past the minute, so the next one is the next window's.
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                msg = rx.recv() => match msg {
                    None => break,
                    Some(Msg::Cmd(c)) => self.logged_command(c).await,
                    Some(Msg::Chat(m)) => {
                        self.shared.count_chat_event();
                        let vault = self.vault.clone();
                        if let Some(chats) = self.chats.as_mut() {
                            if let Err(e) = chats.on_msg(m, vault.as_deref(), Utc::now()) {
                                self.error(e);
                            }
                        }
                    }
                    Some(Msg::Changed(g, names)) if g == self.watch_gen => {
                        tracing::debug!(n = names.len(), files = ?names, "watch: batch");
                        self.changed(names).await
                    }
                    Some(Msg::Changed(..)) => {}
                    Some(Msg::Status(lights)) => self.on_status(lights),
                    Some(Msg::Preflight(checks, at)) => self.on_preflight(checks, at),
                    Some(Msg::Task(ev)) => self.on_task(ev),
                    Some(Msg::Update(ev)) => self.on_update(ev),
                    Some(Msg::TvFix(crate::tv_fix::TvFixEvent::View(v))) => {
                        let done = !v.state.busy();
                        let v = Arc::new(v);
                        self.shared.publish(|s| s.tv_fix = v);
                        if done {
                            self.tv_fix_answers = None;
                            self.refresh_all();
                        }
                    }
                    Some(Msg::TvFix(crate::tv_fix::TvFixEvent::SetPort(p))) => {
                        if let Some(mut next) = self.ops.as_ref().map(|o| o.settings.clone()) {
                            next.cdp_port = p;
                            self.save_settings(next).await;
                        }
                    }
                    Some(Msg::Report(state)) => {
                        let v = Arc::new(crate::report::ReportView { state });
                        self.shared.publish(|s| s.report = v);
                    }
                    Some(Msg::TvLaunched(r)) => {
                        match &r {
                            Ok(l) => tracing::info!(launched = ?l, "tradingview: launch finished"),
                            Err(e) => tracing::error!(error = ?e, key = e.key(), "tradingview: launch failed"),
                        }
                        if let Err(e) = r {
                            self.error(UserError::new(e.key()));
                        }
                        self.refresh_all();
                    }
                },
            }
        }
        tracing::info!("app: the UI dropped its handle, stopping");
        self.watcher = None;
        if let Some(chats) = self.chats.take() {
            chats.close().await;
        }
        tracing::info!("app: background loop stopped");
    }

    /// One command, with its name, small args, outcome and duration in the journal.
    async fn logged_command(&mut self, c: Command) {
        let (name, args) = (c.name(), c.log_args());
        if let Command::SetTvSession(v) | Command::TaskInput { text: v, .. } = &c {
            // A cookie or a login code: masked before anything can log it.
            crate::journal::set_secrets(&[v]);
        }
        let (t, e0) = (std::time::Instant::now(), self.errors_total);
        self.command(c).await;
        let ms = t.elapsed().as_millis() as u64;
        if self.errors_total > e0 {
            let key = self
                .errors
                .last()
                .map(|e| e.key.clone())
                .unwrap_or_default();
            tracing::warn!(cmd = name, args = %args, ms, outcome = "error", error_key = %key, "command");
        } else {
            tracing::info!(cmd = name, args = %args, ms, outcome = "ok", "command");
        }
    }

    async fn start_chats(&mut self) {
        let Some(dir) = self.data_dir.clone().or_else(default_data_dir) else {
            self.error(
                UserError::new(crate::chat::model::keys::STORE).var("detail", "no data dir"),
            );
            return;
        };
        let weak = self.weak.clone();
        let forward: Forward = Arc::new(move |m| {
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::Chat(m));
            }
        });
        let mut chats = Chats::new(ChatStore::new(&dir), self.launch.clone(), forward);
        if let Err(e) = chats.load_list().await {
            self.error(e);
        }
        if let Some(o) = self.ops.as_ref() {
            chats.set_env(o.chat_env());
        }
        self.chats = Some(chats);
    }

    fn publish_chats(&mut self) {
        if let Some(view) = self.chats.as_mut().and_then(Chats::take_view) {
            self.shared.publish(|s| s.chats = view);
        }
    }

    fn start_watcher(&mut self) {
        // Stop the old one first: its thread is joined on drop.
        self.watcher = None;
        self.watch_gen += 1;
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let (tx, gen) = (self.weak.clone(), self.watch_gen);
        match StateWatcher::start_with(&vault, self.watch_opts, move |names| {
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(Msg::Changed(gen, names));
            }
        }) {
            Ok(w) => {
                tracing::info!(vault = %vault.display(), gen, "watch: watching state/");
                self.watcher = Some(w)
            }
            Err(e) => self.error(UserError::new(keys::WATCH_FAILED).var("detail", e.to_string())),
        }
    }

    async fn command(&mut self, cmd: Command) {
        match cmd {
            Command::OpenDay(date) => self.open_day(date).await,
            Command::Today => {
                let today = Utc::now()
                    .with_timezone(&chrono_tz::Europe::Kyiv)
                    .date_naive();
                self.open_day(today).await;
            }
            Command::LoadShot(rel) => self.load_shot(rel).await,
            Command::SetVault(v) => {
                self.set_vault(v).await;
                self.refresh_all();
            }
            Command::WriteHumanRead {
                date,
                region,
                side,
                before_scale,
            } => {
                let name = vault_write::OwnerFile::HumanRead { date, region }
                    .file_name()
                    .unwrap_or_default();
                self.write(name, move |vault| {
                    vault_write::write_human_read(
                        vault,
                        date,
                        region,
                        side,
                        before_scale,
                        Utc::now(),
                    )
                    .map(drop)
                })
                .await
            }
            Command::WriteDayAnswers {
                date,
                regions,
                note,
            } => {
                let name = vault_write::OwnerFile::DayAnswers { date }
                    .file_name()
                    .unwrap_or_default();
                self.write(name, move |vault| {
                    vault_write::write_day_answers(vault, date, regions, &note, Utc::now())
                        .map(drop)
                })
                .await
            }
            Command::Chat(c) => {
                let now = Utc::now();
                let today = now.with_timezone(&chrono_tz::Europe::Kyiv).date_naive();
                let vault = self.vault.clone();
                let res = match self.chats.as_mut() {
                    Some(chats) => chats.command(c, vault.as_deref(), today, now).await,
                    None => Err(UserError::new(crate::chat::model::keys::STORE)),
                };
                if let Err(e) = res {
                    self.error(e);
                }
            }
            Command::CheckStatus => self.refresh_status(),
            Command::LaunchTradingView => self.launch_tv(),
            Command::RunTask(id) => {
                let (vault, fwd) = (self.vault.clone(), self.task_forward());
                if let Some(o) = self.ops.as_mut() {
                    o.run_task(id, vault.as_deref(), fwd);
                }
            }
            Command::TaskInput { id, text } => {
                if let Some(o) = self.ops.as_ref() {
                    o.task_input(id, &text);
                }
            }
            Command::StopTask(id) => {
                if let Some(o) = self.ops.as_ref() {
                    o.stop_task(id);
                }
            }
            Command::SaveSettings(next) => self.save_settings(*next).await,
            Command::SetTvSession(v) => {
                let r = self.ops.as_mut().map(|o| o.set_tv_session(&v));
                self.after_ops(r);
            }
            Command::ClearTvSession => {
                let r = self.ops.as_mut().map(Ops::clear_tv_session);
                self.after_ops(r);
            }
            Command::ClearRuntime => {
                let r = self.ops.as_mut().map(Ops::clear_runtime);
                self.after_ops(r);
            }
            Command::RunPreflight => self.refresh_preflight(),
            Command::SkipStep(id) => {
                let r = self.ops.as_mut().map(|o| o.skip_step(id));
                self.after_ops(r);
            }
            Command::FinishWizard => {
                let r = self.ops.as_mut().map(|o| o.finish_wizard(Utc::now()));
                self.after_ops(r);
            }
            Command::FixTradingView => self.fix_tv(),
            Command::TvFixConfirm(yes) => {
                let asking = self.shared.read(|s| {
                    matches!(
                        s.tv_fix.state,
                        crate::tv_fix::TvFixState::NeedsConfirm { .. }
                    )
                });
                if let (true, Some(tx)) = (asking, self.tv_fix_answers.as_ref()) {
                    let _ = tx.send(yes);
                }
            }
            Command::OpenUrl(url) => {
                tokio::task::spawn_blocking(move || crate::open_url::open(&url));
            }
            Command::SendBugReport(r) => self.report(*r, None),
            Command::SaveBugReport(r, to) => self.report(*r, Some(to)),
            c @ (Command::CheckUpdate | Command::DownloadUpdate | Command::InstallUpdate) => {
                self.update_press(c)
            }
        }
    }

    // ------------------------------------------------------------ 0.4.0

    /// Start the auto-fix ladder, unless one runs.
    fn fix_tv(&mut self) {
        if self.shared.read(|s| s.tv_fix.state.busy()) {
            return;
        }
        let Some(o) = self.ops.as_ref() else { return };
        let (port, exe) = (o.settings.cdp_port, o.settings.tv_desktop_exe.clone());
        let (tx, rx) = mpsc::unbounded_channel();
        self.tv_fix_answers = Some(tx);
        let weak = self.weak.clone();
        let report: crate::tv_fix::Report = Arc::new(move |ev| {
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::TvFix(ev));
            }
        });
        let start = Arc::new(crate::tv_fix::TvFixView {
            state: crate::tv_fix::TvFixState::Running {
                step: "tvfix.step.probe".into(),
            },
            steps: Vec::new(),
        });
        self.shared.publish(|s| s.tv_fix = start);
        tokio::spawn(crate::tv_fix::run(port, exe, rx, report));
    }

    /// Send (or save) a bug report off the loop, one at a time.
    fn report(&mut self, r: crate::report::BugReport, save_to: Option<PathBuf>) {
        use crate::report::{ReportState, ReportView};
        if self.shared.read(|s| s.report.state == ReportState::Sending) {
            return;
        }
        let sending = Arc::new(ReportView {
            state: ReportState::Sending,
        });
        self.shared.publish(|s| s.report = sending);
        let http = self
            .ops
            .as_ref()
            .map(|o| Arc::clone(&o.http))
            .unwrap_or_else(crate::fetch::default_http);
        let weak = self.weak.clone();
        tokio::task::spawn_blocking(move || {
            let state = match save_to {
                Some(to) => match crate::report::save(&r, &to) {
                    Ok(()) => ReportState::Saved { path: to },
                    Err(e) => e.into(),
                },
                None => match crate::report::send(http.as_ref(), crate::report::report_url(), &r) {
                    Ok(id) => ReportState::Sent { id },
                    Err(e) => e.into(),
                },
            };
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::Report(state));
            }
        });
    }

    // ------------------------------------------------------------ stage 7

    fn start_updater(&mut self, data: &std::path::Path) {
        let deps = self.update_deps.clone().unwrap_or_else(|| UpdateDeps {
            http: crate::fetch::default_http(),
            launcher: Arc::new(upd::ProcessLauncher),
            installed: upd::installed(paths::exe_dir().as_deref()),
            current: upd::current_version(),
        });
        if let Some(o) = self.ops.as_mut() {
            // One client for the updater and the uv download.
            o.http = Arc::clone(&deps.http);
        }
        let u = Updater::new(data, deps.current, deps.http, deps.launcher, deps.installed);
        let view = Arc::new(u.view.clone());
        self.updater = Some(u);
        self.shared.publish(|s| s.update = view);
    }

    fn publish_update(&self) {
        if let Some(u) = self.updater.as_ref() {
            let view = Arc::new(u.view.clone());
            if *self.shared.read(|s| Arc::clone(&s.update)) != *view {
                self.shared.publish(|s| s.update = view);
            }
        }
    }

    fn update_instant(&self) -> Option<tokio::time::Instant> {
        let enabled = self.ops.as_ref()?.settings.update_check;
        let at = self
            .updater
            .as_ref()?
            .next_check(enabled, self.started_at)?;
        let wait = u64::try_from(at - Utc::now().timestamp_millis()).unwrap_or(0);
        Some(tokio::time::Instant::now() + Duration::from_millis(wait))
    }

    fn busy(&self) -> Busy {
        Busy {
            chat: self.chats.as_ref().is_some_and(Chats::any_busy),
            task: self.ops.as_ref().is_some_and(|o| o.tasks.any_running()),
            review: self
                .ops
                .as_ref()
                .is_some_and(|o| crate::run::review_running(&o.data_dir, Utc::now())),
        }
    }

    fn update_press(&mut self, c: Command) {
        let busy = self.busy();
        let Some(u) = self.updater.as_mut() else {
            return;
        };
        let step = match c {
            Command::CheckUpdate => u.press_check(),
            Command::DownloadUpdate => u.press_download(),
            Command::InstallUpdate => u.press_install(busy),
            _ => Step::None,
        };
        let (http, weak) = (Arc::clone(&u.http), self.weak.clone());
        match step {
            Step::None => {}
            Step::Check => {
                let current = u.current().clone();
                tokio::task::spawn_blocking(move || {
                    let result = upd::check(http.as_ref(), &current);
                    let at = Utc::now().timestamp_millis();
                    if let Some(tx) = weak.upgrade() {
                        let _ = tx.send(Msg::Update(UpdateEvent::Checked { at, result }));
                    }
                });
            }
            Step::Download(found) => {
                let dir = u.dir().to_path_buf();
                tokio::task::spawn_blocking(move || {
                    let send = |ev| {
                        if let Some(tx) = weak.upgrade() {
                            let _ = tx.send(Msg::Update(ev));
                        }
                    };
                    let r = upd::download(http.as_ref(), &found, &dir, &mut |done, total| {
                        send(UpdateEvent::Progress {
                            done,
                            total: total.unwrap_or(0),
                        })
                    });
                    send(UpdateEvent::Downloaded(r));
                });
            }
            Step::Exit => {
                tracing::info!("update: the installer runs, the desk ends");
                let launcher = Arc::clone(&u.launcher);
                self.publish_update();
                // `exit` does not unwind: the session ends here, not in the guard.
                crate::journal::end_process("update: installer started");
                launcher.exit();
                return;
            }
        }
        tracing::info!(
            press = c.name(),
            busy = ?busy,
            state = %update_state_name(&u.view.state),
            "update: decision"
        );
        self.publish_update();
    }

    fn on_update(&mut self, ev: UpdateEvent) {
        match &ev {
            UpdateEvent::Checked { result, .. } => match result {
                Ok(Some(f)) => {
                    tracing::info!(version = %f.version, installer = %f.installer.name, "update: check found a newer version")
                }
                Ok(None) => tracing::info!("update: check, up to date"),
                Err(e) => tracing::error!(error = ?e, "update: check failed"),
            },
            UpdateEvent::Progress { .. } => {}
            UpdateEvent::Downloaded(Ok(p)) => {
                tracing::info!(file = %p.display(), "update: downloaded and verified")
            }
            UpdateEvent::Downloaded(Err(e)) => {
                tracing::error!(error = ?e, "update: download failed")
            }
        }
        if let Some(u) = self.updater.as_mut() {
            u.on_event(ev);
        }
        self.publish_update();
    }

    // ------------------------------------------------------------ stage 6

    fn start_ops(&mut self) {
        let Some(dir) = paths::data_dir(self.data_dir.as_deref()) else {
            return;
        };
        let secrets = self
            .secrets
            .clone()
            .unwrap_or_else(|| Arc::new(KeyringStore::new()));
        let exe = self.exe.clone().or_else(|| std::env::current_exe().ok());
        // Documents\Strategy Desk only for the real data dir: a test's temp
        // data dir must never point the desk at the owner's documents.
        let default_vault = self.data_dir.is_none().then(paths::default_vault).flatten();
        let (ops, err) = Ops::new(
            dir,
            self.import_from.clone(),
            default_vault,
            secrets,
            exe,
            self.launch.clone(),
        );
        if !self.vault_override {
            self.vault = ops.settings_vault();
        }
        self.ops = Some(ops);
        if let Some(data) = self.ops.as_ref().map(|o| o.data_dir.clone()) {
            self.start_updater(&data);
        }
        self.publish_settings();
        if let Some(e) = err {
            self.error(e);
        }
    }

    fn publish_settings(&mut self) {
        // Chats build their environment from the same settings and store.
        if let (Some(o), Some(c)) = (self.ops.as_ref(), self.chats.as_mut()) {
            c.set_env(o.chat_env());
        }
        if let Some(o) = self.ops.as_ref() {
            let (s, has) = (Arc::new(o.settings.clone()), o.has_tv_session());
            let first_run = should_open_wizard(&s);
            self.shared.publish(|snap| {
                snap.settings = s;
                snap.has_tv_session = has;
                snap.first_run = first_run;
            });
        }
    }

    fn after_ops(&mut self, r: Option<Result<(), UserError>>) {
        if let Some(Err(e)) = r {
            self.error(e);
        }
        self.publish_settings();
        self.refresh_all();
    }

    async fn save_settings(&mut self, next: Settings) {
        let vault_changed = self
            .ops
            .as_ref()
            .is_some_and(|o| o.settings.vault != next.vault);
        let r = self.ops.as_mut().map(|o| o.save_settings(next));
        if let Some(Err(e)) = r {
            self.error(e);
            return;
        }
        self.publish_settings();
        if vault_changed && !self.vault_override {
            if let Some(v) = self.ops.as_ref().and_then(Ops::settings_vault) {
                self.set_vault(v).await;
            }
        }
        self.refresh_all();
    }

    fn task_forward(&self) -> TaskForward {
        let weak = self.weak.clone();
        Arc::new(move |ev| {
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::Task(ev));
            }
        })
    }

    fn on_task(&mut self, ev: TaskEvent) {
        let ended = matches!(ev, TaskEvent::End { .. });
        let r = self.ops.as_mut().map(|o| o.on_task(ev, Utc::now()));
        match r {
            Some(Ok(true)) => self.publish_settings(),
            Some(Err(e)) => self.error(e),
            _ => {}
        }
        if ended {
            // The end of a task is shown at once, not at the next frame,
            // and what it changed is looked at again.
            self.publish_tasks();
            self.refresh_all();
        }
    }

    fn publish_tasks(&mut self) {
        if let Some(o) = self.ops.as_mut().filter(|o| o.tasks_dirty) {
            o.tasks_dirty = false;
            let view = Arc::new(o.tasks.clone());
            self.shared.publish(|s| s.tasks = view);
        }
    }

    /// Probe in the background; one probe at a time, a request during one
    /// runs once more after it.
    fn refresh_status(&mut self) {
        if self.status_busy {
            self.status_again = true;
            return;
        }
        let Some(o) = self.ops.as_ref() else { return };
        self.status_busy = true;
        let (port, claude, vault, weak) = (
            o.settings.cdp_port,
            o.claude_bin(),
            self.vault.clone(),
            self.weak.clone(),
        );
        tokio::spawn(async move {
            let facts = status::probe(port, claude, vault).await;
            let lights = status::lights(&facts, Utc::now().timestamp_millis());
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::Status(lights));
            }
        });
    }

    fn refresh_all(&mut self) {
        self.refresh_status();
        self.refresh_preflight();
    }

    /// The check list in the background, one gathering at a time (like the
    /// lights); nothing is cached, so «Проверить заново» means it.
    fn refresh_preflight(&mut self) {
        if self.preflight_busy {
            self.preflight_again = true;
            return;
        }
        let Some(o) = self.ops.as_ref() else { return };
        self.preflight_busy = true;
        let inputs = o.diagnose_inputs(self.vault.as_deref(), Utc::now());
        let weak = self.weak.clone();
        tokio::spawn(async move {
            let settings = inputs.settings.clone();
            let facts = diagnose::facts(inputs).await;
            let checks = build_checks(&settings, &facts);
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::Preflight(checks, Utc::now().timestamp_millis()));
            }
        });
    }

    fn on_preflight(&mut self, checks: Vec<Check>, at: i64) {
        self.preflight_busy = false;
        let not_ok: Vec<String> = checks
            .iter()
            .filter(|c| !matches!(c.state, desk_core::preflight::CheckState::Ok))
            .map(|c| format!("{:?}={:?}", c.id, c.state))
            .collect();
        tracing::debug!(checks = checks.len(), not_ok = ?not_ok, "preflight: checks gathered");
        match self.ops.as_mut().map(|o| o.reconcile_skips(&checks)) {
            Some(Ok(true)) => self.publish_settings(),
            Some(Err(e)) => self.error(e),
            _ => {}
        }
        let checks = Arc::new(checks);
        self.shared.publish(|s| {
            s.checks = checks;
            s.checks_at = at;
        });
        if std::mem::take(&mut self.preflight_again) {
            self.refresh_preflight();
        }
    }

    fn on_status(&mut self, lights: StatusLights) {
        self.status_busy = false;
        let changed = self.shared.read(|s| {
            s.status.tradingview != lights.tradingview
                || s.status.cdp != lights.cdp
                || s.status.claude != lights.claude
                || s.status.vault != lights.vault
                || s.status.checked_at == 0
        });
        if changed {
            let brief = |l: &crate::status::Light| format!("{:?} {}", l.state, l.key);
            tracing::info!(
                tradingview = %brief(&lights.tradingview),
                cdp = %brief(&lights.cdp),
                claude = %brief(&lights.claude),
                vault = %brief(&lights.vault),
                "status: lights changed"
            );
            let l = Arc::new(lights);
            self.shared.publish(|s| s.status = l);
        }
        if std::mem::take(&mut self.status_again) {
            self.refresh_status();
        }
    }

    fn launch_tv(&mut self) {
        let Some(o) = self.ops.as_ref() else { return };
        let (port, exe, weak) = (
            o.settings.cdp_port,
            o.settings.tv_desktop_exe.clone(),
            self.weak.clone(),
        );
        tracing::info!(port, exe = %exe, "tradingview: launch requested");
        tokio::spawn(async move {
            let r = tv_launch::launch(port, &exe, Duration::from_secs(30)).await;
            if let Some(tx) = weak.upgrade() {
                let _ = tx.send(Msg::TvLaunched(r));
            }
        });
    }

    fn prewindow_instant(&self) -> Option<tokio::time::Instant> {
        let o = self.ops.as_ref()?;
        let now = Utc::now();
        let at = next_prewindow(now, &o.settings)?;
        let wait = (at - now).to_std().ok()?;
        Some(tokio::time::Instant::now() + wait)
    }

    fn error(&mut self, e: UserError) {
        tracing::error!(key = %e.key, vars = ?e.vars, "app: error shown to the owner");
        self.errors_total += 1;
        self.errors.push(e);
        if self.errors.len() > ERRORS_KEPT {
            let cut = self.errors.len() - ERRORS_KEPT;
            self.errors.drain(..cut);
        }
        let errors = Arc::new(self.errors.clone());
        self.shared.publish(|s| s.errors = errors);
    }

    fn read_failed(&mut self, e: impl std::fmt::Display) {
        self.error(UserError::new(keys::VAULT_READ_FAILED).var("detail", e.to_string()));
    }

    /// One of the owner's two writes. The screen follows through the watcher,
    /// the same way it follows the skill's writes.
    async fn write(
        &mut self,
        name: String,
        f: impl FnOnce(&std::path::Path) -> Result<(), WriteError> + Send + 'static,
    ) {
        let Some(vault) = self.vault.clone() else {
            self.error(UserError::new(keys::VAULT_NOT_SET));
            return;
        };
        let t = std::time::Instant::now();
        match tokio::task::spawn_blocking(move || f(&vault)).await {
            Ok(Ok(())) => {
                tracing::info!(file = %name, ms = t.elapsed().as_millis() as u64, "vault: owner file written");
            }
            Ok(Err(e)) => {
                let mut err = UserError::new(e.key());
                if matches!(e, WriteError::Io(_) | WriteError::Core(_)) {
                    err = err.var("detail", e.to_string());
                }
                self.error(err);
            }
            Err(e) => {
                self.error(UserError::new(keys::VAULT_WRITE_FAILED).var("detail", e.to_string()))
            }
        }
    }

    async fn set_vault(&mut self, vault: PathBuf) {
        if self.vault.as_deref() == Some(vault.as_path()) {
            return;
        }
        tracing::info!(from = ?self.vault, to = %vault.display(), "app: vault changed");
        self.vault = Some(vault);
        if let Some(chats) = self.chats.as_mut() {
            chats.vault_changed();
        }
        self.start_watcher();
        let reopen = self.open.take();
        self.input = DayInput::new();
        self.keys.clear();
        self.shared.publish(|s| {
            s.day = None;
            s.shots = Arc::default();
        });
        self.refresh_index().await;
        if let Some(d) = reopen {
            self.open_day(d).await;
        }
    }

    /// Publish a day, keeping only the screenshots it still names.
    fn publish_day(&self, day: Day) {
        let paths: HashSet<&str> = day.shot_paths().into_iter().collect();
        let shots = self.shared.read(|s| Arc::clone(&s.shots));
        let kept: HashMap<String, ShotState> = shots
            .iter()
            .filter(|(k, _)| paths.contains(k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let shots = (kept.len() != shots.len()).then(|| Arc::new(kept));
        let day = Arc::new(day);
        self.shared.publish(|s| {
            s.day = Some(day);
            if let Some(shots) = shots {
                s.shots = shots;
            }
        });
    }

    async fn open_day(&mut self, date: NaiveDate) {
        let Some(vault) = self.vault.clone() else {
            self.error(UserError::new(keys::VAULT_NOT_SET));
            return;
        };
        let t = std::time::Instant::now();
        let res = tokio::task::spawn_blocking(move || {
            let input = day::read_day(&vault, date);
            let read_ms = t.elapsed().as_millis() as u64;
            let built = load_day(&input, date);
            (input, built, read_ms)
        })
        .await;
        match res {
            Ok((input, built, read_ms)) => {
                let broken: Vec<&str> = input
                    .files
                    .iter()
                    .filter(|(k, b)| k.ends_with(".json") && desk_core::js::parse_json(b).is_none())
                    .map(|(k, _)| k.as_str())
                    .collect();
                let ms = t.elapsed().as_millis() as u64;
                if broken.is_empty() {
                    tracing::info!(date = %date, ms, read_ms, files = input.files.len(), "day: loaded");
                } else {
                    tracing::warn!(date = %date, ms, read_ms, files = input.files.len(), broken = ?broken, "day: loaded, some files unreadable (shown as missing)");
                }
                self.open = Some(date);
                self.input = input;
                self.keys = day::day_keys(date);
                self.publish_day(built);
            }
            Err(e) => self.read_failed(e),
        }
    }

    async fn changed(&mut self, names: Changed) {
        let index_moved = names.iter().any(|n| {
            n.starts_with("scale_") || n.starts_with("macro_") || n.starts_with("review_")
        });
        if let (Some(vault), Some(date)) = (self.vault.clone(), self.open) {
            let wanted: Vec<String> = names
                .iter()
                .map(|n| day::state_key(n))
                .filter(|k| self.keys.contains(k))
                .collect();
            if !wanted.is_empty() {
                // Only the changed files are read again (TZ item 12); the
                // day is rebuilt from the stored input.
                let mut input = std::mem::take(&mut self.input);
                let res = tokio::task::spawn_blocking(move || {
                    let mut moved = false;
                    for k in &wanted {
                        moved |= day::reread(&vault, k, &mut input);
                    }
                    let built = moved.then(|| load_day(&input, date));
                    (input, built)
                })
                .await;
                match res {
                    Ok((input, built)) => {
                        self.input = input;
                        tracing::debug!(date = %date, rebuilt = built.is_some(), "day: changed files re-read");
                        if let Some(built) = built {
                            self.publish_day(built);
                        }
                    }
                    Err(e) => {
                        // The input went with the failed task: read the day again.
                        self.read_failed(e);
                        self.open_day(date).await;
                    }
                }
            }
        }
        if index_moved {
            self.refresh_index().await;
        }
    }

    async fn refresh_index(&mut self) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        match tokio::task::spawn_blocking(move || day::read_index(&vault)).await {
            Ok((index, marks)) => {
                let unchanged = self
                    .shared
                    .read(|s| *s.days_index == marks && *s.index == index);
                if !unchanged {
                    tracing::debug!(days = marks.len(), "day: index changed");
                    let (marks, index) = (Arc::new(marks), Arc::new(index));
                    self.shared.publish(|s| {
                        s.days_index = marks;
                        s.index = index;
                    });
                }
            }
            Err(e) => self.read_failed(e),
        }
    }

    async fn load_shot(&mut self, rel: String) {
        let Some(vault) = self.vault.clone() else {
            self.error(UserError::new(keys::VAULT_NOT_SET));
            return;
        };
        let key = rel.replace('\\', "/");
        let res = tokio::task::spawn_blocking(move || shots::load_shot(&vault, &rel)).await;
        let entry = match res {
            Ok(Ok(s)) => ShotState::Ready(Arc::new(s)),
            Ok(Err(why)) => {
                tracing::warn!(path = %key, why = ?why, "shots: refused");
                ShotState::Refused(why)
            }
            Err(e) => return self.read_failed(e),
        };
        let current = self.shared.read(|s| Arc::clone(&s.shots));
        if current.get(&key) == Some(&entry) {
            return;
        }
        let mut next = (*current).clone();
        next.insert(key, entry);
        let next = Arc::new(next);
        self.shared.publish(|s| s.shots = next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault_write::state_dir;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    /// Tests never touch the real data dir: chats go to a temp folder.
    fn test_cfg(vault: Option<PathBuf>) -> AppConfig {
        AppConfig {
            vault,
            watch: fast(),
            data_dir: Some(tempfile::tempdir().unwrap().keep()),
            // A binary that is not there: no test starts the owner's claude.
            claude: ClaudeLaunch {
                program: Some(PathBuf::from("/nonexistent/desk-test/claude")),
                ..ClaudeLaunch::default()
            },
            secrets: Some(Arc::new(crate::secrets::MemoryStore::default())),
            exe: None,
            import_from: None,
            update: None,
        }
    }

    fn fast() -> WatchOptions {
        WatchOptions {
            debounce: Duration::from_millis(100),
            max_wait: Duration::from_millis(500),
            recheck: Duration::from_millis(200),
        }
    }

    #[test]
    fn bug_report_commands_send_save_and_the_fix_answer_needs_a_question() {
        use crate::report::{BugReport, ReportState};
        let app = AppHandle::start(test_cfg(None)).unwrap();
        // No question pending: an answer changes nothing.
        app.send(Command::TvFixConfirm(true));
        app.send(Command::OpenUrl("https://evil.example/".into()));
        let r = BugReport {
            subject: "Тест".into(),
            body: "текст".into(),
            ..BugReport::default()
        };
        app.send(Command::SendBugReport(Box::new(r.clone())));
        let s = wait_until(&app, "send refused", |s| {
            matches!(s.report.state, ReportState::Failed { .. })
        });
        // Unit tests never see the relay address (report_url), so nothing is mailed.
        assert!(!crate::report::report_configured());
        assert_eq!(
            s.report.state,
            ReportState::Failed {
                error_key: "report.error.not_configured".into(),
                detail: String::new()
            }
        );
        let d = tempfile::tempdir().unwrap();
        let to = d.path().join("report.zip");
        app.send(Command::SaveBugReport(Box::new(r), to.clone()));
        let s = wait_until(&app, "saved", |s| {
            matches!(s.report.state, ReportState::Saved { .. })
        });
        assert_eq!(s.report.state, ReportState::Saved { path: to.clone() });
        assert!(to.is_file());
        assert_eq!(*s.tv_fix, crate::tv_fix::TvFixView::default());
        assert!(Command::SendBugReport(Box::default())
            .log_args()
            .contains("subject_len=0"));
    }

    fn wait_until(app: &AppHandle, what: &str, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
        // Generous: the check list runs real probes (PowerShell on Windows CI).
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let s = app.snapshot();
            if f(&s) {
                return s;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: rev {}",
                s.rev
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn side(s: &Snapshot) -> Option<HumanSide> {
        s.day.as_ref()?.eu.human.as_ref().map(|h| h.side)
    }

    const READ_LONG: &str = r#"{"date":"2026-11-25","region":"eu","side":"LONG","at":"2026-11-25 09:31","before_scale":true}"#;
    const READ_SHORT: &str = r#"{"date":"2026-11-25","region":"eu","side":"SHORT","at":"2026-11-25 09:32","before_scale":true}"#;

    /// The repaint guarantee lives in `Shared::publish`: every rev bump calls
    /// the callback once, and nothing else bumps the rev. Tested on `Shared`
    /// itself, because counting callbacks against snapshots taken from
    /// another thread races the callback that runs just after the bump.
    #[test]
    fn one_repaint_per_rev() {
        let shared = Shared {
            snap: RwLock::new(Snapshot::default()),
            repaint: RwLock::new(None),
            bench_watch: false,
            stats: std::sync::Mutex::new(PublishStats::default()),
        };
        shared.publish(|_| {}); // before a callback is set: rev moves, nothing to call
        let calls = Arc::new(AtomicU64::new(0));
        let c = Arc::clone(&calls);
        *shared.repaint.write().unwrap() = Some(Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        for _ in 0..5 {
            shared.publish(|s| s.errors = Arc::new(vec![UserError::new("x")]));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        assert_eq!(shared.read(|s| s.rev), 6);
    }

    #[test]
    fn opens_a_day_and_follows_the_watcher() {
        let vault = tempfile::tempdir().unwrap();
        let sd = state_dir(vault.path());
        fs::create_dir_all(&sd).unwrap();
        fs::write(sd.join("scale_2026-11-25_eu.json"), "{}").unwrap();
        fs::write(sd.join("human_read_2026-11-25_eu.json"), READ_LONG).unwrap();
        fs::write(sd.join("review_2026-11-24.json"), "{}").unwrap();
        // Writes into the watched folder are atomic, as the skill's and the
        // owner's are: a plain fs::write can be seen half-done (truncated).
        let put = |name: &str, text: &str| {
            crate::vault_write::atomic_write(&sd, name, text.as_bytes()).unwrap();
        };

        let app = AppHandle::start(test_cfg(Some(vault.path().into()))).unwrap();
        let s0 = wait_until(&app, "the index", |s| s.days_index.len() == 2);
        assert_eq!(
            s0.days_index[0],
            DayMark {
                date: d("2026-11-25"),
                window_review: true,
                day_review: false
            }
        );
        assert!(s0.index.ok);

        app.send(Command::OpenDay(d("2026-11-25")));
        let s1 = wait_until(&app, "the day", |s| s.day.is_some());
        assert_eq!(s1.day.as_ref().unwrap().date, d("2026-11-25"));
        assert_eq!(side(&s1), Some(HumanSide::Long));

        // The skill (or the owner) rewrites a file: only that file is read again.
        put("human_read_2026-11-25_eu.json", READ_SHORT);
        let s2 = wait_until(&app, "the change", |s| side(s) == Some(HumanSide::Short));

        // A rewrite with the same bytes and another day's file: the day and
        // the strip are not republished. (Compared by pointer, not by `rev`:
        // other parts of the snapshot, the chat list, have revs of their own.)
        put("human_read_2026-11-25_eu.json", READ_SHORT);
        put("drift_2026-11-20_eu.json", "{}");
        // An absence: this window can only fail when a no-op IS published.
        std::thread::sleep(Duration::from_millis(800));
        let s3 = app.snapshot();
        let same = |a: &Option<Arc<Day>>, b: &Option<Arc<Day>>| matches!((a, b), (Some(a), Some(b)) if Arc::ptr_eq(a, b));
        assert!(same(&s3.day, &s2.day), "no change, no new day");
        assert!(
            Arc::ptr_eq(&s3.days_index, &s2.days_index),
            "no change, no new strip"
        );
        drop(app);
    }

    #[test]
    fn loads_shots_off_the_ui_thread_and_refuses_bad_ones() {
        let vault = tempfile::tempdir().unwrap();
        let shots = vault.path().join("indices-kb/shots/2026-11-25");
        fs::create_dir_all(&shots).unwrap();
        fs::write(
            shots.join("eu_h1.png"),
            [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2],
        )
        .unwrap();
        let app = AppHandle::start(test_cfg(Some(vault.path().into()))).unwrap();
        app.send(Command::LoadShot(
            "indices-kb/shots/2026-11-25/eu_h1.png".into(),
        ));
        app.send(Command::LoadShot(
            "indices-kb/shots/2026-11-25/none.png".into(),
        ));
        let s = wait_until(&app, "two shots", |s| s.shots.len() == 2);
        match &s.shots["indices-kb/shots/2026-11-25/eu_h1.png"] {
            ShotState::Ready(shot) => assert_eq!(shot.png.len(), 10),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            s.shots["indices-kb/shots/2026-11-25/none.png"],
            ShotState::Refused(ShotRefused::Missing)
        );
        // Asking again for the same bytes changes nothing.
        let shots_before = Arc::clone(&s.shots);
        app.send(Command::LoadShot(
            "indices-kb/shots/2026-11-25/eu_h1.png".into(),
        ));
        // A marker: commands are handled in order.
        app.send(Command::Chat(ChatCommand::Open {
            chat_id: "marker".into(),
        }));
        let s = wait_until(&app, "the marker", |s| !s.errors.is_empty());
        assert!(
            Arc::ptr_eq(&s.shots, &shots_before),
            "same bytes: shots not republished"
        );
        // Opening a day that names none of them drops them.
        app.send(Command::OpenDay(d("2026-11-25")));
        wait_until(&app, "eviction", |s| s.day.is_some() && s.shots.is_empty());
    }

    #[test]
    fn today_and_missing_vault() {
        let app = AppHandle::start(test_cfg(None)).unwrap();
        app.send(Command::Today);
        let s = wait_until(&app, "an error", |s| !s.errors.is_empty());
        assert_eq!(s.errors[0], UserError::new(keys::VAULT_NOT_SET));
        assert!(s.day.is_none());

        let vault = tempfile::tempdir().unwrap();
        let app = AppHandle::start(test_cfg(Some(vault.path().into()))).unwrap();
        app.send(Command::Today);
        let s = wait_until(&app, "today", |s| s.day.is_some());
        let today = Utc::now()
            .with_timezone(&chrono_tz::Europe::Kyiv)
            .date_naive();
        // Midnight in Kyiv between the two lines would flake; compare loosely.
        assert!((s.day.as_ref().unwrap().date - today).num_days().abs() <= 1);
        assert!(s.errors.is_empty());
        assert_eq!(s.index.error.as_deref(), Some("no-state-dir"));
    }

    #[test]
    fn unknown_chats_answer_with_a_user_error_and_errors_are_capped() {
        let app = AppHandle::start(test_cfg(None)).unwrap();
        for _ in 0..(ERRORS_KEPT + 5) {
            app.send(Command::Chat(ChatCommand::Open {
                chat_id: "nope".into(),
            }));
        }
        let s = wait_until(&app, "the cap", |s| s.errors.len() == ERRORS_KEPT);
        assert!(s
            .errors
            .iter()
            .all(|e| e.key == crate::chat::model::keys::UNKNOWN_CHAT));
    }

    #[test]
    fn stage6_settings_secrets_tasks_and_lights() {
        let cfg = test_cfg(None);
        let data = cfg.data_dir.clone().unwrap();
        let app = AppHandle::start(cfg).unwrap();
        // The lights come once at start, without asking.
        let s = wait_until(&app, "the first lights", |s| s.status.checked_at > 0);
        assert_eq!(
            s.status.claude.key, "status.claude.missing",
            "the test seam names no binary"
        );
        assert_eq!(s.status.vault.key, "status.vault.not_set");
        // A task refused for want of a cookie ends with its key.
        app.send(Command::RunTask(TaskId::SessionCheck));
        let s = wait_until(&app, "the refusal", |s| {
            s.tasks
                .get(TaskId::SessionCheck)
                .is_some_and(|t| t.ok == Some(false))
        });
        assert_eq!(
            s.tasks.get(TaskId::SessionCheck).unwrap().error_key,
            "task.refused.no_session"
        );
        // The canary sessionid: stored, flagged, and nowhere else.
        const CANARY: &str = "CANARYzz9f8e7d6c5b4a3f2e1d0c9b8a7";
        app.send(Command::SetTvSession(CANARY.into()));
        let s = wait_until(&app, "the flag", |s| s.has_tv_session);
        assert!(
            !format!("{s:?}").contains(CANARY),
            "the snapshot never carries it"
        );
        let mut next = (*s.settings).clone();
        next.cdp_port = 9300;
        app.send(Command::SaveSettings(Box::new(next)));
        wait_until(&app, "the saved port", |s| s.settings.cdp_port == 9300);
        let text = std::fs::read_to_string(crate::paths::settings_file(&data)).unwrap();
        assert!(text.contains("9300") && !text.contains(CANARY), "{text}");
        app.send(Command::SetTvSession("bad".into()));
        let s = wait_until(&app, "the bad shape", |s| !s.errors.is_empty());
        assert_eq!(s.errors.last().unwrap().key, crate::ops::keys::SECRET_BAD);
        app.send(Command::ClearTvSession);
        wait_until(&app, "the flag off", |s| !s.has_tv_session);
    }

    #[test]
    fn checks_and_the_wizard_state() {
        use desk_core::preflight::{CheckId, CheckState};
        let cfg = test_cfg(None);
        let data = cfg.data_dir.clone().unwrap();
        let app = AppHandle::start(cfg).unwrap();
        // A fresh data dir: the wizard opens by itself, the checks come unasked.
        let s = wait_until(&app, "the first checks", |s| s.checks_at > 0);
        assert!(s.first_run);
        let vault = s.checks.iter().find(|c| c.id == CheckId::Vault).unwrap();
        assert_eq!(
            (vault.state, vault.detail_key.as_str()),
            (CheckState::Fail, "preflight.vault.unset")
        );
        const CANARY: &str = "CANARYzz9f8e7d6c5b4a3f2e1d0c9b8a7";
        app.send(Command::SetTvSession(CANARY.into()));
        // The cookie is a fact for the list (set, unverified), never its text.
        let s = wait_until(&app, "the session check sees the cookie", |s| {
            s.checks.iter().any(|c| {
                c.id == CheckId::TvSession && c.detail_key == "preflight.tvSession.unverified"
            })
        });
        assert!(!format!("{:?}", s.checks).contains(CANARY));
        // «Пропустить»: saved, and kept while the page is not green.
        app.send(Command::SkipStep(StepId::Schedule));
        let s = wait_until(&app, "the skip", |s| {
            s.settings.setup_skipped == [StepId::Schedule]
        });
        assert!(s.first_run, "skipping a page does not finish the wizard");
        app.send(Command::RunPreflight);
        let at = s.checks_at;
        let s = wait_until(&app, "a new list", |s| s.checks_at > at);
        assert_eq!(
            s.settings.setup_skipped,
            [StepId::Schedule],
            "a red page stays skipped"
        );
        app.send(Command::FinishWizard);
        let s = wait_until(&app, "finished", |s| !s.first_run);
        assert!(s.settings.setup_completed_at.is_some());
        let text = std::fs::read_to_string(crate::paths::settings_file(&data)).unwrap();
        assert!(!text.contains(CANARY), "{text}");
        drop(app);
        // A second start on the same data dir: not a first run any more.
        let mut cfg = test_cfg(None);
        cfg.data_dir = Some(data.clone());
        let app = AppHandle::start(cfg).unwrap();
        let s = wait_until(&app, "the settings", |s| {
            s.settings.setup_completed_at.is_some()
        });
        assert!(!s.first_run);
    }

    #[test]
    fn send_never_blocks_and_snapshot_is_cheap() {
        let app = AppHandle::start(test_cfg(None)).unwrap();
        let t0 = Instant::now();
        for _ in 0..10_000 {
            app.send(Command::Today);
        }
        for _ in 0..10_000 {
            let _ = app.snapshot();
        }
        // A smoke bound, not a benchmark (desk-bench measures): generous so a
        // loaded 2-core runner cannot trip it, still far below «blocks».
        assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    }

    #[test]
    fn owner_writes_land_and_the_watcher_shows_them() {
        let vault = tempfile::tempdir().unwrap();
        fs::create_dir_all(state_dir(vault.path())).unwrap();
        let app = AppHandle::start(test_cfg(Some(vault.path().into()))).unwrap();
        app.send(Command::OpenDay(d("2026-11-25")));
        wait_until(&app, "the day", |s| s.day.is_some());
        app.send(Command::WriteHumanRead {
            date: d("2026-11-25"),
            region: Region::Eu,
            side: HumanSide::Short,
            before_scale: false,
        });
        let s = wait_until(&app, "the read", |s| side(s) == Some(HumanSide::Short));
        assert_eq!(
            s.day
                .as_ref()
                .unwrap()
                .eu
                .human
                .as_ref()
                .map(|h| h.before_scale),
            Some(false)
        );
        app.send(Command::WriteDayAnswers {
            date: d("2026-11-25"),
            regions: DayAnswerRegions::default(),
            note: " терпение\nпомогло ".into(),
        });
        let s = wait_until(&app, "the answers", |s| {
            s.day.as_ref().is_some_and(|x| x.answers.is_some())
        });
        assert_eq!(
            s.day
                .as_ref()
                .unwrap()
                .answers
                .as_ref()
                .map(|a| a.note.as_str()),
            Some("терпение помогло")
        );
        assert!(s.errors.is_empty(), "{:?}", s.errors);
    }

    #[test]
    fn bench_line_is_json() {
        let v: serde_json::Value = serde_json::from_str(&bench_line(7, 1_795_615_364_778)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "bench": "watch", "rev": 7, "t_unix_ms": 1_795_615_364_778u64 })
        );
    }

    #[test]
    fn write_errors_are_i18n_keys() {
        let app = AppHandle::start(test_cfg(None)).unwrap();
        app.send(Command::WriteHumanRead {
            date: d("2026-11-25"),
            region: Region::Us,
            side: HumanSide::Long,
            before_scale: true,
        });
        let s = wait_until(&app, "no vault", |s| !s.errors.is_empty());
        assert_eq!(s.errors[0], UserError::new(keys::VAULT_NOT_SET));
        let vault = tempfile::tempdir().unwrap();
        let app = AppHandle::start(test_cfg(Some(vault.path().into()))).unwrap();
        let far = NaiveDate::from_ymd_opt(10000, 1, 1).unwrap();
        app.send(Command::WriteDayAnswers {
            date: far,
            regions: DayAnswerRegions::default(),
            note: String::new(),
        });
        let s = wait_until(&app, "bad date", |s| !s.errors.is_empty());
        assert_eq!(s.errors[0], UserError::new("error.vault.bad_date"));
        assert!(!state_dir(vault.path()).exists(), "nothing written");
    }

    #[test]
    fn set_vault_moves_everything() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        fs::create_dir_all(state_dir(a.path())).unwrap();
        fs::create_dir_all(state_dir(b.path())).unwrap();
        fs::write(
            state_dir(b.path()).join("human_read_2026-11-25_eu.json"),
            READ_LONG,
        )
        .unwrap();
        fs::write(state_dir(b.path()).join("scale_2026-11-25_eu.json"), "{}").unwrap();
        let app = AppHandle::start(test_cfg(Some(a.path().into()))).unwrap();
        app.send(Command::OpenDay(d("2026-11-25")));
        let s = wait_until(&app, "day in a", |s| s.day.is_some());
        assert_eq!(side(&s), None);
        assert!(s.days_index.is_empty());
        app.send(Command::SetVault(b.path().into()));
        let s = wait_until(&app, "day in b", |s| {
            side(s) == Some(HumanSide::Long) && s.days_index.len() == 1
        });
        assert_eq!(s.index.vault, b.path().to_string_lossy());
        // The new vault is watched, the old one no longer.
        fs::write(
            state_dir(a.path()).join("human_read_2026-11-25_eu.json"),
            READ_SHORT,
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(side(&app.snapshot()), Some(HumanSide::Long));
        fs::write(
            state_dir(b.path()).join("human_read_2026-11-25_eu.json"),
            READ_SHORT,
        )
        .unwrap();
        wait_until(&app, "b watched", |s| side(s) == Some(HumanSide::Short));
    }

    #[test]
    fn update_commands_check_download_and_install_through_the_loop() {
        use crate::update::tests::{github, FakeLauncher, INSTALLER};
        use crate::update::UpdateState;
        let http = Arc::new(crate::fetch::FakeHttp::default());
        github(&http, "0.3.1", None);
        let launcher = Arc::new(FakeLauncher::default());
        let mut cfg = test_cfg(None);
        let data = cfg.data_dir.clone().unwrap();
        cfg.update = Some(UpdateDeps {
            http: Arc::clone(&http) as Arc<dyn Http>,
            launcher: Arc::clone(&launcher) as Arc<dyn Launcher>,
            installed: true,
            current: "0.3.0".into(),
        });
        let app = AppHandle::start(cfg).unwrap();
        let s = wait_until(&app, "the updater", |s| s.update.current == "0.3.0");
        assert_eq!(s.update.state, UpdateState::Idle);
        assert_eq!(s.update.checked_at, 0);

        app.send(Command::CheckUpdate);
        let s = wait_until(&app, "available", |s| {
            matches!(s.update.state, UpdateState::Available { .. })
        });
        assert!(s.update.checked_at > 0);
        app.send(Command::DownloadUpdate);
        wait_until(&app, "ready", |s| {
            s.update.state
                == UpdateState::Ready {
                    version: "0.3.1".into(),
                }
        });
        let file = data
            .join("updates")
            .join(crate::update::logic::installer_name("0.3.1"));
        assert_eq!(std::fs::read(&file).unwrap(), INSTALLER);

        // A scheduled review holds its lock: blocked, nothing started.
        let logs = paths::logs_dir(&data);
        std::fs::create_dir_all(&logs).unwrap();
        let lock = logs.join("run.lock");
        std::fs::write(
            &lock,
            format!("{} {}", std::process::id(), Utc::now().timestamp()),
        )
        .unwrap();
        app.send(Command::InstallUpdate);
        wait_until(&app, "blocked", |s| {
            matches!(
                s.update.state,
                UpdateState::Blocked {
                    reason: crate::update::UpdateBlock::ReviewRunning,
                    ..
                }
            )
        });
        assert!(launcher.launched.lock().unwrap().is_empty());
        // The review is over: the installer starts, silent, relaunching.
        std::fs::remove_file(&lock).unwrap();
        app.send(Command::InstallUpdate);
        let deadline = Instant::now() + Duration::from_secs(10);
        while launcher.launched.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "installer never launched");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            launcher.launched.lock().unwrap()[0],
            (file, vec!["/S".to_string(), "/RELAUNCH".to_string()])
        );
    }
}
