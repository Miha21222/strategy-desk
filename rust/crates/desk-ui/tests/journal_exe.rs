//! The session journal of the headless run, AS THE TASK SCHEDULER STARTS IT:
//! the built `strategy-desk run --window …` in a throwaway data dir
//! (`DESK_DATA_DIR`), secrets from `<data>/test-secrets.json`
//! (`DESK_TEST_SECRETS=file`), `fake-claude` from desk-bench as Claude.
//!
//! Asserts the contract of CONTRACTS «Журнал работы»: one
//! `<data>/logs/run-<w>-<stamp>-<pid>.jsonl` per process, `session_start`
//! first and `session_end` last, every line one JSON object with
//! ts/lvl/target/msg, and the fake sessionid nowhere in the file.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chrono::Utc;
use desk_core::settings::Settings;
use serde_json::Value;

/// Obviously fake, of the shape `set_tv_session` accepts, and long enough
/// for the redactor's registry.
const SESSION: &str = "journalfakesession00000000000000";
const DATE: &str = "2026-11-26";

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_strategy-desk"))
}

fn fake_claude() -> PathBuf {
    let p = exe().with_file_name(format!("fake-claude{}", std::env::consts::EXE_SUFFIX));
    assert!(
        p.is_file(),
        "{} is missing: run `cargo test --workspace`",
        p.display()
    );
    p
}

struct Rig(PathBuf);

impl Rig {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "sd-journal-exe-{}-{tag}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        std::fs::create_dir_all(p.join("data")).unwrap();
        std::fs::create_dir_all(p.join("vault")).unwrap();
        let s = Settings {
            vault: Some(p.join("vault").to_string_lossy().into_owned()),
            ..Settings::default()
        };
        std::fs::write(
            p.join("data").join("settings.json"),
            serde_json::to_vec_pretty(&s).unwrap(),
        )
        .unwrap();
        std::fs::write(
            p.join("data").join("test-secrets.json"),
            serde_json::json!({ "tv_session": SESSION }).to_string(),
        )
        .unwrap();
        Rig(p)
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    fn cmd(&self, args: &[&str], claude: &Path) -> Command {
        let mut c = Command::new(exe());
        c.args(args)
            .current_dir(&self.0)
            .env("DESK_DATA_DIR", self.data())
            .env("DESK_TEST_SECRETS", "file")
            .env("DESK_CLAUDE_BIN", claude)
            .env("FAKE_CLAUDE_EVENTS", "120")
            .env("FAKE_CLAUDE_TOOL_EVERY", "3")
            .env_remove("DESK_VAULT")
            .env_remove("DESK_NOW")
            .env_remove("TV_SESSIONID");
        c
    }
    /// The journal files of `prefix`, oldest first.
    fn journals(&self, prefix: &str) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.data().join("logs"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(desk_app::journal::parse_name)
                    .is_some_and(|n| n.prefix == prefix)
            })
            .collect();
        v.sort();
        v
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(c: &mut Command) -> Output {
    let out = c.output().expect("strategy-desk starts");
    eprintln!(
        "exit {:?}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn lines(p: &Path) -> (String, Vec<Value>) {
    let text = std::fs::read_to_string(p).unwrap();
    let v = text
        .lines()
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("not one JSON object ({e}): {l}"))
        })
        .collect();
    (text, v)
}

fn msgs(v: &[Value]) -> Vec<&str> {
    v.iter().map(|l| l["msg"].as_str().unwrap_or("")).collect()
}

#[test]
fn a_headless_run_writes_one_session_file_from_start_to_end_without_the_secret() {
    let r = Rig::new("ok");
    let out = run(&mut r.cmd(&["run", "--window", "eu", "--date", DATE], &fake_claude()));
    assert_eq!(out.status.code(), Some(0));
    let files = r.journals("run-eu");
    assert_eq!(files.len(), 1, "{files:?}");
    let (text, v) = lines(&files[0]);
    if std::env::var_os("JOURNAL_SAMPLE").is_some() {
        println!("{text}");
    }
    assert!(
        !text.contains(SESSION),
        "the sessionid reached the journal:\n{text}"
    );
    let m = msgs(&v);
    assert_eq!(m.first(), Some(&"session_start"), "{m:?}");
    assert_eq!(m.last(), Some(&"session_end"), "{m:?}");
    for want in [
        "run: start",
        "run: settings loaded",
        "run: secrets",
        "run: lock taken",
        "run: spawning claude",
        "run: claude started",
        "run: usage",
        "run: finished",
    ] {
        assert!(m.contains(&want), "{want} missing in {m:?}");
    }
    for l in &v {
        for k in ["ts", "lvl", "target", "msg"] {
            assert!(l[k].is_string(), "{k} in {l}");
        }
    }
    let start = &v[0];
    assert_eq!(start["kind"], "run-eu");
    assert_eq!(start["pid"].as_u64(), out_pid(&files[0]));
    assert_eq!(
        start["args"],
        serde_json::json!(["run", "--window", "eu", "--date", DATE])
    );
    assert!(start["git_sha"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(start["previous_session"].is_null());
    let secrets = v.iter().find(|l| l["msg"] == "run: secrets").unwrap();
    assert_eq!(secrets["has_tv_session"], true);
    let spawn = v
        .iter()
        .find(|l| l["msg"] == "run: spawning claude")
        .unwrap();
    let keys = spawn["env_keys"].as_array().expect("a list");
    assert!(
        keys.iter().any(|k| k == "TV_SESSIONID"),
        "the key is listed: {keys:?}"
    );
    assert!(spawn["argv"].as_array().is_some_and(|a| a.len() > 4));
    let end = v.last().unwrap();
    assert_eq!(end["reason"], "exit 0");
    // The run's own log is still there, as before.
    assert!(r
        .data()
        .join("logs")
        .join(format!("run-{DATE}-eu.log"))
        .is_file());

    // A second run of the kind reads the first as cleanly ended.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let out = run(&mut r.cmd(&["run", "--window", "eu", "--date", DATE], &fake_claude()));
    assert_eq!(out.status.code(), Some(0));
    let files = r.journals("run-eu");
    assert_eq!(files.len(), 2, "{files:?}");
    let (_, v2) = lines(&files[1]);
    assert_eq!(v2[0]["previous_session"]["ended_cleanly"], true);
    assert!(!msgs(&v2).contains(&"previous_session_unclean"));
}

fn out_pid(p: &Path) -> Option<u64> {
    let name = p.file_name()?.to_str()?;
    desk_app::journal::parse_name(name).map(|n| u64::from(n.pid))
}

#[test]
fn a_failed_run_logs_its_errors_at_error_and_still_ends_the_session() {
    let r = Rig::new("novault");
    std::fs::remove_dir_all(r.0.join("vault")).unwrap();
    let out = run(&mut r.cmd(
        &["run", "--window", "review", "--date", DATE],
        &fake_claude(),
    ));
    assert_eq!(out.status.code(), Some(1));
    let (_, v) = lines(&r.journals("run-review")[0]);
    let err = v
        .iter()
        .find(|l| l["lvl"] == "ERROR")
        .expect("an error line");
    assert!(err["msg"].as_str().unwrap().contains("no vault"), "{err}");
    assert_eq!(v.last().unwrap()["msg"], "session_end");
    assert_eq!(v.last().unwrap()["reason"], "exit 1");
}

/// A Claude that prints the cookie it was given (to stderr and inside its
/// answer): the journal must still never hold it. Unix only (a shell script
/// stands in for claude).
#[cfg(unix)]
#[test]
fn a_claude_that_echoes_the_cookie_does_not_put_it_into_the_journal() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new("echo");
    let script = r.0.join("echo-claude.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\n\
         echo \"debug: TV_SESSIONID=$TV_SESSIONID cookie $TV_SESSIONID\" >&2\n\
         printf '%s\\n' \"{\\\"type\\\":\\\"assistant\\\",\\\"message\\\":{\\\"id\\\":\\\"m\\\",\\\"content\\\":[{\\\"type\\\":\\\"text\\\",\\\"text\\\":\\\"got $TV_SESSIONID\\\"}]},\\\"parent_tool_use_id\\\":null}\"\n\
         printf '%s\\n' \"{\\\"type\\\":\\\"result\\\",\\\"subtype\\\":\\\"error_during_execution\\\",\\\"is_error\\\":true,\\\"errors\\\":[\\\"bad cookie $TV_SESSIONID\\\"],\\\"session_id\\\":\\\"s\\\"}\"\n\
         exit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = run(&mut r.cmd(&["run", "--window", "us", "--date", DATE], &script));
    assert_eq!(out.status.code(), Some(1));
    let (text, v) = lines(&r.journals("run-us")[0]);
    assert!(!text.contains(SESSION), "{text}");
    let m = msgs(&v);
    assert!(m.contains(&"run: claude stderr"), "{m:?}");
    assert!(m.contains(&"run: claude reported an error"), "{m:?}");
    assert!(text.contains("TV_SESSIONID=***"), "{text}");
}
