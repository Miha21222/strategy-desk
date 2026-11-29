//! The `vault_create` task as the wizard runs it — `tasks::plan` +
//! `tasks::start` — over the synthetic template in
//! `rust/fixtures/vault-template` (never the owner's vault), into a folder
//! with Cyrillic, a space and an apostrophe in its name.
//!
//! Runs in the normal CI on Linux and Windows, and as the «vault-create» step
//! of `.github/workflows/rust-e2e-windows.yml` on a fresh VM.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_app::macro_env::Platform;
use desk_app::runtime::RuntimePaths;
use desk_app::tasks::{self, PlanCtx, TaskEvent, TaskId};
use desk_app::vault_template::{Entry, VAULT_MARKERS};
use desk_core::settings::Settings;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/vault-template")
}

/// The fixture as template entries (bytes leaked: a test process), plus the
/// empty folders the real template carries.
fn template() -> Vec<Entry<'static>> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<Entry<'static>>) {
        let mut items: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if e.file_type().unwrap().is_dir() {
                out.push(Entry {
                    rel: r.clone(),
                    bytes: None,
                });
                walk(&e.path(), &r, out);
            } else {
                let bytes: &'static [u8] = Box::leak(std::fs::read(e.path()).unwrap().into());
                out.push(Entry {
                    rel: r,
                    bytes: Some(bytes),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(&fixture(), "", &mut out);
    for d in ["indices-kb/state", "indices-kb/shots", "indices-kb/inbox"] {
        out.push(Entry {
            rel: d.into(),
            bytes: None,
        });
    }
    out
}

struct Ended {
    ok: bool,
    key: &'static str,
    detail: String,
    lines: Vec<String>,
}

/// One task from plan to its `End`, the way the app runs it.
fn run_vault_create(target: &Path, template: Vec<Entry<'static>>) -> Ended {
    let data = tempfile::tempdir().unwrap();
    let settings = Settings::default();
    let runtime = RuntimePaths::under(&data.path().join("py"), None, None);
    let ctx = PlanCtx {
        settings: &settings,
        vault: Some(target),
        runtime: &runtime,
        claude: None,
        tv_session: None,
        exe: None,
        data_dir: data.path(),
        platform: Platform::host(),
        has_template: !template.is_empty(),
    };
    let plan = tasks::plan(TaskId::VaultCreate, &ctx).expect("planned");
    assert!(
        plan.shown().contains("existing files are kept"),
        "{}",
        plan.shown()
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    let fwd: tasks::Forward = {
        let lines = Arc::clone(&lines);
        let tx = Mutex::new(tx);
        Arc::new(move |e| match e {
            TaskEvent::Line(_, l) => lines.lock().unwrap().push(l),
            TaskEvent::End {
                ok, key, detail, ..
            } => {
                let _ = tx.lock().unwrap().send((ok, key, detail));
            }
        })
    };
    let _running = rt.block_on(async {
        tasks::start(
            TaskId::VaultCreate,
            plan,
            template,
            desk_app::fetch::default_http(),
            fwd,
        )
    });
    let (ok, key, detail) = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("the task ends");
    let lines = lines.lock().unwrap().clone();
    eprintln!(
        "ok={ok} key={key:?} detail={detail:?}\n{}",
        lines.join("\n")
    );
    Ended {
        ok,
        key,
        detail,
        lines,
    }
}

fn files(t: &[Entry<'static>]) -> Vec<(String, &'static [u8])> {
    t.iter()
        .filter_map(|e| e.bytes.map(|b| (e.rel.clone(), b)))
        .collect()
}

fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, s| p.join(s))
}

#[test]
fn a_fresh_folder_gets_the_whole_template_and_a_second_run_writes_nothing() {
    let t = template();
    for m in VAULT_MARKERS {
        assert!(
            t.iter().any(|e| e.rel == m && e.bytes.is_some()),
            "the fixture carries the marker {m}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("Тест O'Neil vault");

    let first = run_vault_create(&vault, t.clone());
    assert!(first.ok, "{} {}", first.key, first.detail);
    assert!(
        first.lines[0].starts_with("creating a vault in"),
        "{:?}",
        first.lines
    );
    let want = files(&t);
    for (rel, bytes) in &want {
        assert_eq!(
            std::fs::read(at(&vault, rel)).unwrap(),
            *bytes,
            "{rel}: byte for byte (BOM and CRLF included)"
        );
    }
    for d in ["indices-kb/state", "indices-kb/shots", "Макро-обзоры"] {
        assert!(at(&vault, d).is_dir(), "{d}");
    }
    assert_eq!(
        first.lines.last().unwrap(),
        &format!("{} files written", want.len())
    );

    // The second press: everything is there, nothing is written.
    let before = snapshot(&vault);
    let second = run_vault_create(&vault, t);
    assert!(second.ok, "{} {}", second.key, second.detail);
    assert!(
        second.lines[0].starts_with("completing the vault"),
        "{:?}",
        second.lines
    );
    assert_eq!(second.lines.last().unwrap(), "0 files written");
    assert_eq!(snapshot(&vault), before, "not one byte or mtime changed");
}

#[test]
fn the_owners_edits_are_kept_and_only_a_missing_file_comes_back() {
    let t = template();
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("vault");
    assert!(run_vault_create(&vault, t.clone()).ok);
    let scale = at(&vault, "indices-kb/config/scale.json");
    std::fs::write(&scale, b"{\"mine\": true}").unwrap();
    let lessons = at(&vault, "indices-kb/journal/lessons.md");
    std::fs::remove_file(&lessons).unwrap();
    let state_file = at(&vault, "indices-kb/state/scale_2026-11-26_eu.json");
    std::fs::write(&state_file, b"{}").unwrap();

    let again = run_vault_create(&vault, t);
    assert!(again.ok);
    assert_eq!(
        again.lines.last().unwrap(),
        "1 files written",
        "{:?}",
        again.lines
    );
    assert!(again
        .lines
        .iter()
        .any(|l| l == "+ indices-kb/journal/lessons.md"));
    assert_eq!(std::fs::read(&scale).unwrap(), b"{\"mine\": true}");
    assert!(lessons.is_file());
    assert_eq!(std::fs::read(&state_file).unwrap(), b"{}");
}

#[test]
fn a_stranger_folder_is_refused_and_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let thesis = root.path().join("thesis.docx");
    std::fs::write(&thesis, b"x").unwrap();
    let r = run_vault_create(root.path(), template());
    assert!(!r.ok);
    assert_eq!(r.key, "task.error.failed");
    assert!(
        r.detail.contains("not empty and not a vault"),
        "{}",
        r.detail
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn an_empty_template_is_refused_before_anything_runs() {
    let data = tempfile::tempdir().unwrap();
    let settings = Settings::default();
    let runtime = RuntimePaths::under(&data.path().join("py"), None, None);
    let ctx = PlanCtx {
        settings: &settings,
        vault: Some(data.path()),
        runtime: &runtime,
        claude: None,
        tv_session: None,
        exe: None,
        data_dir: data.path(),
        platform: Platform::host(),
        has_template: false,
    };
    assert_eq!(
        tasks::plan(TaskId::VaultCreate, &ctx).unwrap_err(),
        "task.refused.no_template"
    );
}

/// Every path with its size and mtime.
fn snapshot(root: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut out = Vec::new();
    for rel in desk_app::vault_template::existing(root) {
        let m = std::fs::metadata(at(root, &rel)).unwrap();
        out.push((rel, m.len(), m.modified().unwrap()));
    }
    out
}
