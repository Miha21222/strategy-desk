//! The writer thread: everything slow about the journal happens here, off
//! the startup path — the folder, the previous session, retention, the OS
//! version, the settings file, opening the file — and then every line,
//! through the redactor, flushed after each batch (a power cut loses at most
//! the batch being written).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use chrono::{DateTime, Local};
use serde_json::{json, Value};
use tracing::Level;

use super::files::{self, Previous, Pruned};
use super::line::{format_line, ts_now, Msg, Sink};
use super::redact;

/// Past this size the file takes warnings and errors only (one notice says so).
pub const FILE_CAP: u64 = 64 * 1024 * 1024;
const TARGET: &str = "desk_app::journal";

/// What the thread needs to start the file.
pub struct Start {
    pub dir: PathBuf,
    pub data_dir: PathBuf,
    pub prefix: &'static str,
    pub file_name: String,
    pub started: DateTime<Local>,
    /// `session_start`'s fields known at init (version, kind, pid, exe, args…).
    pub fields: Vec<(String, Value)>,
    /// Retention cap (tests pass a small one).
    pub cap_bytes: u64,
}

pub fn spawn(start: Start, rx: mpsc::Receiver<Msg>, sink: Sink) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("desk-journal".into())
        .spawn(move || run(start, rx, sink))
        .map(drop)
}

/// The settings as they are on disk (no import, no defaults applied to the
/// vault): what the owner's desk will start with. `None` = no file yet.
fn settings_on_disk(data: &std::path::Path) -> Option<desk_core::settings::Settings> {
    std::fs::read(crate::paths::settings_file(data))
        .ok()
        .map(|b| desk_core::settings::Settings::from_json(&b))
}

fn pid_alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let p = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[p]),
        true,
        ProcessRefreshKind::nothing(),
    );
    // A reused pid of some other program is not «our session still running».
    sys.process(p).is_some_and(|pr| {
        pr.name()
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("strategy-desk")
    })
}

/// The `session_start` line (and the warning about the previous session).
fn opening_lines(s: &Start, prev: Option<&Previous>, pruned: &Pruned) -> Vec<(Level, String)> {
    let mut fields = s.fields.clone();
    fields.push((
        "os".into(),
        Value::from(sysinfo::System::long_os_version().unwrap_or_default()),
    ));
    let settings = settings_on_disk(&s.data_dir);
    fields.push((
        "vault".into(),
        settings
            .as_ref()
            .and_then(|x| x.vault.clone())
            .map_or(Value::Null, Value::from),
    ));
    // Settings carry no secret (the sessionid is in the credential store);
    // `has_tv_session` is logged where the store is read (`secrets` event).
    fields.push((
        "settings".into(),
        settings
            .as_ref()
            .and_then(|x| serde_json::to_value(x).ok())
            .unwrap_or(Value::Null),
    ));
    fields.push((
        "previous_session".into(),
        prev.map_or(Value::Null, Previous::to_json),
    ));
    fields.push((
        "retention".into(),
        json!({ "deleted": pruned.deleted.len(), "freed_bytes": pruned.freed_bytes, "kept_bytes": pruned.kept_bytes }),
    ));
    let ts = s.started.format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string();
    let mut out = vec![(
        Level::INFO,
        format_line(&ts, &Level::INFO, TARGET, "session_start", &fields),
    )];
    if let Some(p) = prev.filter(|p| p.crashed()) {
        out.push((
            Level::WARN,
            format_line(
                &ts_now(),
                &Level::WARN,
                TARGET,
                "previous_session_unclean",
                &[
                    ("previous_session".into(), p.to_json()),
                    (
                        "hint".into(),
                        Value::from("no session_end: crash, kill or power loss"),
                    ),
                ],
            ),
        ));
    }
    out
}

struct Out {
    file: Option<BufWriter<File>>,
    written: u64,
    capped: bool,
    secrets: Vec<String>,
    gen: u64,
}

impl Out {
    fn write(&mut self, lvl: Level, text: &str) {
        let Some(f) = self.file.as_mut() else { return };
        if self.capped && lvl > Level::WARN {
            return;
        }
        let g = redact::generation();
        if g != self.gen {
            self.secrets = redact::secrets();
            self.gen = g;
        }
        let line = redact::redact(text, &self.secrets);
        if f.write_all(line.as_bytes())
            .and_then(|_| f.write_all(b"\n"))
            .is_err()
        {
            return;
        }
        self.written += line.len() as u64 + 1;
        if !self.capped && self.written > FILE_CAP {
            self.capped = true;
            let note = format_line(
                &ts_now(),
                &Level::WARN,
                TARGET,
                "journal_capped",
                &[("bytes".into(), Value::from(self.written))],
            );
            let _ = f
                .write_all(note.as_bytes())
                .and_then(|_| f.write_all(b"\n"));
        }
    }

    fn flush(&mut self, sync: bool) {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
            if sync {
                let _ = f.get_ref().sync_data();
            }
        }
    }
}

fn run(start: Start, rx: mpsc::Receiver<Msg>, sink: Sink) {
    let _ = std::fs::create_dir_all(&start.dir);
    let listed = files::list(&start.dir);
    let prev = files::previous(&listed, start.prefix, &start.file_name, &pid_alive);
    let pruned = files::prune(&start.dir, start.started, start.cap_bytes, &start.file_name);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(start.dir.join(&start.file_name))
        .ok()
        .map(|f| BufWriter::with_capacity(64 * 1024, f));
    let mut out = Out {
        file,
        written: 0,
        capped: false,
        secrets: redact::secrets(),
        gen: redact::generation(),
    };
    for (lvl, l) in opening_lines(&start, prev.as_ref(), &pruned) {
        out.write(lvl, &l);
    }
    out.flush(false);
    let mut reported_drops = 0u64;
    while let Ok(first) = rx.recv() {
        let mut next = Some(first);
        let mut sync = Vec::new();
        while let Some(m) = next {
            match m {
                Msg::Line { lvl, text } => {
                    sink.pending.fetch_sub(1, Ordering::AcqRel);
                    out.write(lvl, &text);
                }
                Msg::Flush(ack) => sync.push(ack),
            }
            next = rx.try_recv().ok();
        }
        let dropped = sink.dropped.load(Ordering::Relaxed);
        if dropped != reported_drops {
            let note = format_line(
                &ts_now(),
                &Level::WARN,
                TARGET,
                "journal_dropped_lines",
                &[("dropped_total".into(), Value::from(dropped))],
            );
            out.write(Level::WARN, &note);
            reported_drops = dropped;
        }
        out.flush(!sync.is_empty());
        for ack in sync {
            let _ = ack.send(());
        }
    }
    out.flush(true);
}
