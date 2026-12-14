//! «План дня» (0.5): the daily-trading-plan skill run by the desk.
//! `strategy-desk run --task plan [--mode eu|us|review] [--date D]`.
//!
//! The skill ships with the desk (`<install>\skills\daily-trading-plan`) and
//! is copied into its working folder `%USERPROFILE%\.tvmcp\skill_restore\
//! daily-trading-plan` when the bundled version is new ([`sync_skill`]): the
//! skill's SKILL.md, scripts and templates are replaced, its LESSONS.md and
//! the machine's `templates/tv_tabs.json` are kept (they are this PC's). The
//! old folder is copied aside first.
//!
//! Then `claude -p` with `prompt/daily-plan.md` in the vault: the skill writes
//! `indices-kb/state/ott_<D>_<SYM>.json` and the H1 picture, which «Траектория
//! ОТТ» shows. The Board of hypotheses is off (owner, 08.12.2026): the CLI has
//! no artifacts connector anyway. The agent never trades.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use desk_core::schedule::{plan_mode, PlanMode};

use crate::chat::launch::{find_claude, ClaudeLaunch};
use crate::macro_env::Platform;
use crate::paths;
use crate::run::{drive, Drive, Log};
use crate::runtime;
use crate::secrets::SecretStore;
use crate::session_env::{self, SessionEnvInput};
use crate::settings_store::SettingsStore;

/// The prompt of a run; `{NAME}` placeholders are filled in [`prompt`].
pub const PLAN_PROMPT: &str = include_str!("../../../../prompt/daily-plan.md");

/// A plan run gets two hours (two instruments, reviews, alerts).
pub const PLAN_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

/// Tools of a plan run: files, shells, the web for the macro. No MCP is
/// needed: the skill drives TradingView through its own scripts (CDP).
pub const PLAN_ALLOWED: &[&str] = &[
    "Bash",
    "PowerShell",
    "Read",
    "Write",
    "Edit",
    "Glob",
    "Grep",
    "WebSearch",
    "WebFetch",
    "TodoWrite",
];

/// `DESK_PLAN_TEST`: set for a test run by hand.
pub const TEST_ENV: &str = "DESK_PLAN_TEST";

/// What a test run adds to the prompt.
pub const TEST_NOTE: &str = "

ТЕСТОВЫЙ ПРОГОН (запрошен Майклом вручную). Строй план на {DATE} полностью, даже если окно уже прошло или файл плана уже есть: правила пропуска и «запуск не нужен» в этом прогоне не действуют. Анализ веди по графику как на момент до открытия окна, исход окна в план не подставляй. В ott-файл поставь \"test\": true. BIAS в индикатор не ставь, алерты не создавай и не удаляй, tv_ind.py set не вызывай, в Telegram не отправляй. Разбор вчерашних планов в этом прогоне не делай.
";

/// How long a plan run waits for the one in progress: as long as a run may last.
pub const PLAN_WAIT: Duration = PLAN_TIMEOUT;

/// How often the waiting run looks at the lock.
pub const PLAN_POLL: Duration = Duration::from_secs(30);

/// What [`take_or_wait`] got.
pub(crate) enum Wait {
    /// `plan.lock` is ours, after `waited`.
    Got {
        lock: crate::run::RunLock,
        waited: Duration,
    },
    /// Another run holds `plan.lock` and a third already waits for it.
    Queued,
    /// The run in progress outlived `wait`.
    TimedOut,
}

/// `plan.lock`, or a place in the queue behind the run that holds it: one
/// waiter at most (`plan.wait.lock`), it polls every `poll` up to `wait`.
pub(crate) fn take_or_wait(
    dir: &Path,
    now: DateTime<Utc>,
    wait: Duration,
    poll: Duration,
    mut clock: impl FnMut() -> DateTime<Utc>,
    mut sleep: impl FnMut(Duration),
) -> Wait {
    use crate::run::RunLock;
    if let Some(lock) = RunLock::take_named(dir, "plan.lock", now, PLAN_TIMEOUT) {
        return Wait::Got {
            lock,
            waited: Duration::ZERO,
        };
    }
    let Some(_waiter) = RunLock::take_named(dir, "plan.wait.lock", now, PLAN_WAIT) else {
        return Wait::Queued;
    };
    loop {
        sleep(poll);
        let t = clock();
        let waited = (t - now).to_std().unwrap_or_default();
        if let Some(lock) = RunLock::take_named(dir, "plan.lock", t, PLAN_TIMEOUT) {
            return Wait::Got { lock, waited };
        }
        if waited >= wait {
            return Wait::TimedOut;
        }
    }
}

/// The skill's folder name, in the installer and in the working place.
pub const SKILL_NAME: &str = "daily-trading-plan";

/// `--mode` / `--date` of `run --task plan`. `Err` = usage text.
pub fn parse_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Result<(Option<PlanMode>, Option<NaiveDate>), String> {
    let (mut mode, mut date) = (None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--task" => {
                let v = it.next().unwrap_or_default();
                if v != "plan" {
                    return Err(format!("unknown task {v:?}: plan"));
                }
            }
            "--mode" => {
                let v = it.next().unwrap_or_default();
                mode = Some(
                    PlanMode::parse(&v).ok_or(format!("unknown mode {v:?}: eu | us | review"))?,
                );
            }
            "--date" => {
                let v = it.next().unwrap_or_default();
                date = Some(desk_core::names::parse_date(&v).map_err(|e| e.to_string())?);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok((mode, date))
}

pub struct PlanArgs<'a> {
    pub mode: Option<PlanMode>,
    pub date: Option<NaiveDate>,
    pub now: DateTime<Utc>,
    pub data_dir: Option<PathBuf>,
    pub secrets: &'a dyn SecretStore,
    pub claude: ClaudeLaunch,
    /// Tests: the bundled skill and the working folder.
    pub skill_src: Option<PathBuf>,
    pub skill_dst: Option<PathBuf>,
}

/// `%USERPROFILE%\.tvmcp\skill_restore\daily-trading-plan`.
pub fn skill_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| {
            PathBuf::from(h)
                .join(".tvmcp")
                .join("skill_restore")
                .join(SKILL_NAME)
        })
}

/// `<install>\skills\daily-trading-plan`; `DESK_SKILL_SRC` overrides (dev, tests).
pub fn skill_bundle() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("DESK_SKILL_SRC") {
        return Some(PathBuf::from(p));
    }
    paths::exe_dir()
        .map(|d| d.join("skills").join(SKILL_NAME))
        .filter(|p| p.join("SKILL.md").is_file())
}

/// What [`sync_skill`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// The working folder already has this version.
    Same(String),
    /// Copied; the old folder (if any) went to `backup`.
    Updated {
        version: String,
        backup: Option<PathBuf>,
    },
    /// No bundled skill (a dev build): the working folder is used as it is.
    NoBundle,
}

/// Files of the working folder that are this PC's and never replaced.
const KEEP: &[&str] = &["LESSONS.md", "templates/tv_tabs.json"];

fn copy_tree(src: &Path, dst: &Path, rel: &str, keep_existing: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "__pycache__" || name.contains(".bak") {
            continue;
        }
        let r = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let to = dst.join(&name);
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to, &r, keep_existing)?;
        } else if !(keep_existing && KEEP.contains(&r.as_str()) && to.exists()) {
            std::fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

/// Bring the working folder to the bundled version. The marker is
/// `.sd-version` in the working folder = `SD-VERSION` of the bundle.
pub fn sync_skill(src: Option<&Path>, dst: &Path, stamp: &str) -> std::io::Result<SyncOutcome> {
    let Some(src) = src.filter(|s| s.join("SKILL.md").is_file()) else {
        return Ok(SyncOutcome::NoBundle);
    };
    let version = std::fs::read_to_string(src.join("SD-VERSION"))
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    let have = std::fs::read_to_string(dst.join(".sd-version"))
        .map(|s| s.trim().to_owned())
        .ok();
    if have.as_deref() == Some(version.as_str()) {
        return Ok(SyncOutcome::Same(version));
    }
    let mut backup = None;
    if dst.join("SKILL.md").is_file() {
        let name = format!(
            "{}.bak-{}-{stamp}",
            dst.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            have.as_deref().unwrap_or("own")
        );
        let to = dst.with_file_name(name);
        copy_tree(dst, &to, "", false)?;
        backup = Some(to);
    }
    copy_tree(src, dst, "", true)?;
    std::fs::write(dst.join(".sd-version"), &version)?;
    Ok(SyncOutcome::Updated { version, backup })
}

/// The prompt with its placeholders filled.
pub fn prompt(
    mode: PlanMode,
    date: NaiveDate,
    now_local: &str,
    skill: &Path,
    python: &str,
    tvmcp: &str,
    cdp_port: u16,
) -> String {
    PLAN_PROMPT
        .replace("{SKILL_DIR}", &skill.display().to_string())
        .replace("{PYTHON}", python)
        .replace("{TVMCP}", tvmcp)
        .replace("{CDP_PORT}", &cdp_port.to_string())
        .replace("{MODE}", mode.as_str())
        .replace("{DATE}", &date.format("%Y-%m-%d").to_string())
        .replace("{NOW}", now_local)
}

/// claude's argv for one plan run.
pub fn claude_args(prompt: String) -> Vec<String> {
    vec![
        "-p".into(),
        prompt,
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--max-turns".into(),
        "400".into(),
        "--allowedTools".into(),
        PLAN_ALLOWED.join(","),
        "--disallowedTools".into(),
        "Task,NotebookEdit,Skill".into(),
    ]
}

pub fn run_plan(a: PlanArgs<'_>) -> i32 {
    // Windows must not go back to sleep under a run it woke up for.
    let _awake = crate::awake::KeepAwake::hold();
    let t0 = std::time::Instant::now();
    let Some(data) = paths::data_dir(a.data_dir.as_deref()) else {
        eprintln!("strategy-desk run: no data folder on this system");
        return 1;
    };
    let real = a.data_dir.is_none();
    let (settings, _, settings_err) = SettingsStore::new(&data).load(
        real.then(paths::electron_config).flatten().as_deref(),
        real.then(paths::default_vault).flatten().as_deref(),
    );
    let local = a.now.with_timezone(&chrono_tz::Europe::Kyiv);
    let date = a.date.unwrap_or(local.date_naive());
    let (mut log, _) = Log::open(&data, date, "plan");
    log.line(&format!(
        "== {} run --task plan{}{}",
        a.now.to_rfc3339(),
        a.mode
            .map(|m| format!(" --mode {}", m.as_str()))
            .unwrap_or_default(),
        a.date.map(|d| format!(" --date {d}")).unwrap_or_default()
    ));
    if let Some(e) = settings_err {
        log.line(&format!("settings: {e} (defaults used)"));
    }
    let Some(mode) = a.mode.or_else(|| plan_mode(local.time())) else {
        log.line("no plan work at this hour: nothing to do");
        return 0;
    };
    let Some(vault) = settings
        .vault
        .as_deref()
        .map(PathBuf::from)
        .filter(|v| v.is_dir())
    else {
        log.line("no vault: set one in the desk first");
        return 1;
    };
    // The skill: bundled version into the working folder.
    let Some(skill) = a.skill_dst.clone().or_else(skill_home) else {
        log.line("no home folder for the skill");
        return 1;
    };
    let src = a.skill_src.clone().or_else(skill_bundle);
    match sync_skill(
        src.as_deref(),
        &skill,
        &local.format("%Y%m%d-%H%M").to_string(),
    ) {
        Ok(o) => {
            tracing::info!(outcome = ?o, "plan: skill sync");
            log.line(&format!("skill: {o:?}"));
        }
        Err(e) => {
            tracing::error!(error = %e, "plan: skill sync failed");
            log.line(&format!("skill sync failed: {e}"));
        }
    }
    if !skill.join("SKILL.md").is_file() {
        log.line(&format!("no skill at {}", skill.display()));
        return 1;
    }
    let explicit = a.claude.program.clone().or_else(|| {
        (!settings.claude_bin.trim().is_empty()).then(|| PathBuf::from(settings.claude_bin.trim()))
    });
    let launch = ClaudeLaunch {
        program: explicit,
        ..a.claude.clone()
    };
    let Some(claude) = find_claude(&launch) else {
        log.line("claude not found (settings, DESK_CLAUDE_BIN, PATH)");
        return 1;
    };
    let rt = runtime::resolve(
        &paths::runtime_root(&data),
        paths::exe_dir().as_deref(),
        &settings.tvmcp_path,
    );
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
        "run plan",
    );
    // One plan run at a time; reviews have their own lock. A run that finds
    // another one going waits for it (10.12.2026: the laptop woke at 10:40,
    // the 08:30 and 09:40 jobs fired together, and the second one, the step
    // that sets BIAS, gave up). One run waits at most; a third has nothing to
    // add, the waiting one will do the next step.
    let (_lock, waited) = match take_or_wait(
        &paths::logs_dir(&data),
        a.now,
        PLAN_WAIT,
        PLAN_POLL,
        Utc::now,
        std::thread::sleep,
    ) {
        Wait::Got { lock, waited } => {
            if !waited.is_zero() {
                log.line(&format!(
                    "waited {} min for the previous plan run",
                    waited.as_secs() / 60
                ));
            }
            (lock, waited)
        }
        Wait::Queued => {
            log.line("another plan run is in progress and one already waits: nothing to do");
            return 0;
        }
        Wait::TimedOut => {
            log.line("the previous plan run did not end in time: nothing done");
            return 1;
        }
    };
    let python = built
        .python
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "python".into());
    let tvmcp = if settings.tvmcp_path.trim().is_empty() {
        std::env::var("USERPROFILE")
            .map(|h| format!(r"{h}\Projects\tradingview-mcp"))
            .unwrap_or_default()
    } else {
        settings.tvmcp_path.trim().to_owned()
    };
    let mut text = prompt(
        mode,
        date,
        // The clock after the wait: the skill picks its step by the files,
        // and writes the time it worked.
        &(local + chrono::Duration::from_std(waited).unwrap_or_default())
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        &skill,
        &python,
        &tvmcp,
        settings.cdp_port,
    );
    // A dry run by hand (`DESK_PLAN_TEST=1`): the plan of a past window, to
    // see it in the desk, without touching the live indicator or Telegram.
    if std::env::var_os(TEST_ENV).is_some() {
        log.line("test run: past window allowed, no BIAS, alerts or Telegram");
        text.push_str(&TEST_NOTE.replace("{DATE}", &date.format("%Y-%m-%d").to_string()));
    }
    let mut env: BTreeMap<String, String> = built.env;
    env.extend(launch.env.clone());
    // The skill never needs the TradingView cookie: it reads the charts by CDP.
    env.remove("TV_SESSIONID");
    log.line(&format!(
        "mode: {}  claude: {}  skill: {}",
        mode.as_str(),
        claude.display(),
        skill.display()
    ));
    let argv = claude_args(text);
    drive(
        &Drive {
            claude: &claude,
            program_args: &launch.program_args,
            argv: &argv,
            cwd: &vault,
            env: &env,
            timeout: PLAN_TIMEOUT,
        },
        &mut log,
        t0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(min: i64) -> DateTime<Utc> {
        chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 12, 10, 8, 40, 0).unwrap()
            + chrono::Duration::minutes(min)
    }

    /// 10.12.2026 10:40: the 08:30 and 09:40 jobs fire together. The second
    /// waits for the first and runs after it, a third does not queue.
    #[test]
    fn a_second_plan_run_waits_for_the_first() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let Wait::Got {
            lock: first,
            waited,
        } = take_or_wait(dir, at(0), PLAN_WAIT, PLAN_POLL, || at(0), |_| {})
        else {
            panic!("the first run takes the lock");
        };
        assert!(waited.is_zero());
        // While the second polls, a third comes and finds the queue taken;
        // the first ends at minute 12.
        let minute = std::cell::Cell::new(0);
        let mut first = Some(first);
        let mut third_queued = false;
        let got = take_or_wait(
            dir,
            at(0),
            PLAN_WAIT,
            PLAN_POLL,
            || at(minute.get()),
            |_| {
                minute.set(minute.get() + 1);
                if minute.get() == 3 {
                    third_queued = matches!(
                        take_or_wait(dir, at(3), PLAN_WAIT, PLAN_POLL, || at(3), |_| {}),
                        Wait::Queued
                    );
                }
                if minute.get() == 12 {
                    first.take();
                }
            },
        );
        assert!(third_queued, "one waiter at most");
        match got {
            Wait::Got { waited, .. } => assert_eq!(waited, Duration::from_secs(12 * 60)),
            _ => panic!("the second run gets the lock when the first ends"),
        }
        assert!(
            !dir.join("plan.wait.lock").exists(),
            "the queue is free again"
        );
    }

    #[test]
    fn a_run_that_never_ends_is_not_waited_for_forever() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let _first = match take_or_wait(dir, at(0), PLAN_WAIT, PLAN_POLL, || at(0), |_| {}) {
            Wait::Got { lock, .. } => lock,
            _ => panic!("the first run takes the lock"),
        };
        let minute = std::cell::Cell::new(0);
        let got = take_or_wait(
            dir,
            at(0),
            Duration::from_secs(30 * 60),
            PLAN_POLL,
            || at(minute.get()),
            |_| minute.set(minute.get() + 1),
        );
        assert!(matches!(got, Wait::TimedOut));
        assert!(!dir.join("plan.wait.lock").exists());
    }

    #[test]
    fn args() {
        assert_eq!(
            parse_args(["--task".into(), "plan".into()]).unwrap(),
            (None, None)
        );
        let (m, d) = parse_args([
            "--task".into(),
            "plan".into(),
            "--mode".into(),
            "us".into(),
            "--date".into(),
            "2026-12-08".into(),
        ])
        .unwrap();
        assert_eq!(m, Some(PlanMode::Us));
        assert_eq!(d.unwrap().to_string(), "2026-12-08");
        assert!(parse_args(["--task".into(), "x".into()]).is_err());
        assert!(parse_args(["--mode".into(), "asia".into()]).is_err());
    }

    #[test]
    fn the_prompt_has_no_placeholder_left() {
        let p = prompt(
            PlanMode::Eu,
            NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
            "2026-12-09 08:30",
            Path::new(r"C:\u\.tvmcp\skill_restore\daily-trading-plan"),
            "py.exe",
            r"C:\tvmcp",
            9223,
        );
        for k in [
            "{SKILL_DIR}",
            "{PYTHON}",
            "{TVMCP}",
            "{CDP_PORT}",
            "{MODE}",
            "{DATE}",
            "{NOW}",
        ] {
            assert!(!p.contains(k), "{k} left");
        }
        assert!(p.contains("ott_2026-12-09_<КЛЮЧ>.json"));
        assert!(p.contains("**Доводка**"));
        assert!(p.contains("indices-kb/journal/ott-lessons.md"));
        assert!(p.contains("Режим: eu"));
        assert!(p.contains("Доска гипотез отключена"));
    }

    #[test]
    fn sync_keeps_lessons_and_tabs_and_backs_up() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("bundle");
        let dst = t.path().join("skill_restore").join(SKILL_NAME);
        std::fs::create_dir_all(src.join("scripts")).unwrap();
        std::fs::create_dir_all(src.join("templates")).unwrap();
        std::fs::write(src.join("SKILL.md"), "new").unwrap();
        std::fs::write(src.join("LESSONS.md"), "bundled lessons").unwrap();
        std::fs::write(src.join("SD-VERSION"), "1.19-sd1\n").unwrap();
        std::fs::write(src.join("scripts").join("tv_ib.py"), "x").unwrap();
        std::fs::write(src.join("scripts").join("tv_ib.py.bak-1.19"), "old").unwrap();
        std::fs::write(src.join("templates").join("tv_tabs.json"), "bundled").unwrap();

        // A fresh PC: everything is copied, lessons included.
        let o = sync_skill(Some(&src), &dst, "t1").unwrap();
        assert_eq!(
            o,
            SyncOutcome::Updated {
                version: "1.19-sd1".into(),
                backup: None
            }
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("LESSONS.md")).unwrap(),
            "bundled lessons"
        );
        assert!(!dst.join("scripts").join("tv_ib.py.bak-1.19").exists());
        assert_eq!(
            sync_skill(Some(&src), &dst, "t2").unwrap(),
            SyncOutcome::Same("1.19-sd1".into())
        );

        // The PC learned lessons and has its own tabs; a new bundle arrives.
        std::fs::write(dst.join("LESSONS.md"), "live lessons").unwrap();
        std::fs::write(dst.join("templates").join("tv_tabs.json"), "mine").unwrap();
        std::fs::write(src.join("SD-VERSION"), "1.19-sd2").unwrap();
        std::fs::write(src.join("SKILL.md"), "newer").unwrap();
        let o = sync_skill(Some(&src), &dst, "t3").unwrap();
        let SyncOutcome::Updated {
            backup: Some(b), ..
        } = o
        else {
            panic!("{o:?}")
        };
        assert_eq!(
            std::fs::read_to_string(dst.join("SKILL.md")).unwrap(),
            "newer"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("LESSONS.md")).unwrap(),
            "live lessons"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("templates").join("tv_tabs.json")).unwrap(),
            "mine"
        );
        assert_eq!(std::fs::read_to_string(b.join("SKILL.md")).unwrap(), "new");
        assert!(b
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("1.19-sd1"));

        // No bundle: nothing touched.
        assert_eq!(sync_skill(None, &dst, "t4").unwrap(), SyncOutcome::NoBundle);
    }
}
