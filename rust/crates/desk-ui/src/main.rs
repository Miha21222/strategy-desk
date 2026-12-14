//! strategy-desk.exe entry point. `strategy-desk run --window eu|us|review` is the
//! headless path the Task Scheduler uses; no arguments opens the window.
//!
//! A release build on Windows is a GUI-subsystem program: no console window
//! flashes up behind the desk or behind a scheduled run. Its CLI paths
//! (any argument, or a perf env switch) attach to the parent's console
//! first, so `--help`, errors and bench lines still reach a terminal; output
//! redirected into pipes (the bench harness, the QA e2e) is inherited and
//! left alone.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::time::Instant;

use desk_ui::cli::{self, Cli, USAGE};

/// Attach to the parent's console when a standard handle has nowhere to go
/// (a GUI-subsystem exe started from a terminal). Handles that are already
/// pipes or files stay as they are.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    // SAFETY: two handle queries and one attach; no pointers are passed.
    unsafe {
        let missing = |id| {
            let h = GetStdHandle(id);
            h.is_null() || h == INVALID_HANDLE_VALUE
        };
        if missing(STD_OUTPUT_HANDLE) || missing(STD_ERROR_HANDLE) {
            // No parent console (started from Explorer): nothing to attach, fine.
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Elsewhere the console is always there.
#[cfg(not(windows))]
fn attach_console() {}

/// The paths that talk to a terminal: any argument, or a perf switch that
/// prints (`DESK_STARTUP_TRACE`, `DESK_FRAME_STATS`).
fn wants_console() -> bool {
    std::env::args_os().len() > 1
        || ["DESK_STARTUP_TRACE", "DESK_FRAME_STATS"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| v == "1"))
}

fn main() -> ExitCode {
    // First thing: the clock `--bench-first-frame` measures from.
    let started = Instant::now();
    // Reading the arguments prints nothing; the window's journal must open
    // before anything else is said (CONTRACTS «Журнал работы»: events before
    // `init` never reach the file). The headless run opens its own below.
    let cli = cli::parse(std::env::args_os().skip(1));
    let mut app_journal = if matches!(cli, Ok(Cli::Window(_))) {
        desk_app::paths::data_dir(None).map(|d| {
            desk_app::journal::init(
                desk_app::journal::SessionKind::App,
                &d,
                desk_app::journal::JournalLevel::Detailed,
            )
        })
    } else {
        None
    };
    // Before anything can print.
    if wants_console() {
        attach_console();
    }
    desk_ui::perf::trace::init(started);
    desk_ui::perf::trace::mark("main");

    match cli {
        Ok(Cli::Window(opts)) => {
            // A Windows shutdown ends the process without returning here: the
            // session watch ends the journal itself ("os shutdown").
            desk_ui::journal::watch_os_session();
            let r = desk_ui::app::run(started, opts);
            if let Some(j) = app_journal.as_mut() {
                match &r {
                    Ok(()) => j.end(desk_ui::journal::end_reason().as_str()),
                    Err(e) => {
                        let error = format!("{e:#}");
                        tracing::error!(target: "desk_ui::session", error, "session: the window failed");
                        j.end("window failed");
                    }
                }
            }
            match r {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("strategy-desk: {e:#}");
                    ExitCode::FAILURE
                }
            }
        }
        Ok(Cli::Run { window, date }) => {
            // Both seams are for the binary-level tests (CONTRACTS «Тестовые
            // швы»); a scheduled run sets neither and gets the platform data
            // dir and the Credential Manager.
            let data_dir = desk_app::paths::data_dir_from_env();
            // ---- session journal of the headless run (desk-app owns this
            // block; CONTRACTS «Журнал работы»). Detailed until the run has
            // read the settings (`run` then applies `journal_detailed`).
            let mut journal = desk_app::paths::data_dir(data_dir.as_deref()).map(|d| {
                desk_app::journal::init(
                    desk_app::journal::SessionKind::Run(window),
                    &d,
                    desk_app::journal::JournalLevel::Detailed,
                )
            });
            desk_ui::perf::trace::mark("journal");
            // ---- end of the journal block
            let secrets = desk_app::secrets::store_for_run(data_dir.as_deref());
            let code = desk_app::run::run(desk_app::run::RunArgs {
                window,
                date,
                now: chrono::Utc::now(),
                data_dir,
                secrets: secrets.as_ref(),
                claude: Default::default(),
            });
            if let Some(j) = journal.as_mut() {
                j.end(&format!("exit {code}"));
            }
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        Ok(Cli::Plan { mode, date }) => {
            let data_dir = desk_app::paths::data_dir_from_env();
            let mut journal = desk_app::paths::data_dir(data_dir.as_deref()).map(|d| {
                desk_app::journal::init(
                    desk_app::journal::SessionKind::Plan,
                    &d,
                    desk_app::journal::JournalLevel::Detailed,
                )
            });
            let secrets = desk_app::secrets::store_for_run(data_dir.as_deref());
            let code = desk_app::plan_run::run_plan(desk_app::plan_run::PlanArgs {
                mode,
                date,
                now: chrono::Utc::now(),
                data_dir,
                secrets: secrets.as_ref(),
                claude: Default::default(),
                skill_src: None,
                skill_dst: None,
            });
            if let Some(j) = journal.as_mut() {
                j.end(&format!("exit {code}"));
            }
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        Ok(Cli::Alerts { region, date }) => {
            let code = desk_app::alerts_run::run_alerts(desk_app::alerts_run::AlertsArgs {
                region,
                date,
                now: chrono::Utc::now(),
                data_dir: desk_app::paths::data_dir_from_env(),
                python: None,
                skill_src: None,
                skill_dst: None,
            });
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        Ok(Cli::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("strategy-desk: {msg}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
