//! `strategy-desk run --task alerts --region eu|us [--date D]`: create the
//! IB Setups alerts of one window again (owner's ask of 14.12.2026: a plan run
//! that found TradingView in focus leaves `indicator.alerts: "pending"`, and
//! the way out was a `.cmd` file in the skill's folder).
//!
//! The desk does not touch the plan files: the skill's own `tv_alerts.py`
//! runs `ib-alerts.ps1 -Auto -Symbols <pair>` and writes the result into
//! `ott_<D>_<KEY>.json`; the watcher redraws «Алерты». One run at a time with
//! the plan (`plan.lock`): a plan run sets BIAS and creates alerts itself.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::{DateTime, NaiveDate, Utc};
use desk_core::vault::Region;

use crate::macro_env::Platform;
use crate::paths;
use crate::plan_run::{skill_bundle, skill_home, sync_skill, PLAN_TIMEOUT};
use crate::run::{Log, RunLock};
use crate::runtime;
use crate::settings_store::SettingsStore;

/// The skill's script, relative to the skill folder.
pub const SCRIPT: &str = "scripts/tv_alerts.py";

/// Exit codes of this run beside the tool's own (0, 1, 3, 4) and the
/// script's 2 («nothing to run»).
pub const EXIT_BUSY: i32 = 5;

/// `--region` / `--date` of `run --task alerts`. `Err` = usage text.
pub fn parse_args<I: IntoIterator<Item = String>>(
    args: I,
) -> Result<(Region, Option<NaiveDate>), String> {
    let (mut region, mut date) = (None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--task" => {
                let v = it.next().unwrap_or_default();
                if v != "alerts" {
                    return Err(format!("unknown task {v:?}: alerts"));
                }
            }
            "--region" => {
                let v = it.next().unwrap_or_default();
                region = Some(Region::parse(&v).ok_or(format!("unknown region {v:?}: eu | us"))?);
            }
            "--date" => {
                let v = it.next().unwrap_or_default();
                date = Some(desk_core::names::parse_date(&v).map_err(|e| e.to_string())?);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    region
        .map(|r| (r, date))
        .ok_or_else(|| "run --task alerts needs --region eu | us".to_owned())
}

pub struct AlertsArgs {
    pub region: Region,
    pub date: Option<NaiveDate>,
    pub now: DateTime<Utc>,
    pub data_dir: Option<PathBuf>,
    /// Tests: the interpreter, the bundled skill and the working folder.
    pub python: Option<PathBuf>,
    pub skill_src: Option<PathBuf>,
    pub skill_dst: Option<PathBuf>,
}

/// What the script is started with (after the interpreter).
pub fn script_args(
    skill: &Path,
    vault: &Path,
    date: NaiveDate,
    region: Region,
    port: u16,
) -> Vec<String> {
    vec![
        "-B".into(),
        skill.join(SCRIPT).to_string_lossy().into_owned(),
        "--date".into(),
        date.format("%Y-%m-%d").to_string(),
        "--region".into(),
        region.as_str().into(),
        "--state".into(),
        vault
            .join("indices-kb")
            .join("state")
            .to_string_lossy()
            .into_owned(),
        "--port".into(),
        port.to_string(),
    ]
}

/// The whole run. Every line goes to `<data>/logs/run-<D>-alerts.log` and to
/// stdout (the desk shows the last one next to the button).
pub fn run_alerts(a: AlertsArgs) -> i32 {
    // Windows must not go back to sleep under a run it woke up for.
    let _awake = crate::awake::KeepAwake::hold();
    let Some(data) = paths::data_dir(a.data_dir.as_deref()) else {
        eprintln!("strategy-desk run: no data folder on this system");
        return 1;
    };
    let real = a.data_dir.is_none();
    let (settings, _, _) = SettingsStore::new(&data).load(
        real.then(paths::electron_config).flatten().as_deref(),
        real.then(paths::default_vault).flatten().as_deref(),
    );
    let local = a.now.with_timezone(&chrono_tz::Europe::Kyiv);
    let date = a.date.unwrap_or(local.date_naive());
    let (mut log, _) = Log::open(&data, date, "alerts");
    let say = |log: &mut Log, s: &str| {
        log.line(s);
        println!("{s}");
    };
    log.line(&format!(
        "== {} run --task alerts --region {}",
        a.now.to_rfc3339(),
        a.region.as_str()
    ));
    let Some(vault) = settings
        .vault
        .as_deref()
        .map(PathBuf::from)
        .filter(|v| v.is_dir())
    else {
        say(&mut log, "Папка проекта не выбрана: откройте настройки.");
        return 1;
    };
    let Some(skill) = a.skill_dst.clone().or_else(skill_home) else {
        say(&mut log, "Нет домашней папки для скилла.");
        return 1;
    };
    let src = a.skill_src.clone().or_else(skill_bundle);
    match sync_skill(
        src.as_deref(),
        &skill,
        &local.format("%Y%m%d-%H%M").to_string(),
    ) {
        Ok(o) => log.line(&format!("skill: {o:?}")),
        Err(e) => log.line(&format!("skill sync failed: {e}")),
    }
    if !skill.join(SCRIPT).is_file() {
        say(
            &mut log,
            &format!("Нет скрипта алертов: {}", skill.join(SCRIPT).display()),
        );
        return 1;
    }
    // A plan run creates the alerts itself after BIAS: do not click
    // TradingView under it.
    let Some(_lock) =
        RunLock::take_named(&paths::logs_dir(&data), "plan.lock", a.now, PLAN_TIMEOUT)
    else {
        say(
            &mut log,
            "Сейчас идёт запуск плана, он создаёт алерты сам. Повторите, когда он закончится.",
        );
        return EXIT_BUSY;
    };
    let python = a.python.clone().unwrap_or_else(|| {
        let rt = runtime::resolve(
            &paths::runtime_root(&data),
            paths::exe_dir().as_deref(),
            &settings.tvmcp_path,
        );
        runtime::tools_python(&rt, &settings.tvmcp_path, Platform::host())
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("python"))
    });
    let args = script_args(&skill, &vault, date, a.region, settings.cdp_port);
    log.line(&format!("{} {}", python.display(), args.join(" ")));
    let mut cmd = Command::new(&python);
    cmd.args(&args)
        .current_dir(&vault)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            say(&mut log, &format!("Python не запустился: {e}"));
            return 1;
        }
    };
    let stderr = child.stderr.take().map(|e| {
        std::thread::spawn(move || {
            BufReader::new(e)
                .lines()
                .map_while(Result::ok)
                .take(200)
                .collect::<Vec<_>>()
        })
    });
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let line = line.trim_end();
            if !line.is_empty() {
                say(&mut log, line);
            }
        }
    }
    for line in stderr.and_then(|h| h.join().ok()).unwrap_or_default() {
        log.line(&format!("[stderr] {line}"));
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    log.line(&format!("== exit exit code: {code}"));
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn args_are_parsed() {
        assert_eq!(
            parse_args(s(&["--task", "alerts", "--region", "us"])).unwrap(),
            (Region::Us, None)
        );
        let (r, d) = parse_args(s(&[
            "--task",
            "alerts",
            "--region",
            "eu",
            "--date",
            "2026-12-14",
        ]))
        .unwrap();
        assert_eq!(r, Region::Eu);
        assert_eq!(d, NaiveDate::from_ymd_opt(2026, 12, 14));
        assert!(parse_args(s(&["--task", "alerts"])).is_err());
        assert!(parse_args(s(&["--task", "alerts", "--region", "asia"])).is_err());
        assert!(parse_args(s(&["--task", "plan", "--region", "eu"])).is_err());
        assert!(parse_args(s(&["--task", "alerts", "--region", "eu", "--x"])).is_err());
    }

    #[test]
    fn the_script_gets_the_day_the_pair_and_the_port() {
        let a = script_args(
            Path::new("/skill"),
            Path::new("/vault"),
            NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(),
            Region::Us,
            9223,
        );
        assert_eq!(a[0], "-B");
        assert!(a[1].ends_with("tv_alerts.py"));
        assert_eq!(
            &a[2..6],
            &s(&["--date", "2026-12-14", "--region", "us"])[..]
        );
        assert!(a[7].replace('\\', "/").ends_with("/vault/indices-kb/state"));
        assert_eq!(&a[8..], &s(&["--port", "9223"])[..]);
    }

    /// No vault, then a plan run in progress: nothing is started.
    #[test]
    fn refuses_without_a_vault_and_under_a_plan_run() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let args = |data: &Path, skill: &Path| AlertsArgs {
            region: Region::Eu,
            date: None,
            now: Utc::now(),
            data_dir: Some(data.to_path_buf()),
            python: Some(PathBuf::from("no-such-python-here")),
            skill_src: None,
            skill_dst: Some(skill.to_path_buf()),
        };
        let skill = t.path().join("skill");
        assert_eq!(run_alerts(args(&data, &skill)), 1);

        let vault = t.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            data.join("settings.json"),
            serde_json::json!({ "vault": vault }).to_string(),
        )
        .unwrap();
        // No script in the skill folder.
        assert_eq!(run_alerts(args(&data, &skill)), 1);
        std::fs::create_dir_all(skill.join("scripts")).unwrap();
        std::fs::write(skill.join(SCRIPT), "").unwrap();
        // A plan run holds the lock.
        let lock = RunLock::take_named(
            &paths::logs_dir(&data),
            "plan.lock",
            Utc::now(),
            PLAN_TIMEOUT,
        )
        .unwrap();
        assert_eq!(run_alerts(args(&data, &skill)), EXIT_BUSY);
        drop(lock);
        // The lock is free: the interpreter is the next thing asked for.
        assert_eq!(run_alerts(args(&data, &skill)), 1);
        let log = std::fs::read_dir(paths::logs_dir(&data))
            .unwrap()
            .filter_map(Result::ok)
            .find(|e| e.file_name().to_string_lossy().ends_with("-alerts.log"))
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .unwrap();
        assert!(log.contains("run --task alerts --region eu"), "{log}");
        assert!(log.contains("идёт запуск плана"), "{log}");
    }
}
