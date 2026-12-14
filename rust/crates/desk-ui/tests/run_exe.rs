//! The headless run AS THE TASK SCHEDULER STARTS IT: the built
//! `strategy-desk` executable with `run --window …`, not `desk_app::run::run`.
//!
//! Why this file exists: the exe's `run` was once a stub while every test of
//! `desk_app::run::run()` was green. Each case spawns the real binary in a
//! throwaway data dir and asserts its exit code and its log
//! `<data>/logs/run-<D>-<w>.log`.
//!
//! Seams (docs/rust/CONTRACTS.md «Тестовые швы»): `DESK_DATA_DIR` = the data
//! dir; `DESK_TEST_SECRETS=file` = secrets from `<data>/test-secrets.json`
//! (only together with `DESK_DATA_DIR`, so never the owner's Credential
//! Manager); `DESK_CLAUDE_BIN` = desk-bench's `fake-claude`, which
//! `cargo test --workspace` builds next to `strategy-desk`
//! (desk-bench/tests/fake_claude_bin.rs).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chrono::Utc;
use desk_core::schedule::due_window;
use desk_core::settings::Settings;
use desk_core::windows::WindowId;

/// Obviously fake, and of the shape `set_tv_session` accepts.
const SESSION: &str = "testsessionnotreal0000";
const DATE: &str = "2026-11-26";

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_strategy-desk"))
}

fn fake_claude() -> PathBuf {
    let p = exe().with_file_name(format!("fake-claude{}", std::env::consts::EXE_SUFFIX));
    assert!(
        p.is_file(),
        "{} is missing: run `cargo test --workspace` (or `cargo build -p desk-bench --bin fake-claude` first)",
        p.display()
    );
    p
}

/// A temp folder removed on drop (desk-ui has no tempfile dependency).
struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "sd-run-exe-{}-{tag}-{n}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One throwaway desk: a data dir, optionally a vault and a stored sessionid.
struct Rig {
    root: Tmp,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let r = Rig {
            root: Tmp::new(tag),
        };
        std::fs::create_dir_all(r.data()).unwrap();
        r
    }
    fn data(&self) -> PathBuf {
        self.root.path().join("data")
    }
    fn vault(&self) -> PathBuf {
        self.root.path().join("vault")
    }
    fn settings(&self, with_vault: bool) {
        if with_vault {
            std::fs::create_dir_all(self.vault()).unwrap();
        }
        let s = Settings {
            vault: with_vault.then(|| self.vault().to_string_lossy().into_owned()),
            ..Settings::default()
        };
        std::fs::write(
            self.data().join("settings.json"),
            serde_json::to_vec_pretty(&s).unwrap(),
        )
        .unwrap();
    }
    fn session(&self) {
        std::fs::write(
            self.data().join("test-secrets.json"),
            serde_json::json!({ "tv_session": SESSION }).to_string(),
        )
        .unwrap();
    }
    fn log(&self, window: &str, date: &str) -> String {
        let p = self
            .data()
            .join("logs")
            .join(format!("run-{date}-{window}.log"));
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }
    /// The only log of `window`, whatever its date (runs without `--date`).
    fn only_log(&self, window: &str) -> String {
        let logs: Vec<PathBuf> = std::fs::read_dir(self.data().join("logs"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("run-") && n.ends_with(&format!("-{window}.log"))
                })
            })
            .collect();
        assert_eq!(logs.len(), 1, "{logs:?}");
        std::fs::read_to_string(&logs[0]).unwrap()
    }
    /// The exe with the seams pointed at this rig and nothing of the
    /// developer's own desk environment leaking in.
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(exe());
        c.args(args)
            .current_dir(self.root.path())
            .env("DESK_DATA_DIR", self.data())
            .env("DESK_TEST_SECRETS", "file")
            .env("FAKE_CLAUDE_EVENTS", "40")
            .env_remove("DESK_CLAUDE_BIN")
            .env_remove("DESK_VAULT")
            .env_remove("DESK_NOW")
            .env_remove("TV_SESSIONID");
        c
    }
}

fn run(c: &mut Command) -> Output {
    let out = c.output().expect("strategy-desk starts");
    eprintln!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

#[test]
fn no_vault_is_exit_1() {
    let r = Rig::new("novault");
    r.settings(false);
    let out = run(r
        .cmd(&["run", "--window", "eu", "--date", DATE])
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(1));
    let log = r.log("eu", DATE);
    assert!(log.contains("run --window eu --date 2026-11-26"), "{log}");
    assert!(log.contains("no vault"), "{log}");
}

/// The fix of 29.11: with an overridden data dir and no settings yet, the
/// run must NOT import the platform's Electron config nor fall back to
/// Documents\Strategy Desk — on the owner's PC both exist and point at his
/// real vault. Linux only, because only there `dirs` follows env variables
/// (XDG_*) that a test can point at a fake «owner».
#[cfg(target_os = "linux")]
#[test]
fn an_overridden_data_dir_never_picks_up_the_owners_config_or_documents() {
    let r = Rig::new("noimport");
    let home = r.root.path().join("home");
    let cfg = home.join(".config");
    let owner_vault = home.join("owner-vault");
    let docs = home.join("Documents");
    std::fs::create_dir_all(cfg.join("strategy-desk")).unwrap();
    std::fs::create_dir_all(&owner_vault).unwrap();
    std::fs::create_dir_all(docs.join("Strategy Desk")).unwrap();
    std::fs::write(
        cfg.join("strategy-desk").join("config.json"),
        serde_json::json!({ "vaultPath": owner_vault }).to_string(),
    )
    .unwrap();
    std::fs::write(
        cfg.join("user-dirs.dirs"),
        format!("XDG_DOCUMENTS_DIR=\"{}\"\n", docs.display()),
    )
    .unwrap();
    r.session();
    let out = run(r
        .cmd(&["run", "--window", "eu", "--date", DATE])
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &cfg)
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(1));
    let log = r.log("eu", DATE);
    assert!(log.contains("no vault"), "{log}");
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(r.data().join("settings.json")).unwrap()).unwrap();
    assert!(saved["vault"].is_null(), "{saved}");
}

#[test]
fn a_vault_without_a_sessionid_is_exit_1_and_claude_is_not_started() {
    let r = Rig::new("nosession");
    r.settings(true);
    let out = run(r
        .cmd(&["run", "--window", "us", "--date", DATE])
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(1));
    let log = r.log("us", DATE);
    assert!(
        log.contains("secrets: FileStore(TEST"),
        "the test store: {log}"
    );
    assert!(log.contains("no TradingView sessionid"), "{log}");
    assert!(!log.contains("== exit"), "claude never ran: {log}");
}

#[test]
fn a_stored_sessionid_and_the_fake_claude_is_exit_0_with_its_output_logged() {
    let r = Rig::new("ok");
    r.settings(true);
    r.session();
    let out = run(r
        .cmd(&["run", "--window", "review", "--date", DATE])
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(0));
    let log = r.log("review", DATE);
    assert!(log.contains("secrets: FileStore(TEST"), "{log}");
    assert!(
        log.contains(&format!("claude: {}", fake_claude().display())),
        "{log}"
    );
    assert!(log.contains("TV_SESSIONID"), "the key is listed: {log}");
    assert!(!log.contains(SESSION), "the value never is: {log}");
    // The fake's own stream made it through the translator into the log:
    // its text between the launch line and its result's cost.
    let body = log
        .split_once("TV_SESSIONID")
        .and_then(|(_, rest)| rest.split_once("[cost] "))
        .map(|(text, _)| text.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    assert!(body >= 3, "the fake's text is logged ({body} lines): {log}");
    // `ExitStatus` prints «exit status: 0» on Unix, «exit code: 0» on Windows.
    let last = log.trim_end().lines().last().unwrap_or_default();
    assert!(
        last.starts_with("== exit ") && last.ends_with(": 0"),
        "{log}"
    );
    assert!(
        !r.data().join("logs").join("run.lock").exists(),
        "the lock is released"
    );
}

#[test]
fn claude_dying_mid_answer_is_exit_1() {
    let r = Rig::new("die");
    r.settings(true);
    r.session();
    let out = run(r
        .cmd(&["run", "--window", "eu", "--date", DATE])
        .env("DESK_CLAUDE_BIN", fake_claude())
        .env("FAKE_CLAUDE_DIE_AFTER", "6"));
    assert_eq!(out.status.code(), Some(1));
    let log = r.log("eu", DATE);
    assert!(log.contains("== exit"), "{log}");
    assert!(log.contains("dying after"), "the fake's stderr: {log}");
}

#[test]
fn not_this_windows_minute_without_date_is_exit_0_and_nothing_runs() {
    let r = Rig::new("notdue");
    r.settings(true);
    r.session();
    // A window that is not due now nor in two minutes (the run reads the clock itself).
    let s = Settings::default();
    let now = Utc::now();
    let busy = [
        due_window(now, &s),
        due_window(now + chrono::Duration::minutes(2), &s),
    ];
    let w = WindowId::ALL
        .into_iter()
        .find(|w| !busy.contains(&Some(*w)))
        .unwrap();
    let out = run(r
        .cmd(&["run", "--window", w.as_str()])
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(0));
    let log = r.only_log(w.as_str());
    assert!(
        log.contains("not this window's minute: nothing to do"),
        "{log}"
    );
    assert!(!log.contains("claude:"), "claude never ran: {log}");
}

#[test]
fn another_run_in_progress_is_exit_0_without_work() {
    let r = Rig::new("lock");
    r.settings(true);
    r.session();
    std::fs::create_dir_all(r.data().join("logs")).unwrap();
    std::fs::write(
        r.data().join("logs").join("run.lock"),
        // A live process's lock (this test's): a dead pid's would be taken over.
        format!("{} {}", std::process::id(), Utc::now().timestamp()),
    )
    .unwrap();
    let out = run(r
        .cmd(&["run", "--window", "eu", "--date", DATE])
        .env("DESK_CLAUDE_BIN", fake_claude()));
    assert_eq!(out.status.code(), Some(0));
    assert!(r
        .log("eu", DATE)
        .contains("another run is in progress: nothing to do"));
}

#[test]
fn bad_arguments_are_exit_2_with_the_usage_and_touch_nothing() {
    let r = Rig::new("args");
    for args in [
        &["run"][..],
        &["run", "--window"],
        &["run", "--window", "asia"],
        &["run", "--window", "eu", "--date", "2026-13-01"],
        &["run", "--window", "eu", "--extra"],
        &["--no-such-flag"],
    ] {
        let out = run(&mut r.cmd(args));
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("usage: strategy-desk") && err.contains("run --window eu|us|review"),
            "{args:?}: {err}"
        );
    }
    assert_eq!(
        std::fs::read_dir(r.data()).unwrap().count(),
        0,
        "no settings, no logs"
    );
    let help = run(&mut r.cmd(&["run", "--help"]));
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("usage: strategy-desk"));
}
