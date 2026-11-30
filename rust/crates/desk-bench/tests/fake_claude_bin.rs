//! The `fake-claude` binary itself, as other tests spawn it.
//!
//! Besides checking the fake, this file is why `cargo test --workspace`
//! builds the plain `fake-claude` binary at all: cargo builds a package's
//! bin targets only for its integration tests. `desk-ui/tests/run_exe.rs`
//! finds it next to `strategy-desk` and hands it over as `DESK_CLAUDE_BIN`.

use std::process::Command;

fn fake() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fake-claude"))
}

#[test]
fn answers_version_and_auth_like_a_logged_in_cli() {
    let v = fake().arg("--version").output().unwrap();
    assert!(v.status.success());
    assert!(String::from_utf8_lossy(&v.stdout).contains("fake-claude"));
    let a = fake().args(["auth", "status"]).output().unwrap();
    assert!(String::from_utf8_lossy(&a.stdout).contains("\"loggedIn\":true"));
}

#[test]
fn a_print_mode_turn_ends_in_a_successful_result() {
    // What `strategy-desk run` passes: `-p <prompt>` plus claude's flags.
    let out = fake()
        .args([
            "-p",
            "/macro-review eu 2026-11-26",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .env("FAKE_CLAUDE_EVENTS", "30")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    let last: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["type"], "result");
    assert_eq!(last["is_error"], false);
}

#[test]
fn die_after_cuts_the_stream_and_exits_3() {
    let out = fake()
        .args(["-p", "x"])
        .env("FAKE_CLAUDE_EVENTS", "30")
        .env("FAKE_CLAUDE_DIE_AFTER", "5")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}
