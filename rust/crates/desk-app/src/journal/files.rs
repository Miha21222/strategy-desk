//! The journal's files in `<data>/logs/`: names, the previous session of the
//! same kind, retention. Everything here takes `now` and a directory, so the
//! tests drive it with fake files.
//!
//! Name: `<kind>-YYYY-MM-DD_HH-MM-SS-<pid>.jsonl`, local time of the start.
//! Only names of exactly that shape are ever looked at or deleted: the
//! headless run's `run-<D>-<w>.log` and `run.lock` live in the same folder.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Local, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

/// The kinds a file name may start with.
pub const PREFIXES: [&str; 4] = ["app", "run-eu", "run-us", "run-review"];
pub const EXT: &str = ".jsonl";
const STAMP: &str = "%Y-%m-%d_%H-%M-%S";
/// Files older than this are dropped at start.
pub const KEEP_DAYS: i64 = 30;
/// And the folder's journal files are capped at this, oldest first.
pub const CAP_BYTES: u64 = 150 * 1024 * 1024;
/// How much of the previous file's end is read to judge how it ended.
const TAIL_BYTES: u64 = 256 * 1024;

/// `app-2026-11-29_09-30-00-4242.jsonl`.
pub fn file_name<Tz: TimeZone>(prefix: &str, started: &DateTime<Tz>, pid: u32) -> String
where
    Tz::Offset: std::fmt::Display,
{
    format!("{prefix}-{}-{pid}{EXT}", started.format(STAMP))
}

/// A journal file name taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub prefix: &'static str,
    pub started: NaiveDateTime,
    pub pid: u32,
}

pub fn parse_name(name: &str) -> Option<Parsed> {
    let stem = name.strip_suffix(EXT)?;
    // Longest prefixes first is not needed: no prefix is another's prefix
    // followed by a date («run-eu-» vs «run-us-»), and «app-» is distinct.
    PREFIXES.iter().find_map(|p| {
        let rest = stem.strip_prefix(p)?.strip_prefix('-')?;
        let (stamp, pid) = rest.rsplit_once('-')?;
        Some(Parsed {
            prefix: p,
            started: NaiveDateTime::parse_from_str(stamp, STAMP).ok()?,
            pid: pid.parse().ok()?,
        })
    })
}

/// One journal file found in the folder.
#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    pub name: String,
    pub parsed: Parsed,
    pub bytes: u64,
}

/// The journal files of `dir`, oldest first (by the start in the name, then
/// the pid, so the order does not depend on the file system).
pub fn list(dir: &Path) -> Vec<Found> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<Found> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let parsed = parse_name(&name)?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some(Found {
                path: e.path(),
                name,
                parsed,
                bytes: meta.len(),
            })
        })
        .collect();
    v.sort_by(|a, b| {
        (a.parsed.started, a.parsed.pid, &a.name).cmp(&(b.parsed.started, b.parsed.pid, &b.name))
    });
    v
}

/// How the previous session of the same kind ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Previous {
    pub file: String,
    pub ended_cleanly: bool,
    pub last_event_ts: Option<String>,
    pub last_msg: Option<String>,
    /// Its process is still alive (a second desk window, a run still going):
    /// no `session_end` yet is not a crash then.
    pub still_running: bool,
}

impl Previous {
    pub fn to_json(&self) -> Value {
        json!({
            "file": self.file,
            "ended_cleanly": self.ended_cleanly,
            "last_event_ts": self.last_event_ts,
            "last_msg": self.last_msg,
            "still_running": self.still_running,
        })
    }

    /// Worth a warning: no `session_end`, and nobody is still writing it.
    pub fn crashed(&self) -> bool {
        !self.ended_cleanly && !self.still_running
    }
}

/// The newest file of `prefix` other than `own`, judged by its last lines.
pub fn previous(
    files: &[Found],
    prefix: &str,
    own: &str,
    alive: &dyn Fn(u32) -> bool,
) -> Option<Previous> {
    let f = files
        .iter()
        .rev()
        .find(|f| f.parsed.prefix == prefix && f.name != own)?;
    let tail = read_tail(&f.path).unwrap_or_default();
    let mut ended = false;
    let mut last: Option<(Option<String>, Option<String>)> = None;
    for line in tail.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue; // the first line of the tail may be cut, the last one torn
        };
        let msg = v.get("msg").and_then(Value::as_str).map(str::to_owned);
        if msg.as_deref() == Some("session_end") {
            ended = true;
        }
        let ts = v.get("ts").and_then(Value::as_str).map(str::to_owned);
        last = Some((ts, msg.map(|m| m.chars().take(200).collect())));
    }
    let (last_event_ts, last_msg) = last.unwrap_or((None, None));
    Some(Previous {
        file: f.name.clone(),
        ended_cleanly: ended,
        last_event_ts,
        last_msg,
        still_running: !ended && f.parsed.pid != std::process::id() && alive(f.parsed.pid),
    })
}

fn read_tail(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// What retention removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    pub deleted: Vec<String>,
    pub freed_bytes: u64,
    pub kept_bytes: u64,
}

/// Drop journal files started more than [`KEEP_DAYS`] ago, then the oldest
/// until the rest fit in `cap`. `keep` (the current file) is never touched.
pub fn prune(dir: &Path, now: DateTime<Local>, cap: u64, keep: &str) -> Pruned {
    let files = list(dir);
    let cutoff = (now - Duration::days(KEEP_DAYS)).naive_local();
    let mut out = Pruned::default();
    let mut rest: Vec<&Found> = Vec::new();
    for f in &files {
        if f.name != keep && f.parsed.started < cutoff {
            remove(f, &mut out);
        } else {
            rest.push(f);
        }
    }
    let mut total: u64 = rest.iter().map(|f| f.bytes).sum();
    for f in rest {
        if total <= cap {
            break;
        }
        if f.name == keep {
            continue;
        }
        if remove(f, &mut out) {
            total -= f.bytes;
        }
    }
    out.kept_bytes = total;
    out
}

fn remove(f: &Found, out: &mut Pruned) -> bool {
    let ok = std::fs::remove_file(&f.path).is_ok();
    if ok {
        out.deleted.push(f.name.clone());
        out.freed_bytes += f.bytes;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Local> {
        Local
            .from_local_datetime(&NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap())
            .earliest()
            .unwrap()
    }

    fn put(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn names_round_trip_and_foreign_files_are_not_journal_files() {
        let n = file_name("run-review", &at("2026-11-29 20:00:05"), 4242);
        assert_eq!(n, "run-review-2026-11-29_20-00-05-4242.jsonl");
        let p = parse_name(&n).unwrap();
        assert_eq!((p.prefix, p.pid), ("run-review", 4242));
        assert_eq!(p.started, at("2026-11-29 20:00:05").naive_local());
        assert_eq!(
            parse_name("app-2026-11-29_09-00-00-1.jsonl")
                .unwrap()
                .prefix,
            "app"
        );
        for foreign in [
            "run-2026-11-26-eu.log",
            "run.lock",
            "app-2026-11-29_09-00-00-1.log",
            "app-2026-13-29_09-00-00-1.jsonl",
            "app-2026-11-29_09-00-00-x.jsonl",
            "run-asia-2026-11-29_09-00-00-1.jsonl",
            "other-2026-11-29_09-00-00-1.jsonl",
        ] {
            assert!(parse_name(foreign).is_none(), "{foreign}");
        }
    }

    #[test]
    fn the_previous_session_of_the_same_kind_and_how_it_ended() {
        let d = tempfile::tempdir().unwrap();
        let clean = "{\"ts\":\"2026-11-28T09:00:00.000+02:00\",\"msg\":\"session_start\"}\n\
                     {\"ts\":\"2026-11-28T18:00:00.000+02:00\",\"msg\":\"session_end\"}\n";
        let torn = "{\"ts\":\"2026-11-29T09:00:00.000+02:00\",\"msg\":\"session_start\"}\n\
                    {\"ts\":\"2026-11-29T09:05:00.000+02:00\",\"msg\":\"chat: turn_end\"}\n{\"ts\":\"2026-11-29T09:0";
        put(d.path(), "app-2026-11-28_09-00-00-999999001.jsonl", clean);
        put(d.path(), "app-2026-11-29_09-00-00-999999002.jsonl", torn);
        put(
            d.path(),
            "run-eu-2026-11-29_09-30-00-999999003.jsonl",
            clean,
        );
        put(d.path(), "run-2026-11-29-eu.log", "old log");
        let files = list(d.path());
        assert_eq!(files.len(), 3);
        let dead = |_| false;
        let p = previous(&files, "app", "app-2026-11-29_10-00-00-1.jsonl", &dead).unwrap();
        assert_eq!(p.file, "app-2026-11-29_09-00-00-999999002.jsonl");
        assert!(!p.ended_cleanly && p.crashed());
        assert_eq!(p.last_msg.as_deref(), Some("chat: turn_end"));
        assert_eq!(
            p.last_event_ts.as_deref(),
            Some("2026-11-29T09:05:00.000+02:00")
        );
        // Still alive: not a crash.
        let alive = |pid| pid == 999_999_002;
        let p = previous(&files, "app", "x", &alive).unwrap();
        assert!(p.still_running && !p.crashed());
        let r = previous(&files, "run-eu", "x", &dead).unwrap();
        assert!(r.ended_cleanly && !r.crashed());
        assert!(previous(&files, "run-us", "x", &dead).is_none());
        // Its own file (same name) is never «the previous one».
        assert!(previous(
            &files,
            "run-eu",
            "run-eu-2026-11-29_09-30-00-999999003.jsonl",
            &dead
        )
        .is_none());
    }

    #[test]
    fn retention_drops_old_files_then_the_oldest_over_the_cap() {
        let d = tempfile::tempdir().unwrap();
        let now = at("2026-11-29 12:00:00");
        put(d.path(), "app-2026-10-01_09-00-00-1.jsonl", "x"); // > 30 days
        put(d.path(), "run-us-2026-10-29_09-00-00-2.jsonl", "x"); // 31 days
        put(
            d.path(),
            "app-2026-11-20_09-00-00-3.jsonl",
            &"a".repeat(600),
        );
        put(
            d.path(),
            "app-2026-11-25_09-00-00-4.jsonl",
            &"b".repeat(500),
        );
        put(
            d.path(),
            "app-2026-11-29_11-00-00-5.jsonl",
            &"c".repeat(400),
        );
        put(d.path(), "run-2026-10-01-eu.log", "never touched");
        put(d.path(), "run.lock", "1 2");
        let r = prune(d.path(), now, 1000, "app-2026-11-29_11-00-00-5.jsonl");
        assert_eq!(
            r.deleted,
            [
                "app-2026-10-01_09-00-00-1.jsonl",
                "run-us-2026-10-29_09-00-00-2.jsonl",
                "app-2026-11-20_09-00-00-3.jsonl"
            ]
        );
        assert_eq!(r.freed_bytes, 602);
        assert_eq!(r.kept_bytes, 900);
        assert!(d.path().join("run-2026-10-01-eu.log").exists());
        assert!(d.path().join("run.lock").exists());
        // The current file stays even when it alone is over the cap.
        let r = prune(d.path(), now, 10, "app-2026-11-29_11-00-00-5.jsonl");
        assert_eq!(r.deleted, ["app-2026-11-25_09-00-00-4.jsonl"]);
        assert!(d.path().join("app-2026-11-29_11-00-00-5.jsonl").exists());
        // A missing folder is nothing to do.
        assert_eq!(
            prune(&d.path().join("nope"), now, 10, ""),
            Pruned::default()
        );
    }
}
