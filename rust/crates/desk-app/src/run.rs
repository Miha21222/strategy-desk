//! The headless run the Task Scheduler starts:
//! `strategy-desk run --window eu|us|review [--date YYYY-MM-DD]` (TZ item 18).
//!
//! The binary parses its argv and calls [`run`]; everything else is here:
//! the settings, the sessionid from the credential store, the macro env,
//! `due_window` (the scheduler wakes the desk at every minute a window may
//! have; only the right one does work), then `claude -p <run_command>` in
//! the vault, its output into `<data>/logs/run-<D>-<w>.log`, exit code 0/1.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use desk_core::windows::WindowId;

use crate::chat::launch::{find_claude, ClaudeLaunch, MACRO_PROMPT};
use crate::claude::config::{AUTH_ENV_REMOVED, MACRO_ALLOWED, MACRO_DISALLOWED};
use crate::claude::{DriverEvent, Translator};
use crate::macro_env::Platform;
use crate::paths;
use crate::runtime;
use crate::secrets::SecretStore;
use crate::session_env::{self, SessionEnvInput};
use crate::settings_store::SettingsStore;
use desk_core::schedule::due_window;

/// A scheduled review gets this long before it is killed.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(90 * 60);

pub struct RunArgs<'a> {
    pub window: WindowId,
    /// `--date`: a run by hand for that day; skips the «is it my minute» check.
    pub date: Option<NaiveDate>,
    pub now: DateTime<Utc>,
    /// `None` = the platform data dir.
    pub data_dir: Option<PathBuf>,
    pub secrets: &'a dyn SecretStore,
    /// Tests: the fake claude. Production: empty (settings, DESK_CLAUDE_BIN, PATH).
    pub claude: ClaudeLaunch,
}

/// `--window eu --date 2026-11-26` → (window, date). `Err` = usage text.
pub fn parse_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Result<(WindowId, Option<NaiveDate>), String> {
    let mut window = None;
    let mut date = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--window" => {
                let v = it.next().unwrap_or_default();
                window = WindowId::ALL.into_iter().find(|w| w.as_str() == v);
                if window.is_none() {
                    return Err(format!("unknown window {v:?}: eu | us | review"));
                }
            }
            "--date" => {
                let v = it.next().unwrap_or_default();
                date = Some(desk_core::names::parse_date(&v).map_err(|e| e.to_string())?);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let window = window.ok_or("--window eu|us|review is required")?;
    Ok((window, date))
}

/// claude's argv for one headless review.
pub fn claude_args(window: WindowId, date: NaiveDate) -> Vec<String> {
    vec![
        "-p".into(),
        desk_core::prompts::run_command(window, date),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--max-turns".into(),
        "200".into(),
        "--allowedTools".into(),
        MACRO_ALLOWED.join(","),
        "--disallowedTools".into(),
        MACRO_DISALLOWED.join(","),
        "--append-system-prompt".into(),
        MACRO_PROMPT.trim().into(),
    ]
}

/// `<logs>/run.lock`: one run at a time. A lock older than the run timeout
/// is a crashed run's and is taken over.
pub(crate) struct RunLock {
    path: PathBuf,
}

impl RunLock {
    fn take(dir: &Path, now: DateTime<Utc>) -> Option<Self> {
        Self::take_named(dir, "run.lock", now, RUN_TIMEOUT)
    }

    /// The same lock under another name (`plan.lock`: a plan run and a
    /// review never wait for each other). `ttl` is the longest run that may
    /// hold it: an older lock is a crashed run's.
    pub(crate) fn take_named(
        dir: &Path,
        name: &str,
        now: DateTime<Utc>,
        ttl: Duration,
    ) -> Option<Self> {
        let path = dir.join(name);
        let _ = std::fs::create_dir_all(dir);
        for _ in 0..2 {
            match std::fs::File::create_new(&path) {
                Ok(mut f) => {
                    let _ = write!(f, "{} {}", std::process::id(), now.timestamp());
                    return Some(Self { path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_is_live(&path, now, ttl) {
                        return None;
                    }
                    let _ = std::fs::remove_file(&path);
                }
                Err(_) => return None,
            }
        }
        None
    }
}

/// The lock is held by a run that may still be going (not a crashed one's):
/// young enough, and its process is still there. A run killed by a restart
/// or by the shell leaves the file behind; without the pid check it blocked
/// every plan run for two hours (found 14.12.2026).
fn lock_is_live(path: &Path, now: DateTime<Utc>, ttl: Duration) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let mut parts = text.split_whitespace();
    let pid = parts.next().and_then(|s| s.parse::<u32>().ok());
    let young = parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .is_some_and(|at| now.timestamp() - at <= ttl.as_secs() as i64 + 600);
    young && pid.is_none_or(pid_alive)
}

/// Is a process with this id running now?
fn pid_alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    sys.process(pid).is_some()
}

/// A scheduled `strategy-desk run` is in progress (the updater must not
/// replace the exe under it): a review (`run.lock`) or a plan, BIAS or
/// alerts run (`plan.lock`). 17.12.2026: the update pressed during a plan
/// run started the installer, which could not replace the exe the run held,
/// and the desk came back on the old version without a word.
pub fn review_running(data: &Path, now: DateTime<Utc>) -> bool {
    let logs = paths::logs_dir(data);
    lock_is_live(&logs.join("run.lock"), now, RUN_TIMEOUT)
        || lock_is_live(&logs.join("plan.lock"), now, crate::plan_run::PLAN_TIMEOUT)
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) struct Log {
    file: Option<std::fs::File>,
}

impl Log {
    /// `<logs>/run-<D>-<tag>.log`; tag = the window, or `plan`.
    pub(crate) fn open(data: &Path, date: NaiveDate, tag: &str) -> (Self, PathBuf) {
        let dir = paths::logs_dir(data);
        let path = dir.join(format!("run-{}-{tag}.log", date.format("%Y-%m-%d")));
        let file = std::fs::create_dir_all(&dir)
            .and_then(|_| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
            })
            .ok();
        (Self { file }, path)
    }

    pub(crate) fn line(&mut self, s: &str) {
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    }
}

/// The whole headless run. Returns the process exit code.
///
/// Every step is also a journal line (target `desk_app::run`, CONTRACTS
/// «Журнал работы»); the `run-<D>-<w>.log` above stays what it was.
pub fn run(a: RunArgs<'_>) -> i32 {
    // Windows must not go back to sleep under a run it woke up for.
    let _awake = crate::awake::KeepAwake::hold();
    let t0 = std::time::Instant::now();
    tracing::info!(
        window = a.window.as_str(),
        date = %a.date.map(|d| d.to_string()).unwrap_or_default(),
        now = %a.now.to_rfc3339(),
        by_hand = a.date.is_some(),
        test_data_dir = a.data_dir.is_some(),
        "run: start"
    );
    let Some(data) = paths::data_dir(a.data_dir.as_deref()) else {
        tracing::error!("run: no data folder on this system");
        eprintln!("strategy-desk run: no data folder on this system");
        return 1;
    };
    // The Electron import and Documents\Strategy Desk only for the real data
    // dir (the rule AppConfig keeps too): a test's temp data dir must never
    // pick up the owner's real config or vault.
    let real = a.data_dir.is_none();
    let (settings, origin, settings_err) = SettingsStore::new(&data).load(
        real.then(paths::electron_config).flatten().as_deref(),
        real.then(paths::default_vault).flatten().as_deref(),
    );
    let today = a.now.with_timezone(&chrono_tz::Europe::Kyiv).date_naive();
    let date = a.date.unwrap_or(today);
    let (mut log, _) = Log::open(&data, date, a.window.as_str());
    log.line(&format!(
        "== {} run --window {}{}",
        a.now.to_rfc3339(),
        a.window.as_str(),
        a.date.map(|d| format!(" --date {d}")).unwrap_or_default()
    ));
    crate::journal::set_level(crate::journal::JournalLevel::from_detailed(
        settings.journal_detailed,
    ));
    tracing::info!(
        origin = ?origin,
        vault = settings.vault.as_deref().unwrap_or(""),
        schedule = ?settings.schedule,
        date = %date,
        "run: settings loaded"
    );
    if let Some(e) = settings_err {
        tracing::error!(error = %e, "run: settings unreadable, defaults used");
        log.line(&format!("settings: {e} (defaults used)"));
    }
    if a.date.is_none() {
        let due = due_window(a.now, &settings);
        tracing::info!(due = ?due.map(WindowId::as_str), mine = due == Some(a.window), "run: due-window decision");
        if due != Some(a.window) {
            log.line("not this window's minute: nothing to do");
            tracing::info!(ms = t0.elapsed().as_millis() as u64, "run: nothing to do");
            return 0;
        }
    }
    let Some(vault) = settings
        .vault
        .as_deref()
        .map(PathBuf::from)
        .filter(|v| v.is_dir())
    else {
        tracing::error!(vault = ?settings.vault, "run: no vault (missing or not a folder)");
        log.line("no vault: set one in the desk first");
        return 1;
    };
    let explicit = a.claude.program.clone().or_else(|| {
        (!settings.claude_bin.trim().is_empty()).then(|| PathBuf::from(settings.claude_bin.trim()))
    });
    let launch = ClaudeLaunch {
        program: explicit,
        ..a.claude.clone()
    };
    let Some(claude) = find_claude(&launch) else {
        tracing::error!(configured = ?launch.program, "run: claude not found (settings, DESK_CLAUDE_BIN, PATH)");
        log.line("claude not found (settings, DESK_CLAUDE_BIN, PATH)");
        return 1;
    };
    let rt = runtime::resolve(
        &paths::runtime_root(&data),
        paths::exe_dir().as_deref(),
        &settings.tvmcp_path,
    );
    // Which store (Debug carries no value): a test store shows up in the log.
    log.line(&format!("secrets: {:?}", a.secrets));
    // The vault contract, the same builder a chat uses (session_env.rs).
    let built = session_env::build(
        &SessionEnvInput {
            vault: &vault,
            claude: &claude,
            settings: &settings,
            runtime: &rt,
            secrets: a.secrets,
            platform: Platform::host(),
            base_path: session_env::process_path(),
        },
        &format!("run {}", a.window.as_str()),
    );
    tracing::info!(
        payload = rt.payload_dir.is_some(),
        python = ?built.python,
        "run: runtime"
    );
    tracing::info!(store = ?a.secrets, has_tv_session = built.has_tv_session, "run: secrets");
    // A review without TradingView data is not a review (TEST_PLAN №18 I).
    if !built.has_tv_session {
        tracing::error!(store = ?a.secrets, "run: no TradingView sessionid stored");
        log.line("no TradingView sessionid in the Credential Manager: set it in the desk (wizard, step «Сессия»)");
        return 1;
    }
    // Two runs at once (a late trigger meeting the next one): the second
    // leaves without work.
    let _lock = match RunLock::take(&paths::logs_dir(&data), a.now) {
        Some(l) => l,
        None => {
            tracing::info!("run: another run holds run.lock, nothing to do");
            log.line("another run is in progress: nothing to do");
            return 0;
        }
    };
    tracing::info!("run: lock taken");
    let mut env: BTreeMap<String, String> = built.env;
    env.extend(launch.env.clone());
    // Keys only: the cookie never reaches the log.
    log.line(&format!(
        "claude: {}  cwd: {}  env: {}",
        claude.display(),
        vault.display(),
        env.keys().cloned().collect::<Vec<_>>().join(",")
    ));

    let argv = claude_args(a.window, date);
    tracing::info!(
        program = %claude.display(),
        argv = ?crate::journal::argv_for_log(&[launch.program_args.clone(), argv.clone()].concat()),
        cwd = %vault.display(),
        env_keys = ?env.keys().collect::<Vec<_>>(),
        timeout_s = RUN_TIMEOUT.as_secs(),
        "run: spawning claude"
    );
    drive(
        &Drive {
            claude: &claude,
            program_args: &launch.program_args,
            argv: &argv,
            cwd: &vault,
            env: &env,
            timeout: RUN_TIMEOUT,
        },
        &mut log,
        t0,
    )
}

/// One `claude -p` process to its end.
pub(crate) struct Drive<'a> {
    pub claude: &'a Path,
    pub program_args: &'a [String],
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a BTreeMap<String, String>,
    pub timeout: Duration,
}

/// Spawn claude, stream its answer into the log, kill it after `timeout`.
/// Exit code 0/1.
pub(crate) fn drive(d: &Drive<'_>, log: &mut Log, t0: std::time::Instant) -> i32 {
    let (claude, vault, env) = (d.claude, d.cwd, d.env);
    let run_timeout = d.timeout;
    let mut cmd = Command::new(claude);
    cmd.args(d.program_args)
        .args(d.argv)
        .current_dir(vault)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in AUTH_ENV_REMOVED {
        cmd.env_remove(k);
    }
    cmd.envs(env);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(program = %claude.display(), error = %e, "run: cannot start claude");
            log.line(&format!("cannot start claude: {e}"));
            return 1;
        }
    };
    tracing::info!(pid = child.id(), "run: claude started");
    let stderr = child.stderr.take().map(|e| {
        std::thread::spawn(move || {
            BufReader::new(e)
                .lines()
                .map_while(Result::ok)
                .take(2000)
                .collect::<Vec<_>>()
        })
    });
    // A watchdog: a hung review must not still be there for the next run.
    let stdout = child.stdout.take();
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    let timed_out = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let watchdog = {
        let (child, timed_out) = (
            std::sync::Arc::clone(&child),
            std::sync::Arc::clone(&timed_out),
        );
        std::thread::spawn(move || {
            if done_rx.recv_timeout(run_timeout).is_err() {
                timed_out.store(true, std::sync::atomic::Ordering::SeqCst);
                tracing::error!(
                    timeout_s = run_timeout.as_secs(),
                    "run: watchdog, the review ran too long: killing claude"
                );
                // A poisoned lock still holds the child; kill it anyway.
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        })
    };
    let mut tr = Translator::new();
    let mut ev = Vec::new();
    let mut failed = false;
    let (mut text_chars, mut tool_calls, mut tools_failed) = (0usize, 0u32, 0u32);
    if let Some(out) = stdout {
        for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
            tr.feed(&String::from_utf8_lossy(&line), &mut ev);
            for e in ev.drain(..) {
                match e {
                    // The answer's text: the run log keeps it, the journal its length.
                    DriverEvent::TextDelta { text } => {
                        text_chars += text.chars().count();
                        log.line(&text)
                    }
                    DriverEvent::ToolCall { name, summary, .. } => {
                        tool_calls += 1;
                        tracing::debug!(tool = %name, "run: tool call");
                        log.line(&format!("[tool] {name}: {summary}"))
                    }
                    DriverEvent::ToolResult { ok: false, id } => {
                        tools_failed += 1;
                        tracing::warn!(tool_id = %id, "run: tool call failed");
                        log.line(&format!("[tool failed] {id}"))
                    }
                    DriverEvent::Error { key, detail } => {
                        failed = true;
                        tracing::error!(key = %key, detail = %detail, "run: claude reported an error");
                        log.line(&format!("[error] {key}: {detail}"));
                    }
                    DriverEvent::Usage {
                        input,
                        output,
                        cost_usd,
                    } => {
                        tracing::info!(
                            input_tokens = input,
                            output_tokens = output,
                            cost_usd = cost_usd.unwrap_or(0.0),
                            "run: usage"
                        );
                        log.line(&format!("[cost] {}", cost_usd.unwrap_or(0.0)))
                    }
                    DriverEvent::SessionStarted { session_id } => {
                        tracing::info!(session_id = %session_id, "run: claude session");
                    }
                    DriverEvent::Done { stop } => {
                        tracing::info!(stop = ?stop, "run: turn done");
                    }
                    _ => {}
                }
            }
        }
    }
    let status = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
    let _ = done_tx.send(());
    let _ = watchdog.join();
    let timed_out = timed_out.load(std::sync::atomic::Ordering::SeqCst);
    if timed_out {
        log.line("[timeout] the review ran too long and was stopped");
    }
    if let Some(h) = stderr {
        for (i, l) in h.join().unwrap_or_default().into_iter().enumerate() {
            if i < 200 {
                tracing::warn!(line = %l, "run: claude stderr");
            }
            log.line(&format!("[stderr] {l}"));
        }
    }
    let ok = !timed_out && !failed && status.as_ref().is_ok_and(|s| s.success());
    let summary = |code: i32| {
        let st = status
            .as_ref()
            .map_or_else(|e| e.to_string(), |s| s.to_string());
        let ms = t0.elapsed().as_millis() as u64;
        if ok {
            tracing::info!(code, status = %st, ms, text_chars, tool_calls, tools_failed, "run: finished");
        } else {
            tracing::error!(code, status = %st, ms, text_chars, tool_calls, tools_failed, timed_out, claude_error = failed, "run: failed");
        }
    };
    summary(i32::from(!ok));
    log.line(&format!(
        "== exit {}",
        status
            .map(|s| s.to_string())
            .unwrap_or_else(|e| e.to_string())
    ));
    i32::from(!ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 17.12.2026: the update went over a plan run, which holds `plan.lock`,
    /// not `run.lock`. Both keep the updater away.
    #[test]
    fn a_plan_run_counts_as_a_scheduled_run_for_the_updater() {
        let t = tempfile::tempdir().unwrap();
        let now = Utc::now();
        assert!(!review_running(t.path(), now));
        let logs = paths::logs_dir(t.path());
        std::fs::create_dir_all(&logs).unwrap();
        let mine = format!("{} {}", std::process::id(), now.timestamp());
        std::fs::write(logs.join("plan.lock"), &mine).unwrap();
        assert!(review_running(t.path(), now));
        std::fs::remove_file(logs.join("plan.lock")).unwrap();
        std::fs::write(logs.join("run.lock"), &mine).unwrap();
        assert!(review_running(t.path(), now));
    }

    /// A lock left by a killed run (14.12.2026) is not live, however young.
    #[test]
    fn a_lock_of_a_dead_process_is_taken_over() {
        let t = tempfile::tempdir().unwrap();
        let now = Utc::now();
        // No process has this id.
        std::fs::write(
            t.path().join("plan.lock"),
            format!("{} {}", u32::MAX - 7, now.timestamp()),
        )
        .unwrap();
        let ttl = Duration::from_secs(7200);
        assert!(!lock_is_live(&t.path().join("plan.lock"), now, ttl));
        let _lock = RunLock::take_named(t.path(), "plan.lock", now, ttl).expect("taken over");
        // Our own lock is live, and nobody else gets it.
        assert!(lock_is_live(&t.path().join("plan.lock"), now, ttl));
        assert!(RunLock::take_named(t.path(), "plan.lock", now, ttl).is_none());
    }
    use crate::secrets::MemoryStore;
    use chrono::TimeZone;
    use desk_core::settings::Settings;

    const FAKE: &str = "DESK_TEST_FAKE_RUN";

    /// The fake `claude -p`: records argv and env keys, prints a result.
    #[test]
    fn fake_run_entry() {
        let Ok(mode) = std::env::var(FAKE) else {
            return;
        };
        let argv: Vec<String> = std::env::args().skip_while(|a| a != "--").skip(1).collect();
        let keys: Vec<String> = std::env::vars()
            .map(|(k, _)| k)
            .filter(|k| k.starts_with("MACRO_") || k.starts_with("TV_"))
            .collect();
        let session = std::env::var("TV_SESSIONID").unwrap_or_default();
        if let Ok(p) = std::env::var("DESK_TEST_FAKE_OUT") {
            let _ = std::fs::write(p, serde_json::json!({ "argv": argv, "keys": keys, "session": session, "cwd": std::env::current_dir().unwrap_or_default() }).to_string());
        }
        println!(
            r#"{{"type":"assistant","message":{{"id":"m","content":[{{"type":"text","text":"Обзор готов."}}]}},"parent_tool_use_id":null}}"#
        );
        if mode == "fail" {
            println!(
                r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["boom"],"session_id":"s"}}"#
            );
            std::process::exit(1);
        }
        println!(
            r#"{{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.5,"session_id":"s","usage":{{"input_tokens":1,"output_tokens":1}}}}"#
        );
        std::process::exit(0);
    }

    struct Rig {
        data: tempfile::TempDir,
        vault: tempfile::TempDir,
        out: PathBuf,
    }

    fn rig() -> Rig {
        let data = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        let s = Settings {
            vault: Some(vault.path().to_string_lossy().into_owned()),
            ..Settings::default()
        };
        SettingsStore::new(data.path()).save(&s).unwrap();
        let out = data.path().join("fake.json");
        Rig { data, vault, out }
    }

    fn launch(mode: &str, out: &Path) -> ClaudeLaunch {
        let mut l = ClaudeLaunch {
            program: Some(std::env::current_exe().unwrap()),
            program_args: [
                "--exact",
                "run::tests::fake_run_entry",
                "--nocapture",
                "-q",
                "--",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            ..ClaudeLaunch::default()
        };
        l.env.insert(FAKE.into(), mode.into());
        l.env
            .insert("DESK_TEST_FAKE_OUT".into(), out.display().to_string());
        l
    }

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        // November: Kyiv = UTC+2.
        Utc.with_ymd_and_hms(2026, 11, 26, h - 2, m, 0).unwrap()
    }

    #[test]
    fn args() {
        assert_eq!(
            parse_args(["--window".into(), "us".into()]).unwrap(),
            (WindowId::Us, None)
        );
        let (w, d) = parse_args([
            "--window".into(),
            "review".into(),
            "--date".into(),
            "2026-11-26".into(),
        ])
        .unwrap();
        assert_eq!(
            (w, d),
            (WindowId::Review, NaiveDate::from_ymd_opt(2026, 11, 26))
        );
        assert!(parse_args(["--window".into(), "asia".into()]).is_err());
        assert!(parse_args(Vec::<String>::new()).is_err());
        assert!(parse_args([
            "--window".into(),
            "eu".into(),
            "--date".into(),
            "2026-13-01".into()
        ])
        .is_err());
        let a = claude_args(WindowId::Eu, NaiveDate::from_ymd_opt(2026, 11, 26).unwrap());
        assert_eq!(&a[..2], ["-p", "/macro-review eu 2026-11-26"]);
        assert!(a.contains(&MACRO_ALLOWED.join(",")));
    }

    #[test]
    fn a_due_run_reviews_with_the_cookie_in_the_env_and_logs_without_it() {
        let r = rig();
        let secrets = MemoryStore::default();
        crate::secrets::set_tv_session(&secrets, "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4").unwrap();
        let code = run(RunArgs {
            window: WindowId::Eu,
            date: None,
            now: at(9, 1),
            data_dir: Some(r.data.path().to_path_buf()),
            secrets: &secrets,
            claude: launch("ok", &r.out),
        });
        assert_eq!(code, 0);
        let rec: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&r.out).unwrap()).unwrap();
        assert_eq!(rec["argv"][1], "/macro-review eu 2026-11-26");
        assert_eq!(
            rec["session"], "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4",
            "the cookie travels in the env"
        );
        assert_eq!(
            std::fs::canonicalize(rec["cwd"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(r.vault.path()).unwrap()
        );
        let log =
            std::fs::read_to_string(paths::logs_dir(r.data.path()).join("run-2026-11-26-eu.log"))
                .unwrap();
        assert!(log.contains("Обзор готов."), "{log}");
        assert!(log.contains("TV_SESSIONID"), "the key is listed");
        assert!(
            !log.contains("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4"),
            "the value never is"
        );
    }

    #[test]
    fn no_sessionid_is_exit_1_and_a_second_run_waits_its_turn() {
        let r = rig();
        let args = |secrets: &'static MemoryStore| RunArgs {
            window: WindowId::Eu,
            date: NaiveDate::from_ymd_opt(2026, 11, 26),
            now: at(9, 1),
            data_dir: Some(r.data.path().to_path_buf()),
            secrets,
            claude: launch("ok", &r.out),
        };
        static NONE: std::sync::LazyLock<MemoryStore> =
            std::sync::LazyLock::new(MemoryStore::default);
        static SOME: std::sync::LazyLock<MemoryStore> = std::sync::LazyLock::new(|| {
            let s = MemoryStore::default();
            let _ = crate::secrets::set_tv_session(&s, "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4");
            s
        });
        assert_eq!(run(args(&NONE)), 1);
        assert!(!r.out.exists(), "no review without TradingView data");
        let log =
            std::fs::read_to_string(paths::logs_dir(r.data.path()).join("run-2026-11-26-eu.log"))
                .unwrap();
        assert!(log.contains("no TradingView sessionid"), "{log}");
        // A fresh lock of another run: this one leaves without work.
        let lock = paths::logs_dir(r.data.path()).join("run.lock");
        // A live process's (ours): a dead pid's lock is taken over.
        let me = std::process::id();
        std::fs::write(&lock, format!("{me} {}", at(9, 0).timestamp())).unwrap();
        assert_eq!(run(args(&SOME)), 0);
        assert!(!r.out.exists());
        // A lock from yesterday is a crashed run's: taken over, and released after.
        std::fs::write(&lock, format!("{me} {}", at(9, 0).timestamp() - 86_400)).unwrap();
        assert_eq!(run(args(&SOME)), 0);
        assert!(r.out.exists());
        assert!(!lock.exists());
    }

    #[test]
    fn not_its_minute_does_nothing() {
        let r = rig();
        let code = run(RunArgs {
            window: WindowId::Us,
            date: None,
            now: at(9, 1),
            data_dir: Some(r.data.path().to_path_buf()),
            secrets: &MemoryStore::default(),
            claude: launch("ok", &r.out),
        });
        assert_eq!(code, 0);
        assert!(!r.out.exists(), "claude was not started");
    }

    #[test]
    fn a_failed_review_and_a_missing_vault_exit_1() {
        let r = rig();
        let args = |mode: &str| RunArgs {
            window: WindowId::Review,
            date: NaiveDate::from_ymd_opt(2026, 11, 25),
            now: at(12, 0),
            data_dir: Some(r.data.path().to_path_buf()),
            secrets: &*WITH_SESSION,
            claude: launch(mode, &r.out),
        };
        static WITH_SESSION: std::sync::LazyLock<MemoryStore> = std::sync::LazyLock::new(|| {
            let s = MemoryStore::default();
            let _ = crate::secrets::set_tv_session(&s, "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4");
            s
        });
        assert_eq!(run(args("fail")), 1);
        assert_eq!(run(args("ok")), 0, "--date skips the minute check");
        let s = Settings {
            vault: Some(r.data.path().join("gone").to_string_lossy().into_owned()),
            ..Settings::default()
        };
        SettingsStore::new(r.data.path()).save(&s).unwrap();
        assert_eq!(run(args("ok")), 1);
    }
}
