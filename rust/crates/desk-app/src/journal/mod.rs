//! The session journal: one JSON-lines file per process run, from launch to
//! shutdown, for the window app and for every headless `run --window …`
//! (docs/rust/CONTRACTS.md «Журнал работы»).
//!
//! `<data>/logs/<app|run-eu|run-us|run-review>-YYYY-MM-DD_HH-MM-SS-<pid>.jsonl`,
//! one object per line: `ts` (local, with offset), `lvl`, `target`, `msg`,
//! then the event's own fields. The first line is `session_start`, the last
//! `session_end`; a file without the latter is reported by the next session
//! of the same kind (`previous_session`, and a `previous_session_unclean`
//! warning).
//!
//! Everything goes through `tracing`: desk-app, desk-core and desk-ui log
//! with the ordinary macros (`tracing::info!(…)`), the targets are the module
//! paths. [`init`] costs a channel, a thread spawn and the subscriber: the
//! folder, retention, the previous file and the open are the writer thread's
//! (`writer.rs`).
//!
//! What never reaches the file: secret values (see [`set_secrets`] and
//! `redact.rs`), environment values, chat message text (lengths, counts, tool
//! names and durations only), the contents of the owner's two files beyond
//! region, side and answer ids.

mod files;
mod line;
mod redact;
mod writer;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::Local;
use desk_core::windows::WindowId;
use serde_json::Value;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

pub use files::{file_name, parse_name, Parsed, Previous, CAP_BYTES, KEEP_DAYS};
pub use line::{format_line, ts_now, JournalLayer};
pub use redact::{redact, secrets, set_secrets, MASK};

/// Which process this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    /// The window.
    App,
    /// `strategy-desk run --window <w>` (the Task Scheduler, or by hand).
    Run(WindowId),
    /// `strategy-desk run --task plan` («План дня», 0.5).
    Plan,
}

impl SessionKind {
    /// The file name's first part.
    pub fn prefix(self) -> &'static str {
        match self {
            SessionKind::App => "app",
            SessionKind::Run(WindowId::Eu) => "run-eu",
            SessionKind::Run(WindowId::Us) => "run-us",
            SessionKind::Run(WindowId::Review) => "run-review",
            SessionKind::Plan => "run-plan",
        }
    }
}

/// `Normal` = info and above; `Detailed` = plus debug of the desk's own crates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JournalLevel {
    Normal,
    /// The default in 0.3.x (`settings.journal_detailed`).
    #[default]
    Detailed,
}

impl JournalLevel {
    pub fn from_detailed(detailed: bool) -> Self {
        if detailed {
            JournalLevel::Detailed
        } else {
            JournalLevel::Normal
        }
    }
}

const TARGET: &str = "desk_app::journal";

static CURRENT: OnceLock<PathBuf> = OnceLock::new();
/// The global session's end, for [`end_process`].
static GLOBAL: OnceLock<Ender> = OnceLock::new();
static LEVEL: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// `<data>/logs`.
pub fn logs_dir(data: &Path) -> PathBuf {
    crate::paths::logs_dir(data)
}

/// This process's journal file (after [`init`]); the file itself appears a
/// moment later, when the writer thread has opened it.
pub fn current_file() -> Option<PathBuf> {
    CURRENT.get().cloned()
}

/// Switch between Normal and Detailed at run time (the settings changed).
pub fn set_level(level: JournalLevel) {
    if let Some(l) = LEVEL.get() {
        l.store(level == JournalLevel::Detailed, Ordering::Relaxed);
    }
}

/// The build's git commit (desk-app's build.rs).
pub const GIT_SHA: &str = env!("DESK_GIT_SHA");

/// The command line without the program, each argument redacted and cut.
fn sanitized_args() -> Vec<Value> {
    let secrets = redact::secrets();
    std::env::args_os()
        .skip(1)
        .take(32)
        .map(|a| {
            let a = a.to_string_lossy();
            Value::from(line::cut(&redact::redact(&a, &secrets)))
        })
        .collect()
}

/// An argv as the journal shows it: long values (a system prompt, a review
/// command) become their first words and their length.
pub fn argv_for_log(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| {
            let n = a.chars().count();
            if n <= 120 {
                a.clone()
            } else {
                let head: String = a.chars().take(48).collect();
                format!("{head}…<{n} chars>")
            }
        })
        .collect()
}

/// The fields of `session_start` that are known without touching the disk.
fn start_fields(kind: SessionKind, data_dir: &Path, level: JournalLevel) -> Vec<(String, Value)> {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let window = match kind {
        SessionKind::App => Value::Null,
        SessionKind::Run(w) => Value::from(w.as_str()),
        SessionKind::Plan => Value::from("plan"),
    };
    vec![
        (
            "version".into(),
            Value::from(crate::update::current_version()),
        ),
        ("git_sha".into(), Value::from(GIT_SHA)),
        ("kind".into(), Value::from(kind.prefix())),
        ("window".into(), window),
        ("pid".into(), Value::from(std::process::id())),
        ("exe".into(), Value::from(exe)),
        ("args".into(), Value::Array(sanitized_args())),
        (
            "data_dir".into(),
            Value::from(data_dir.display().to_string()),
        ),
        (
            "level".into(),
            Value::from(match level {
                JournalLevel::Normal => "normal",
                JournalLevel::Detailed => "detailed",
            }),
        ),
        ("os_family".into(), Value::from(std::env::consts::OS)),
    ]
}

/// Writes `session_end` once, from whichever path ends the process first.
#[derive(Clone)]
struct Ender {
    sink: Option<line::Sink>,
    started: Instant,
    ended: Arc<AtomicBool>,
}

impl Ender {
    fn end(&self, reason: &str) {
        if self.ended.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(sink) = self.sink.as_ref() else {
            return;
        };
        let up = self.started.elapsed().as_secs_f64();
        let text = format_line(
            &ts_now(),
            &Level::INFO,
            TARGET,
            "session_end",
            &[
                ("reason".into(), Value::from(line::cut(reason))),
                ("uptime_s".into(), Value::from((up * 10.0).round() / 10.0)),
            ],
        );
        sink.line(Level::INFO, text);
        sink.flush(Duration::from_secs(3));
    }
}

/// End the global session now: for a path that leaves the process without
/// unwinding (`std::process::exit` after the update installer started).
/// The guard's own `end` / drop then does nothing.
pub fn end_process(reason: &str) {
    if let Some(e) = GLOBAL.get() {
        e.end(reason);
    }
}

/// Write out everything this process logged so far (≤ 3 s); false without a journal.
pub fn flush_global() -> bool {
    GLOBAL
        .get()
        .and_then(|e| e.sink.as_ref())
        .is_some_and(|s| s.flush(Duration::from_secs(3)))
}

/// The journal file of the session before `current`, of the same kind.
pub fn previous_file(current: &Path) -> Option<PathBuf> {
    let name = current.file_name()?.to_str()?;
    let kind = parse_name(name)?.prefix;
    let all = files::list(current.parent()?);
    files::previous(&all, kind, name, &|_| false).map(|p| current.with_file_name(p.file))
}

/// The last `n` lines of this session's file, each through the redactor
/// (for a bug report's excerpt). Empty without a journal.
pub fn session_tail(n: usize) -> Vec<String> {
    flush_global();
    let Some(p) = current_file() else {
        return Vec::new();
    };
    tail_lines(&p, n, 512 * 1024)
}

/// The last `n` lines of `p` (reading at most `max` bytes of its end),
/// redacted again: the registry may know a secret now that it did not know
/// when the line was written.
pub fn tail_lines(p: &Path, n: usize, max: u64) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(max);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if from > 0 && !lines.is_empty() {
        lines.remove(0); // cut in the middle
    }
    let secrets = redact::secrets();
    let skip = lines.len().saturating_sub(n);
    lines[skip..]
        .iter()
        .map(|l| redact::redact(l, &secrets).into_owned())
        .collect()
}

/// Ends the session: `session_end {reason, uptime_s}` and a flush to disk.
/// [`JournalGuard::end`] names the reason; a guard dropped without it says «drop».
pub struct JournalGuard {
    ender: Ender,
    file: PathBuf,
}

impl JournalGuard {
    /// The file this guard's session writes.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Write `session_end` and wait (≤ 3 s) until it is on disk. Once only;
    /// a second call (or [`end_process`] before it) does nothing.
    pub fn end(&mut self, reason: &str) {
        self.ender.end(reason);
    }

    /// Everything logged so far is on disk (tests, before reading the file).
    pub fn flush(&self) -> bool {
        self.ender
            .sink
            .as_ref()
            .is_some_and(|s| s.flush(Duration::from_secs(3)))
    }
}

impl Drop for JournalGuard {
    fn drop(&mut self) {
        self.end("drop");
    }
}

/// A journal not yet installed anywhere: its layer, its guard. [`init`] makes
/// it the global subscriber; tests use `tracing::subscriber::with_default`.
pub struct Journal {
    pub layer: JournalLayer,
    pub guard: JournalGuard,
    sink: line::Sink,
}

/// Start a journal under `data_dir/logs` (the writer thread opens the file).
pub fn build(kind: SessionKind, data_dir: &Path, level: JournalLevel) -> Journal {
    build_with(kind, data_dir, level, CAP_BYTES)
}

fn build_with(kind: SessionKind, data_dir: &Path, level: JournalLevel, cap: u64) -> Journal {
    let started = Local::now();
    let dir = logs_dir(data_dir);
    let name = file_name(kind.prefix(), &started, std::process::id());
    let file = dir.join(&name);
    let (sink, rx) = line::Sink::new();
    let detailed = Arc::new(AtomicBool::new(level == JournalLevel::Detailed));
    let start = writer::Start {
        dir,
        data_dir: data_dir.to_path_buf(),
        prefix: kind.prefix(),
        file_name: name,
        started,
        fields: start_fields(kind, data_dir, level),
        cap_bytes: cap,
    };
    // A thread that cannot start leaves the desk without a journal, not
    // without a desk: lines then go nowhere (the channel's receiver is gone).
    let ok = writer::spawn(start, rx, sink.clone()).is_ok();
    Journal {
        layer: JournalLayer::new(sink.clone(), Arc::clone(&detailed)),
        guard: JournalGuard {
            ender: Ender {
                sink: ok.then(|| sink.clone()),
                started: Instant::now(),
                ended: Arc::new(AtomicBool::new(false)),
            },
            file,
        },
        sink,
    }
}

/// Install the journal for this process: the global `tracing` subscriber and
/// a panic hook that logs `panic {msg, location, backtrace}` and flushes
/// before the default hook runs (the release build then aborts). Keep the
/// guard alive until the end and call [`JournalGuard::end`] with the reason.
///
/// A second call in the same process (tests) returns a guard of a journal
/// that is not the global one.
pub fn init(kind: SessionKind, data_dir: &Path, level: JournalLevel) -> JournalGuard {
    let t0 = Instant::now();
    let j = build(kind, data_dir, level);
    let detailed = j.layer.detailed_flag();
    let subscriber = tracing_subscriber::registry().with(j.layer);
    if tracing::subscriber::set_global_default(subscriber).is_ok() {
        let _ = LEVEL.set(detailed);
        let _ = GLOBAL.set(j.guard.ender.clone());
        let _ = CURRENT.set(j.guard.file.clone());
        install_panic_hook(j.sink.clone());
    }
    tracing::debug!(
        target: TARGET,
        init_us = t0.elapsed().as_micros() as u64,
        "journal: init"
    );
    j.guard
}

fn install_panic_hook(sink: line::Sink) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(non-string payload)".into());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let text = format_line(
            &ts_now(),
            &Level::ERROR,
            TARGET,
            "panic",
            &[
                ("panic_msg".into(), Value::from(line::cut(&msg))),
                ("location".into(), Value::from(location)),
                ("thread".into(), Value::from(thread)),
                ("backtrace".into(), Value::from(line::cut(&bt))),
            ],
        );
        sink.line(Level::ERROR, text);
        // The writer itself may be the thread that panicked: bounded wait.
        sink.flush(Duration::from_secs(2));
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    fn read(p: &Path) -> Vec<Value> {
        std::fs::read_to_string(p)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect()
    }

    /// The whole path in one process: start, events at both levels, a
    /// secret registered mid-way, end; then a second session of the same
    /// kind that sees the first one as clean.
    #[test]
    fn a_session_file_from_start_to_end_with_nothing_secret_in_it() {
        let data = tempfile::tempdir().unwrap();
        std::fs::write(
            crate::paths::settings_file(data.path()),
            br#"{"vault": "/tmp/v-demo", "journal_detailed": false}"#,
        )
        .unwrap();
        const FAKE: &str = "fakesess1on0000journal0000test00";
        let Journal {
            layer, mut guard, ..
        } = build(
            SessionKind::Run(WindowId::Us),
            data.path(),
            JournalLevel::Normal,
        );
        let detailed = layer.detailed_flag();
        let sub = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "desk_app::run", step = "lock", "run: lock taken");
            tracing::debug!(target: "desk_app::run", "hidden at normal");
            detailed.store(true, Ordering::Relaxed);
            tracing::debug!(target: "desk_app::run", "shown at detailed");
            tracing::debug!(target: "ureq::x", "never: not a desk crate");
            set_secrets(&[FAKE]);
            tracing::error!(target: "desk_app::run", detail = %format!("claude said {FAKE}"), "run: failed");
            tracing::warn!(target: "desk_app::run", env = "TV_SESSIONID=abcdef123456", "run: env dump");
            tracing::info!(target: "desk_app::run", cookie = FAKE, "run: by name");
        });
        guard.end("exit 0");
        guard.end("twice"); // ignored
        let text = std::fs::read_to_string(guard.file()).unwrap();
        assert!(!text.contains(FAKE), "{text}");
        assert!(!text.contains("abcdef123456"), "{text}");
        let v = read(guard.file());
        let msgs: Vec<&str> = v.iter().map(|l| l["msg"].as_str().unwrap()).collect();
        assert_eq!(
            msgs,
            [
                "session_start",
                "run: lock taken",
                "shown at detailed",
                "run: failed",
                "run: env dump",
                "run: by name",
                "session_end"
            ]
        );
        let s = &v[0];
        assert_eq!(s["kind"], "run-us");
        assert_eq!(s["window"], "us");
        assert_eq!(s["pid"], std::process::id());
        assert_eq!(s["git_sha"], GIT_SHA);
        assert_eq!(s["vault"], "/tmp/v-demo");
        assert_eq!(s["settings"]["journal_detailed"], false);
        assert!(s["previous_session"].is_null());
        assert!(
            s["ts"].as_str().unwrap().len() >= 29,
            "local time with offset"
        );
        assert_eq!(v[3]["lvl"], "ERROR");
        assert_eq!(v[3]["detail"], "claude said ***");
        assert_eq!(v[6]["reason"], "exit 0");
        assert!(v[6]["uptime_s"].is_number());
        let name = guard
            .file()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(parse_name(&name).is_some_and(|p| p.prefix == "run-us"));
        drop(guard);

        // The next session of the kind: the previous one ended cleanly.
        std::thread::sleep(Duration::from_millis(1100)); // a new name (seconds)
        let j2 = build(
            SessionKind::Run(WindowId::Us),
            data.path(),
            JournalLevel::Normal,
        );
        assert!(j2.guard.flush());
        let v2 = read(j2.guard.file());
        assert_eq!(v2[0]["previous_session"]["file"], name);
        assert_eq!(v2[0]["previous_session"]["ended_cleanly"], true);
        assert_eq!(v2[0]["previous_session"]["last_msg"], "session_end");
        assert_eq!(v2.len(), 1, "no warning after a clean end");
    }

    #[test]
    fn a_session_without_an_end_is_reported_by_the_next_one_at_warn() {
        let data = tempfile::tempdir().unwrap();
        let logs = logs_dir(data.path());
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join("app-2026-11-28_09-00-00-999999123.jsonl"),
            "{\"ts\":\"2026-11-28T09:00:00.000+02:00\",\"lvl\":\"INFO\",\"target\":\"desk_app::journal\",\"msg\":\"session_start\"}\n\
             {\"ts\":\"2026-11-28T11:42:07.512+02:00\",\"lvl\":\"INFO\",\"target\":\"desk_app::chat\",\"msg\":\"chat: turn_start\"}\n",
        )
        .unwrap();
        let j = build(SessionKind::App, data.path(), JournalLevel::Detailed);
        assert!(j.guard.flush());
        let v = read(j.guard.file());
        assert_eq!(v[0]["msg"], "session_start");
        assert_eq!(v[0]["previous_session"]["ended_cleanly"], false);
        assert!(v[0]["settings"].is_null(), "no settings file yet");
        assert_eq!(v[1]["msg"], "previous_session_unclean");
        assert_eq!(v[1]["lvl"], "WARN");
        assert_eq!(
            v[1]["previous_session"]["last_event_ts"],
            "2026-11-28T11:42:07.512+02:00"
        );
        assert_eq!(v[1]["previous_session"]["last_msg"], "chat: turn_start");
    }

    #[test]
    fn retention_runs_at_start_and_spares_other_logs() {
        let data = tempfile::tempdir().unwrap();
        let logs = logs_dir(data.path());
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("app-2020-01-01_09-00-00-1.jsonl"), "{}\n").unwrap();
        std::fs::write(logs.join("run-2020-01-01-eu.log"), "kept").unwrap();
        let j = build_with(
            SessionKind::App,
            data.path(),
            JournalLevel::Normal,
            CAP_BYTES,
        );
        assert!(j.guard.flush());
        assert!(!logs.join("app-2020-01-01_09-00-00-1.jsonl").exists());
        assert!(logs.join("run-2020-01-01-eu.log").exists());
        let v = read(j.guard.file());
        assert_eq!(v[0]["retention"]["deleted"], 1);
    }

    #[test]
    fn long_arguments_are_shortened() {
        let a = argv_for_log(&["-p".into(), "x".repeat(500)]);
        assert_eq!(a[0], "-p");
        assert!(
            a[1].ends_with("…<500 chars>") && a[1].len() < 80,
            "{}",
            a[1]
        );
    }

    #[test]
    fn prefixes_and_levels() {
        assert_eq!(SessionKind::App.prefix(), "app");
        assert_eq!(SessionKind::Run(WindowId::Eu).prefix(), "run-eu");
        assert_eq!(SessionKind::Run(WindowId::Review).prefix(), "run-review");
        assert_eq!(JournalLevel::from_detailed(true), JournalLevel::Detailed);
        assert_eq!(JournalLevel::from_detailed(false), JournalLevel::Normal);
        assert_eq!(JournalLevel::default(), JournalLevel::Detailed);
    }
}
