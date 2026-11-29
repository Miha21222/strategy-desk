//! Stage 6 on a FRESH Windows user, with the real OS pieces (TZ stage 6:
//! «новый пользователь Windows, мастер с нуля до запланированного обзора»).
//! Driven by `.github/workflows/rust-e2e-windows.yml` on windows-latest.
//!
//! DESTRUCTIVE for the user running it: these tests write and delete the
//! `strategy-desk`/`tv_session` credential, register and DELETE every
//! «Strategy Desk *» and «Trading Macro *» Task Scheduler job, and clear user
//! environment variables. So every test is `#[ignore]` AND refuses to start
//! unless it runs on a GitHub-hosted runner with `DESK_E2E_FRESH_VM=1` —
//! `cargo test -- --ignored` on the owner's PC fails instead of wiping his
//! schedule.
//!
//! Inputs: `DESK_E2E_EXE` = the built `strategy-desk.exe` the jobs point at;
//! `DESK_E2E_STAGE` = the installer's layout: a folder with `tvmcp/` and no
//! uv (provision only; the task downloads the pinned uv, as on a trader's PC).
#![cfg(windows)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_app::macro_env::{Platform, TOOLS_IMPORT_CODE};
use desk_app::runtime::{self, RuntimePaths};
use desk_app::scheduler;
use desk_app::secrets::{self, KeyringStore, SecretStore};
use desk_app::tasks::{self, PlanCtx, TaskEvent, TaskId};
use desk_core::schedule::{due_window, task_name, triggers};
use desk_core::settings::Settings;
use desk_core::windows::WindowId;

/// Obviously fake, of the shape `set_tv_session` accepts.
const SESSION: &str = "testsessionnotreal0000";
const LEGACY: [&str; 3] = ["Trading Macro EU", "Trading Macro US", "Trading Review"];
/// Jobs an older desk could have left: a minute we still plan (its action
/// must be replaced) and one we never plan (it must go).
const STALE: [&str; 2] = ["Strategy Desk US 1500", "Strategy Desk EU 0900"];

fn gate() {
    let is = |k: &str, v: &str| std::env::var(k).is_ok_and(|x| x == v);
    assert!(
        is("DESK_E2E_FRESH_VM", "1")
            && is("GITHUB_ACTIONS", "true")
            && is("RUNNER_ENVIRONMENT", "github-hosted"),
        "refusing: this test rewrites the Task Scheduler, the Credential Manager and the user \
         environment of the account running it. It runs only on a throwaway GitHub-hosted VM \
         with DESK_E2E_FRESH_VM=1 (.github/workflows/rust-e2e-windows.yml)."
    );
}

fn exe() -> PathBuf {
    let p = PathBuf::from(std::env::var("DESK_E2E_EXE").expect("DESK_E2E_EXE = strategy-desk.exe"));
    assert!(p.is_file(), "{}", p.display());
    std::fs::canonicalize(&p)
        .map(|c| {
            // canonicalize answers \\?\C:\…; the Task Scheduler wants C:\….
            PathBuf::from(c.to_string_lossy().trim_start_matches(r"\\?\").to_string())
        })
        .unwrap_or(p)
}

/// PowerShell, through the same -EncodedCommand the product uses.
fn ps(script: &str) -> String {
    let spec = scheduler::powershell(script);
    let out = std::process::Command::new(&spec.program)
        .args(&spec.args)
        .output()
        .expect("powershell starts");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "powershell failed: {script}\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

fn user_var(name: &str) -> String {
    ps(&format!(
        "[Environment]::GetEnvironmentVariable({}, 'User')",
        scheduler::ps_quote(name)
    ))
    .trim()
    .to_string()
}

/// Read back independently of the product's own query/parse code.
#[derive(Debug, serde::Deserialize)]
struct Job {
    name: String,
    execute: String,
    args: String,
    at: Vec<String>,
    days: Vec<i64>,
}

fn jobs() -> Vec<Job> {
    let out = ps(
        "$j = @(Get-ScheduledTask | Where-Object { $_.TaskName -like 'Strategy Desk *' -or \
         @('Trading Macro EU','Trading Macro US','Trading Review') -contains $_.TaskName } | \
         ForEach-Object { [pscustomobject]@{ name = $_.TaskName; \
         execute = [string]$_.Actions[0].Execute; args = [string]$_.Actions[0].Arguments; \
         at = @($_.Triggers | ForEach-Object { ([datetime]$_.StartBoundary).ToString('HH:mm') }); \
         days = @($_.Triggers | ForEach-Object { [int]$_.DaysOfWeek }) } }); \
         ConvertTo-Json -InputObject $j -Depth 4 -Compress",
    );
    let t = out.trim();
    if t.is_empty() {
        return Vec::new();
    }
    serde_json::from_str(t).unwrap_or_else(|e| panic!("{e}: {t}"))
}

fn names(j: &[Job]) -> BTreeSet<String> {
    j.iter().map(|j| j.name.clone()).collect()
}

fn fake_job(name: &str) {
    ps(&format!(
        "$a = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument '/c exit 7'; \
         $t = New-ScheduledTaskTrigger -Daily -At '03:00'; \
         Register-ScheduledTask -TaskName {} -Action $a -Trigger $t -Force | Out-Null",
        scheduler::ps_quote(name)
    ));
}

fn kyiv_today() -> chrono::NaiveDate {
    chrono::Utc::now()
        .with_timezone(&chrono_tz::Europe::Kyiv)
        .date_naive()
}

/// A scheduler task through plan + start, the way the app runs it.
fn run_task(id: TaskId, exe: Option<&Path>, data: &Path, runtime: &RuntimePaths) -> (bool, String) {
    let settings = Settings::default();
    let ctx = PlanCtx {
        settings: &settings,
        vault: None,
        runtime,
        claude: None,
        tv_session: None,
        exe,
        data_dir: data,
        platform: Platform::Windows,
        has_template: false,
    };
    let plan = tasks::plan(id, &ctx).unwrap_or_else(|k| panic!("{id:?} refused: {k}"));
    eprintln!("--- {id:?}: {}", plan.shown());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    let fwd: tasks::Forward = {
        let lines = Arc::clone(&lines);
        let tx = Mutex::new(tx);
        Arc::new(move |e| match e {
            TaskEvent::Line(_, l) => {
                eprintln!("  | {l}");
                lines.lock().unwrap().push(l)
            }
            TaskEvent::End {
                ok, key, detail, ..
            } => {
                let _ = tx.lock().unwrap().send((ok, format!("{key} {detail}")));
            }
        })
    };
    let _running = rt.block_on(async {
        tasks::start(id, plan, Vec::new(), desk_app::fetch::default_http(), fwd)
    });
    let (ok, why) = rx
        .recv_timeout(tasks::timeout(id) + Duration::from_secs(60))
        .expect("the task ends");
    let out = lines.lock().unwrap().join("\n");
    assert!(ok, "{id:?} failed: {why}\n{out}");
    (ok, out)
}

#[test]
#[ignore = "fresh Windows VM only (rust-e2e-windows.yml)"]
fn keyring_round_trip_in_the_credential_manager() {
    gate();
    let store = KeyringStore::new();
    assert_eq!(
        store.get(secrets::TV_SESSION).unwrap(),
        None,
        "a fresh user has no sessionid"
    );
    assert!(
        secrets::set_tv_session(&store, "test-session-not-real").is_err(),
        "a value of the wrong shape is refused before it reaches the store"
    );
    secrets::set_tv_session(&store, SESSION).unwrap();
    // Another instance (another process would see the same): it is the OS store.
    assert_eq!(
        secrets::tv_session(&KeyringStore::new()).as_deref(),
        Some(SESSION)
    );
    let listed = ps("cmdkey /list | Out-String");
    assert!(
        listed.contains("strategy-desk"),
        "visible in the Credential Manager:\n{listed}"
    );
    assert!(!format!("{store:?}").contains(SESSION));
    store.delete(secrets::TV_SESSION).unwrap();
    store.delete(secrets::TV_SESSION).unwrap();
    assert!(!secrets::has_tv_session(&KeyringStore::new()));
    assert!(!ps("cmdkey /list | Out-String").contains("strategy-desk"));
    println!("PASS keyring: set / get from a second instance / visible in cmdkey / clear");
}

#[test]
#[ignore = "fresh Windows VM only (rust-e2e-windows.yml)"]
fn scheduler_1_register_replaces_the_old_and_stale_jobs() {
    gate();
    let exe = exe();
    for n in LEGACY.iter().chain(STALE.iter()) {
        fake_job(n);
    }
    ps(&format!(
        "[Environment]::SetEnvironmentVariable('TV_SESSIONID', '{SESSION}', 'User')"
    ));
    let before = names(&jobs());
    assert_eq!(before.len(), 5, "{before:?}");

    let data = tempfile::tempdir().unwrap();
    let rt = RuntimePaths::under(&data.path().join("py"), None, None);
    let (_, out) = run_task(TaskId::SchedulerRegister, Some(&exe), data.path(), &rt);
    assert!(out.contains("registered"), "{out}");

    let planned = triggers(kyiv_today(), &Settings::default());
    let want: BTreeSet<String> = planned.iter().map(task_name).collect();
    // The TZ rule as names: EU 09:30, US 16:00 and the mismatch-week 15:00, review 20:00.
    assert!(want.contains("Strategy Desk EU 0930") && want.contains("Strategy Desk Review 2000"));
    assert!(want.contains("Strategy Desk US 1600") || want.contains("Strategy Desk US 1500"));
    let got = jobs();
    eprintln!("{got:#?}");
    assert_eq!(names(&got), want, "exactly the planned jobs");
    for j in &got {
        let run = planned.iter().find(|r| task_name(r) == j.name).unwrap();
        assert!(
            j.execute.eq_ignore_ascii_case(&exe.to_string_lossy()),
            "{}: {} != {}",
            j.name,
            j.execute,
            exe.display()
        );
        assert_eq!(
            j.args,
            format!("run --window {}", run.window.as_str()),
            "{}",
            j.name
        );
        assert_eq!(
            j.at,
            [run.at_local.format("%H:%M").to_string()],
            "{}",
            j.name
        );
        assert_eq!(j.days, [62], "{}: Monday..Friday", j.name);
    }
    assert!(
        user_var("TV_SESSIONID").is_empty(),
        "the old HKCU cookie is gone"
    );
    println!(
        "PASS scheduler-register: {} jobs {:?}, legacy {LEGACY:?} and stale {STALE:?} replaced, HKCU TV_SESSIONID cleared",
        want.len(),
        want
    );
}

#[test]
#[ignore = "fresh Windows VM only (rust-e2e-windows.yml)"]
fn scheduler_2_a_started_job_runs_the_exe_and_it_logs() {
    gate();
    let s = Settings::default();
    let now = chrono::Utc::now();
    let busy = [
        due_window(now, &s),
        due_window(now + chrono::Duration::minutes(3), &s),
    ];
    let got = jobs();
    let (job, window) = got
        .iter()
        .find_map(|j| {
            WindowId::ALL
                .into_iter()
                .find(|w| {
                    j.args == format!("run --window {}", w.as_str()) && !busy.contains(&Some(*w))
                })
                .map(|w| (j.name.clone(), w))
        })
        .expect("a registered job of a window that is not due now (run scheduler_1 first)");
    let logs = desk_app::paths::logs_dir(&desk_app::paths::default_data_dir().unwrap());
    let log_of = || -> Option<PathBuf> {
        std::fs::read_dir(&logs)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("run-") && n.ends_with(&format!("-{}.log", window.as_str()))
                })
            })
    };
    assert!(log_of().is_none(), "a fresh user has no run log yet");
    ps(&format!(
        "Start-ScheduledTask -TaskName {}",
        scheduler::ps_quote(&job)
    ));
    let t0 = Instant::now();
    let mut result = String::new();
    while t0.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_secs(2));
        result = ps(&format!(
            "$i = Get-ScheduledTaskInfo -TaskName {}; '' + $i.LastTaskResult + '|' + (Get-ScheduledTask -TaskName {}).State",
            scheduler::ps_quote(&job),
            scheduler::ps_quote(&job)
        ))
        .trim()
        .to_string();
        // 267009 = running, 267011 = has not run yet.
        if log_of().is_some() && !result.starts_with("267009") && !result.starts_with("267011") {
            break;
        }
    }
    let log = log_of().unwrap_or_else(|| {
        panic!(
            "no run log in {} after Start-ScheduledTask {job:?}: LastTaskResult|State = {result}",
            logs.display()
        )
    });
    let text = std::fs::read_to_string(&log).unwrap();
    println!("{}:\n{text}", log.display());
    assert!(
        text.contains(&format!("run --window {}", window.as_str())),
        "{text}"
    );
    assert!(
        text.contains("not this window's minute: nothing to do"),
        "the scheduler started the exe outside the window's minute: {text}"
    );
    assert!(
        result.starts_with("0|"),
        "exit code 0, LastTaskResult|State = {result}"
    );
    println!(
        "PASS scheduler-start: Task Scheduler -> {job} -> strategy-desk.exe -> {} (exit 0)",
        log.display()
    );
}

#[test]
#[ignore = "fresh Windows VM only (rust-e2e-windows.yml)"]
fn scheduler_3_unregister_leaves_nothing() {
    gate();
    fake_job(LEGACY[1]);
    for v in ["MACRO_VAULT", "TV_SESSIONID"] {
        ps(&format!(
            "[Environment]::SetEnvironmentVariable('{v}', 'C:\\demo', 'User')"
        ));
    }
    assert!(!jobs().is_empty());
    let data = tempfile::tempdir().unwrap();
    let rt = RuntimePaths::under(&data.path().join("py"), None, None);
    let (_, out) = run_task(TaskId::SchedulerUnregister, None, data.path(), &rt);
    assert!(out.contains("unregistered"), "{out}");
    let left = jobs();
    assert!(left.is_empty(), "{left:#?}");
    for v in scheduler::OLD_USER_VARS {
        assert!(user_var(v).is_empty(), "{v} cleared");
    }
    println!("PASS scheduler-unregister: no Strategy Desk / Trading Macro job left, old user variables cleared");
}

#[test]
#[ignore = "fresh Windows VM only, minutes and ~600 MB (rust-e2e-windows.yml)"]
fn provision_runtime_builds_the_venv_from_the_payload() {
    gate();
    let stage = PathBuf::from(
        std::env::var("DESK_E2E_STAGE").expect("DESK_E2E_STAGE = folder with tvmcp/, no uv"),
    );
    let data = PathBuf::from(
        std::env::var("DESK_E2E_PY_DATA").expect("DESK_E2E_PY_DATA = a short data dir"),
    );
    let rt = runtime::resolve(&desk_app::paths::runtime_root(&data), Some(&stage), "");
    assert_eq!(rt.mode(), runtime::Mode::Bundled, "{rt:?}");
    let pin = rt
        .uv_download
        .expect("the installer ships no uv: the task downloads the pinned one");
    let uv = rt.uv_bin.clone().unwrap();
    assert!(!uv.exists(), "a fresh user has no uv yet: {}", uv.display());
    let before = runtime::fact(&rt, Platform::Windows);
    assert!(before.payload_ok && !before.provisioned, "{before:?}");
    let t0 = Instant::now();
    run_task(TaskId::ProvisionRuntime, None, &data, &rt);
    assert!(uv.is_file(), "the pinned uv {} was downloaded", pin.version);
    // After::WriteMarker is the app's part of a clean finish.
    runtime::write_marker(&rt, &rt.uv_bin.clone().unwrap().to_string_lossy(), 0).unwrap();
    let after = runtime::fact(&rt, Platform::Windows);
    assert!(after.provisioned, "{after:?}");
    let python = runtime::tools_python(&rt, "", Platform::Windows).unwrap();
    let version = std::process::Command::new(&python)
        .args(["-c", "import sys; print('%d.%d' % sys.version_info[:2])"])
        .output()
        .unwrap();
    let version = String::from_utf8_lossy(&version.stdout).trim().to_string();
    assert_eq!(
        version,
        runtime::PROVISION_PYTHON,
        "the pinned interpreter, not uv's newest"
    );
    let out = std::process::Command::new(&python)
        .args(["-c", TOOLS_IMPORT_CODE])
        .envs(runtime::runtime_env(&rt))
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("tvmcp ok"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    println!(
        "PASS provision-runtime: pinned uv {} downloaded, uv sync --frozen, Python {version}, in {:.0} s, {} -> {}",
        pin.version,
        t0.elapsed().as_secs_f64(),
        python.display(),
        said.trim()
    );
}
