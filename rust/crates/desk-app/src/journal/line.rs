//! One journal line: `{"ts","lvl","target","msg", …fields}` — and the
//! `tracing` layer that turns events into such lines and hands them to the
//! writer thread without waiting on it.

use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use chrono::Local;
use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use super::redact::{sensitive_field, MASK};

/// A string field longer than this is cut (a stderr dump, a long path list).
pub const MAX_FIELD_CHARS: usize = 4000;
/// Lines waiting for the writer beyond this are dropped and counted: the
/// journal must never grow without bound behind a stuck disk.
pub const MAX_PENDING: usize = 20_000;

/// The keys every line starts with; a field of the same name is renamed.
const RESERVED: [&str; 4] = ["ts", "lvl", "target", "msg"];

/// `2026-11-29T09:30:00.123+02:00`.
pub fn ts_now() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string()
}

pub fn level_name(l: &Level) -> &'static str {
    match *l {
        Level::ERROR => "ERROR",
        Level::WARN => "WARN",
        Level::INFO => "INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

/// Build a line. Field names that say secret are masked here, before the
/// value is ever in a string (the redactor then looks at the whole line).
pub fn format_line(
    ts: &str,
    lvl: &Level,
    target: &str,
    msg: &str,
    fields: &[(String, Value)],
) -> String {
    let mut s = String::with_capacity(96 + msg.len() + fields.len() * 24);
    s.push_str("{\"ts\":");
    push_json(&mut s, &Value::from(ts));
    let _ = write!(s, ",\"lvl\":\"{}\",\"target\":", level_name(lvl));
    push_json(&mut s, &Value::from(target));
    s.push_str(",\"msg\":");
    push_json(&mut s, &Value::from(msg));
    for (k, v) in fields {
        s.push(',');
        let key = if RESERVED.contains(&k.as_str()) {
            format!("f_{k}")
        } else {
            k.clone()
        };
        push_json(&mut s, &Value::from(key));
        s.push(':');
        if sensitive_field(k) && !v.is_boolean() && !v.is_null() {
            push_json(&mut s, &Value::from(MASK));
        } else {
            push_json(&mut s, v);
        }
    }
    s.push('}');
    s
}

fn push_json(s: &mut String, v: &Value) {
    // Serializing a Value cannot fail (no maps with non-string keys).
    if let Ok(t) = serde_json::to_string(v) {
        s.push_str(&t);
    }
}

pub fn cut(s: &str) -> String {
    let n = s.chars().count();
    if n <= MAX_FIELD_CHARS {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(MAX_FIELD_CHARS).collect();
        let _ = write!(t, "…(+{} chars)", n - MAX_FIELD_CHARS);
        t
    }
}

/// What the writer thread is sent.
pub enum Msg {
    Line {
        lvl: Level,
        text: String,
    },
    /// Write out everything before this, `fsync`, then answer.
    Flush(mpsc::Sender<()>),
}

/// The sending half, shared by the layer, the guard and the panic hook.
#[derive(Clone)]
pub struct Sink {
    tx: mpsc::Sender<Msg>,
    pub(super) pending: Arc<AtomicUsize>,
    pub(super) dropped: Arc<AtomicU64>,
}

impl Sink {
    pub fn new() -> (Self, mpsc::Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                tx,
                pending: Arc::new(AtomicUsize::new(0)),
                dropped: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    /// Never blocks; over [`MAX_PENDING`] the line is dropped and counted.
    pub fn line(&self, lvl: Level, text: String) {
        if self.pending.fetch_add(1, Ordering::AcqRel) >= MAX_PENDING {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self.tx.send(Msg::Line { lvl, text }).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Wait (at most `timeout`) until everything sent so far is on disk.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Msg::Flush(tx)).is_ok() && rx.recv_timeout(timeout).is_ok()
    }
}

/// `desk_app`, `desk_ui`, `desk_core`, `desk_bench`: debug is theirs only.
fn is_desk(target: &str) -> bool {
    target.starts_with("desk_")
}

/// The `tracing` layer of the journal.
pub struct JournalLayer {
    sink: Sink,
    detailed: Arc<AtomicBool>,
}

impl JournalLayer {
    pub fn new(sink: Sink, detailed: Arc<AtomicBool>) -> Self {
        Self { sink, detailed }
    }

    /// The switch [`super::set_level`] turns.
    pub fn detailed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.detailed)
    }

    fn wants(&self, m: &Metadata<'_>) -> bool {
        if m.is_span() {
            return false;
        }
        let l = *m.level();
        l <= Level::INFO
            || (l == Level::DEBUG && is_desk(m.target()) && self.detailed.load(Ordering::Relaxed))
    }
}

impl<S: Subscriber> Layer<S> for JournalLayer {
    fn register_callsite(&self, m: &'static Metadata<'static>) -> Interest {
        let l = *m.level();
        if m.is_span() || l == Level::TRACE || (l == Level::DEBUG && !is_desk(m.target())) {
            Interest::never()
        } else if l == Level::DEBUG {
            // The level can change at run time (settings): asked every time.
            Interest::sometimes()
        } else {
            Interest::always()
        }
    }

    fn enabled(&self, m: &Metadata<'_>, _: Context<'_, S>) -> bool {
        self.wants(m)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::DEBUG)
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let m = event.metadata();
        if !self.wants(m) {
            return;
        }
        let mut v = Fields::default();
        event.record(&mut v);
        let text = format_line(&ts_now(), m.level(), m.target(), &v.msg, &v.fields);
        self.sink.line(*m.level(), text);
    }
}

#[derive(Default)]
struct Fields {
    msg: String,
    fields: Vec<(String, Value)>,
}

impl Fields {
    fn put(&mut self, f: &Field, v: Value) {
        self.fields.push((f.name().to_string(), v));
    }
}

impl Visit for Fields {
    fn record_str(&mut self, f: &Field, v: &str) {
        if f.name() == "message" {
            self.msg = cut(v);
        } else {
            self.put(f, Value::from(cut(v)));
        }
    }
    fn record_i64(&mut self, f: &Field, v: i64) {
        self.put(f, Value::from(v));
    }
    fn record_u64(&mut self, f: &Field, v: u64) {
        self.put(f, Value::from(v));
    }
    fn record_f64(&mut self, f: &Field, v: f64) {
        self.put(
            f,
            serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number),
        );
    }
    fn record_bool(&mut self, f: &Field, v: bool) {
        self.put(f, Value::from(v));
    }
    fn record_error(&mut self, f: &Field, v: &(dyn std::error::Error + 'static)) {
        self.put(f, Value::from(cut(&v.to_string())));
    }
    fn record_debug(&mut self, f: &Field, v: &dyn fmt::Debug) {
        let s = format!("{v:?}");
        if f.name() == "message" {
            self.msg = cut(&s);
        } else if s.starts_with('[') && s.len() <= MAX_FIELD_CHARS {
            // `?vec_of_strings` is already JSON: keep it a list in the file.
            match serde_json::from_str::<Value>(&s) {
                Ok(arr @ Value::Array(_)) => self.put(f, arr),
                _ => self.put(f, Value::from(s)),
            }
        } else {
            self.put(f, Value::from(cut(&s)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_line_is_one_flat_json_object_with_the_four_keys_first() {
        let l = format_line(
            "2026-11-29T09:30:00.000+02:00",
            &Level::WARN,
            "desk_app::run",
            "claude: stderr",
            &[
                ("line".into(), json!("a \"quoted\" ё")),
                ("ms".into(), json!(12)),
                ("msg".into(), json!("clash")),
                ("token".into(), json!("sk-not-shown")),
                ("has_tv_session".into(), json!(true)),
            ],
        );
        assert!(l.starts_with(r#"{"ts":"2026-11-29T09:30:00.000+02:00","lvl":"WARN","target":"desk_app::run","msg":"claude: stderr","#), "{l}");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["line"], "a \"quoted\" ё");
        assert_eq!(v["ms"], 12);
        assert_eq!(v["f_msg"], "clash");
        assert_eq!(v["token"], "***");
        assert_eq!(v["has_tv_session"], true);
        assert!(!l.contains("sk-not-shown"));
        assert!(!l.contains('\n'));
    }

    #[test]
    fn debug_lists_become_json_lists() {
        use tracing_subscriber::layer::SubscriberExt;
        let (sink, rx) = Sink::new();
        let layer = JournalLayer::new(sink, Arc::new(AtomicBool::new(false)));
        let sub = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(sub, || {
            let keys = vec!["A", "B"];
            let st = Some(3);
            tracing::info!(keys = ?keys, st = ?st, "x");
        });
        let Ok(Msg::Line { text, .. }) = rx.try_recv() else {
            panic!("no line");
        };
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["keys"], json!(["A", "B"]));
        assert_eq!(v["st"], "Some(3)");
    }

    #[test]
    fn long_fields_are_cut_and_the_sink_drops_over_its_bound() {
        let c = cut(&"я".repeat(MAX_FIELD_CHARS + 5));
        assert!(c.ends_with("…(+5 chars)"));
        let (sink, rx) = Sink::new();
        sink.pending.store(MAX_PENDING, Ordering::Relaxed);
        sink.line(Level::INFO, "x".into());
        assert_eq!(sink.dropped.load(Ordering::Relaxed), 1);
        assert!(rx.try_recv().is_err());
        sink.pending.store(0, Ordering::Relaxed);
        sink.line(Level::INFO, "y".into());
        assert!(matches!(rx.try_recv(), Ok(Msg::Line { .. })));
    }
}
