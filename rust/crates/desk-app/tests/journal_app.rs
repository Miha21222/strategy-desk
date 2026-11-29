//! The session journal of the window app's background half: the global
//! journal (this test binary is its own process, so `init` may install it),
//! an `AppHandle` on a temp data dir and vault, a fake cookie through
//! `SetTvSession`, a settings save, a chat turn against a fake `claude`
//! (this binary re-run, as in chat_fake_claude.rs) that prints the cookie on
//! stderr. The file must hold the commands, the turn and the lines of the
//! contract — and neither the cookie nor a word of the chat.

use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use desk_app::chat::ClaudeLaunch;
use desk_app::journal::{self, JournalLevel, SessionKind};
use desk_app::secrets::MemoryStore;
use desk_app::{AppConfig, AppHandle, ChatCommand, ChatKind, Command, Snapshot};
use desk_bench::stream::{init_line, turn, StreamSpec};
use serde_json::Value;

const FAKE: &str = "DESK_TEST_JOURNAL_FAKE_CLAUDE";
const ENV_OUT: &str = "DESK_TEST_JOURNAL_ENV_OUT";
/// Of the shape `set_tv_session` accepts; fake.
const COOKIE: &str = "j0urnalc00kie0000000000000000000";
const USER_TEXT: &str = "USER-TEXT-MARKER что там с DAX";

#[test]
fn fake_claude_entry() {
    if std::env::var_os(FAKE).is_none() {
        return;
    }
    // What this process was given, for the test (a temp file, not a log).
    if let Ok(out) = std::env::var(ENV_OUT) {
        let keys: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
        let path = std::env::var("PATH").unwrap_or_default();
        let rec = serde_json::json!({
            "keys": keys,
            "tv_sessionid": std::env::var("TV_SESSIONID").ok(),
            "macro_python": std::env::var("MACRO_PYTHON").ok(),
            "path_head": std::env::split_paths(&path).next(),
        });
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out)
        {
            let _ = writeln!(f, "{rec}");
        }
    }
    // A careless CLI: the cookie it was given, on stderr.
    let cookie = std::env::var("TV_SESSIONID").unwrap_or_default();
    eprintln!("debug env TV_SESSIONID={cookie}");
    eprintln!("raw {cookie} end");
    let spec = StreamSpec {
        events: 120,
        seed: 7,
        tool_every: 3,
    };
    let mut out = std::io::stdout().lock();
    let mut n = 0;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if !line.contains(r#""type":"user""#) {
            continue;
        }
        if n == 0 {
            let _ = writeln!(out, "{}", init_line(7, "."));
        }
        for l in turn(&spec, n, "2026-11-26") {
            let _ = writeln!(out, "{l}");
        }
        let _ = out.flush();
        n += 1;
    }
    std::process::exit(0);
}

fn wait(app: &AppHandle, what: &str, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let t = Instant::now();
    loop {
        let s = app.snapshot();
        if f(&s) {
            return s;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_app_journal_has_the_commands_and_the_turn_and_nothing_secret() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("indices-kb").join("state")).unwrap();
    let mut guard = journal::init(SessionKind::App, data.path(), JournalLevel::Detailed);
    assert_eq!(journal::current_file().as_deref(), Some(guard.file()));

    let mut launch = ClaudeLaunch {
        program: Some(std::env::current_exe().unwrap()),
        program_args: ["--exact", "fake_claude_entry", "--nocapture", "-q", "--"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        stop_grace: Some(Duration::from_millis(300)),
        ..ClaudeLaunch::default()
    };
    launch.env.insert(FAKE.into(), "1".into());
    let env_out = data.path().join("fake-env.jsonl");
    launch
        .env
        .insert(ENV_OUT.into(), env_out.display().to_string());
    // A tvmcp checkout with its venv python: MACRO_PYTHON and PATH must follow.
    let tvmcp = tempfile::tempdir().unwrap();
    let py = if cfg!(windows) {
        tvmcp
            .path()
            .join(".venv")
            .join("Scripts")
            .join("python.exe")
    } else {
        tvmcp.path().join(".venv").join("bin").join("python")
    };
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, b"").unwrap();
    let app = AppHandle::start(AppConfig {
        vault: Some(vault.path().to_path_buf()),
        data_dir: Some(data.path().to_path_buf()),
        claude: launch,
        secrets: Some(Arc::new(MemoryStore::default())),
        ..AppConfig::default()
    })
    .unwrap();
    app.send(Command::SetTvSession(COOKIE.into()));
    wait(&app, "the cookie stored", |s| s.has_tv_session);
    let mut next = (*app.snapshot().settings).clone();
    next.theme = desk_core::settings::Theme::Dark;
    next.tvmcp_path = tvmcp.path().to_string_lossy().into_owned();
    app.send(Command::SaveSettings(Box::new(next)));
    app.send(Command::OpenDay(
        chrono::NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(),
    ));
    app.send(Command::Chat(ChatCommand::New {
        kind: ChatKind::Ask,
    }));
    let s = wait(&app, "a chat", |s| s.chats.open.is_some());
    let id = s.chats.open.clone().unwrap();
    app.send(Command::Chat(ChatCommand::Send {
        chat_id: id.clone(),
        text: USER_TEXT.into(),
    }));
    wait(&app, "the turn", |s| {
        s.chats
            .list
            .iter()
            .any(|m| m.id == id && !m.busy && m.session_id.is_some())
    });
    // The day's review chat: the same contract.
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
    app.send(Command::Chat(ChatCommand::SendMacro {
        date,
        text: USER_TEXT.into(),
    }));
    wait(&app, "the review chat's turn", |s| {
        s.chats.list.iter().any(|m| {
            m.kind == ChatKind::Macro && m.date == Some(date) && !m.busy && m.session_id.is_some()
        })
    });
    drop(app);
    guard.end("test: window closed");

    // Both processes got the whole vault contract, the cookie in the env.
    let recs: Vec<Value> = std::fs::read_to_string(&env_out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(recs.len(), 2, "one ask chat, one review chat: {recs:?}");
    for r in &recs {
        let keys: Vec<&str> = r["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.as_str().unwrap())
            .collect();
        for k in [
            "TV_SESSIONID",
            "MACRO_VAULT",
            "MACRO_PYTHON",
            "MACRO_CLAUDE",
            "TV_CDP_URL",
            "PYTHONIOENCODING",
            "DISABLE_AUTOUPDATER",
        ] {
            assert!(keys.contains(&k), "{k} missing: {keys:?}");
        }
        assert_eq!(r["tv_sessionid"], COOKIE);
        assert_eq!(r["macro_python"], py.to_string_lossy().as_ref());
        assert_eq!(
            r["path_head"],
            py.parent().unwrap().to_string_lossy().as_ref(),
            "the venv's Scripts first on PATH"
        );
    }

    let text = std::fs::read_to_string(guard.file()).unwrap();
    assert!(!text.contains(COOKIE), "the cookie reached the journal");
    assert!(
        !text.contains("USER-TEXT-MARKER"),
        "chat text reached the journal"
    );
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect();
    let msgs: Vec<&str> = lines.iter().map(|l| l["msg"].as_str().unwrap()).collect();
    assert_eq!(msgs.first(), Some(&"session_start"));
    assert_eq!(msgs.last(), Some(&"session_end"));
    for want in [
        "app: background loop ready",
        "settings: loaded",
        "settings: saved",
        "day: loaded",
        "chat: spawning claude",
        "session env: built",
        "chat: turn_start",
        "chat: claude session",
        "chat: turn_end",
        "claude: stderr",
        "app: background loop stopped",
    ] {
        assert!(msgs.contains(&want), "{want} missing: {msgs:?}");
    }
    let cmds: Vec<&str> = lines
        .iter()
        .filter(|l| l["msg"] == "command")
        .map(|l| l["cmd"].as_str().unwrap())
        .collect();
    for c in [
        "SetTvSession",
        "SaveSettings",
        "OpenDay",
        "Chat.New",
        "Chat.Send",
    ] {
        assert!(cmds.contains(&c), "{c} missing: {cmds:?}");
    }
    let saved = lines.iter().find(|l| {
        l["msg"] == "settings: saved" && l["changed"] == serde_json::json!(["theme", "tvmcp_path"])
    });
    assert!(saved.is_some(), "the changed key is named");
    let send = lines
        .iter()
        .find(|l| l["msg"] == "command" && l["cmd"] == "Chat.Send")
        .unwrap();
    let want = format!("text_len={}", USER_TEXT.chars().count());
    assert!(send["args"].as_str().unwrap().contains(&want), "{send}");
    let end = lines.iter().find(|l| l["msg"] == "chat: turn_end").unwrap();
    assert!(end["input_tokens"].as_u64().is_some_and(|n| n > 0), "{end}");
    assert!(end["tool_calls"].as_u64().is_some_and(|n| n > 0), "{end}");
    assert!(
        end["tools"].as_array().is_some_and(|t| !t.is_empty()),
        "{end}"
    );
    assert!(
        text.contains("TV_SESSIONID=***"),
        "the stderr line is there, masked:\n{text}"
    );
    assert!(text.contains("raw *** end"), "the bare value is masked too");
    assert_eq!(lines.last().unwrap()["reason"], "test: window closed");
}
