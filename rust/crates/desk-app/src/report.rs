//! «Отчёт об ошибке» (CONTRACTS, 0.4.0): one HTTPS multipart POST to the
//! owner's Cloudflare Worker (`relay/bug-report/`, address `report_url` in
//! rust/packaging/pins.toml), or a zip on disk when that is not possible.
//!
//! What may leave the PC: the owner's subject and text, his reply address
//! if he gave one, the screenshots he picked, the journal of this session
//! and the one before (through the redactor once more, ≤ 2 MB) and the
//! context of a failed auto-fix. Never the vault, the settings or a secret;
//! no secret is in the exe either (the mail key lives in the Worker).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use desk_core::tv_fix::StepOutcome;

use crate::fetch::{FetchError, Http};

pub const MAX_SHOTS: usize = 5;
pub const MAX_SHOT_BYTES: u64 = 5 * 1024 * 1024;
/// The journal attachment, both sessions together.
pub const MAX_JOURNAL_BYTES: u64 = 2 * 1024 * 1024;
/// The whole request (the Worker takes 20 MB; the rest is room for the envelope).
pub const MAX_TOTAL_BYTES: u64 = 18 * 1024 * 1024;
pub const MAX_SUBJECT_CHARS: usize = 200;
pub const MAX_BODY_CHARS: usize = 20_000;
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// What a failed ladder carries of this session's journal.
pub const EXCERPT_LINES: usize = 200;

/// What the owner sends.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BugReport {
    pub subject: String,
    pub body: String,
    pub reply_to: Option<String>,
    pub screenshots: Vec<PathBuf>,
    pub include_journal: bool,
    pub context: Option<BugContext>,
}

/// What a failed auto-fix knows (or any other failure later).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BugContext {
    /// A summary key (`tvfix.fail.*`) or empty.
    pub title_hint: String,
    pub steps: Vec<(String, StepOutcome)>,
    /// ≤ [`EXCERPT_LINES`] last lines of this session, redacted.
    pub journal_excerpt: Vec<String>,
    pub version: String,
    pub os: String,
}

impl BugContext {
    /// Version, OS and this session's tail, for `title_hint` and `steps`.
    pub fn now(title_hint: &str, steps: Vec<(String, StepOutcome)>) -> Self {
        BugContext {
            title_hint: title_hint.to_string(),
            steps,
            journal_excerpt: crate::journal::session_tail(EXCERPT_LINES),
            version: crate::update::current_version(),
            os: os_version(),
        }
    }
}

pub fn os_version() -> String {
    sysinfo::System::long_os_version().unwrap_or_else(|| std::env::consts::OS.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportView {
    pub state: ReportState,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ReportState {
    #[default]
    Idle,
    Sending,
    Sent {
        id: String,
    },
    Saved {
        path: PathBuf,
    },
    Failed {
        error_key: String,
        detail: String,
    },
}

/// A refusal: an i18n key and a raw detail (file name, size, HTTP code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportError {
    pub key: &'static str,
    pub detail: String,
}

impl ReportError {
    fn new(key: &'static str, detail: impl Into<String>) -> Self {
        Self {
            key,
            detail: detail.into(),
        }
    }
}

impl From<ReportError> for ReportState {
    fn from(e: ReportError) -> Self {
        ReportState::Failed {
            error_key: e.key.to_string(),
            detail: e.detail,
        }
    }
}

/// The Worker's address from pins.toml; empty = this build has none.
/// Unit tests never see it: a test that sends would mail the owner from CI
/// (the address is real since 0.4.0); `send` is tested with a fake `Http`.
pub fn report_url() -> Option<&'static str> {
    if cfg!(test) {
        return None;
    }
    crate::pins::get("report_url").filter(|u| u.starts_with("https://"))
}

pub fn report_configured() -> bool {
    report_url().is_some()
}

// ------------------------------------------------------------ checks

fn content_type(p: &Path) -> Option<&'static str> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A plausible address (the Worker checks again; Resend decides).
pub fn email_ok(s: &str) -> bool {
    let s = s.trim();
    let Some((user, host)) = s.split_once('@') else {
        return false;
    };
    !user.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && s.len() <= 254
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c == ',' || c == '<' || c == '>')
}

/// The text checks and the screenshots' names and count (no disk).
pub fn check(r: &BugReport) -> Result<(), ReportError> {
    if r.subject.trim().is_empty() {
        return Err(ReportError::new("report.error.subject_empty", ""));
    }
    if r.subject.chars().count() > MAX_SUBJECT_CHARS {
        return Err(ReportError::new("report.error.too_long", "subject"));
    }
    if r.body.chars().count() > MAX_BODY_CHARS {
        return Err(ReportError::new("report.error.too_long", "body"));
    }
    if let Some(a) = r.reply_to.as_deref().filter(|a| !a.trim().is_empty()) {
        if !email_ok(a) {
            return Err(ReportError::new("report.error.reply_to", a.trim()));
        }
    }
    if r.screenshots.len() > MAX_SHOTS {
        return Err(ReportError::new(
            "report.error.too_many_files",
            r.screenshots.len().to_string(),
        ));
    }
    for p in &r.screenshots {
        if content_type(p).is_none() {
            return Err(ReportError::new("report.error.bad_type", file_name(p)));
        }
    }
    Ok(())
}

/// One part of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    /// `Some` = a file.
    pub file: Option<(String, String)>,
    pub data: Vec<u8>,
}

impl Part {
    fn field(name: &str, v: &str) -> Self {
        Part {
            name: name.into(),
            file: None,
            data: v.as_bytes().to_vec(),
        }
    }

    fn file(name: &str, file: &str, ctype: &str, data: Vec<u8>) -> Self {
        Part {
            name: name.into(),
            file: Some((file.into(), ctype.into())),
            data,
        }
    }
}

/// The journal of this session and the one before, redacted again, cut
/// from the front to [`MAX_JOURNAL_BYTES`] with the current one first in line.
pub fn journal_attachment(current: Option<&Path>, previous: Option<&Path>) -> Vec<u8> {
    let marker = |what: &str, p: &Path| {
        crate::journal::format_line(
            &crate::journal::ts_now(),
            &tracing::Level::INFO,
            "desk_app::report",
            what,
            &[("file".into(), file_name(p).into())],
        )
    };
    let mut cur: Vec<String> = Vec::new();
    let mut used = 0u64;
    if let Some(c) = current {
        cur = crate::journal::tail_lines(c, usize::MAX, MAX_JOURNAL_BYTES - 1024);
        cur.insert(0, marker("report: current session", c));
        used = cur.iter().map(|l| l.len() as u64 + 1).sum();
    }
    let mut prev: Vec<String> = Vec::new();
    if let Some(p) = previous {
        let left = MAX_JOURNAL_BYTES.saturating_sub(used + 512);
        if left > 0 {
            prev = crate::journal::tail_lines(p, usize::MAX, left);
            prev.insert(0, marker("report: previous session", p));
        }
    }
    let mut out = String::new();
    for l in prev.into_iter().chain(cur) {
        out.push_str(&l);
        out.push('\n');
    }
    // The tails are cut by bytes; the markers can still tip it over.
    let bytes = out.into_bytes();
    let over = (bytes.len() as u64).saturating_sub(MAX_JOURNAL_BYTES) as usize;
    if over == 0 {
        return bytes;
    }
    let start = bytes[over..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(bytes.len(), |i| over + i + 1);
    bytes[start..].to_vec()
}

/// Everything the request carries, read from disk (sizes checked).
pub fn parts(r: &BugReport, version: &str, os: &str) -> Result<Vec<Part>, ReportError> {
    check(r)?;
    // The owner's own words, but a cookie pasted into them still never leaves.
    let secrets = crate::journal::secrets();
    let clean = |t: &str| crate::journal::redact(t, &secrets).into_owned();
    let mut v = vec![
        Part::field("subject", &clean(r.subject.trim())),
        Part::field("body", &clean(&r.body)),
        Part::field("version", version),
        Part::field("os", os),
    ];
    if let Some(a) = r
        .reply_to
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        v.push(Part::field("reply_to", a));
    }
    if let Some(c) = &r.context {
        let json = serde_json::to_string(c).unwrap_or_default();
        // The excerpt was redacted when it was read; once more is cheap.
        let json = clean(&json);
        v.push(Part::field("context", &json));
    }
    if r.include_journal {
        let cur = crate::journal::current_file();
        crate::journal::flush_global();
        let prev = cur.as_deref().and_then(crate::journal::previous_file);
        let j = journal_attachment(cur.as_deref(), prev.as_deref());
        if !j.is_empty() {
            v.push(Part::file(
                "journal",
                "journal.jsonl",
                "application/x-ndjson",
                j,
            ));
        }
    }
    for p in &r.screenshots {
        let meta = std::fs::metadata(p)
            .map_err(|e| ReportError::new("report.error.read", format!("{}: {e}", file_name(p))))?;
        if meta.len() > MAX_SHOT_BYTES {
            return Err(ReportError::new(
                "report.error.file_too_large",
                file_name(p),
            ));
        }
        let data = std::fs::read(p)
            .map_err(|e| ReportError::new("report.error.read", format!("{}: {e}", file_name(p))))?;
        let ctype = content_type(p).unwrap_or("application/octet-stream");
        v.push(Part::file("screenshot", &file_name(p), ctype, data));
    }
    let total: u64 = v.iter().map(|p| p.data.len() as u64).sum();
    if total > MAX_TOTAL_BYTES {
        return Err(ReportError::new(
            "report.error.too_large",
            total.to_string(),
        ));
    }
    Ok(v)
}

/// A boundary that the parts do not contain.
pub fn boundary(parts: &[Part], seed: u64) -> String {
    let mut s = seed;
    loop {
        let b = format!("----strategy-desk-{s:016x}");
        if !parts
            .iter()
            .any(|p| p.data.windows(b.len()).any(|w| w == b.as_bytes()))
        {
            return b;
        }
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
    }
}

fn quote(s: &str) -> String {
    s.replace(['"', '\r', '\n'], "_")
}

/// `multipart/form-data` (RFC 7578).
pub fn multipart(boundary: &str, parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        let _ = write!(out, "--{boundary}\r\n");
        match &p.file {
            None => {
                let _ = write!(
                    out,
                    "Content-Disposition: form-data; name=\"{}\"\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
                    quote(&p.name)
                );
            }
            Some((file, ctype)) => {
                let _ = write!(
                    out,
                    "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                    quote(&p.name),
                    quote(file),
                    ctype
                );
            }
        }
        out.extend_from_slice(&p.data);
        out.extend_from_slice(b"\r\n");
    }
    let _ = write!(out, "--{boundary}--\r\n");
    out
}

/// The Worker's `{"id": "…"}`.
fn answer_id(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

/// Send it. `Ok(id)` = the Worker took it.
pub fn send(http: &dyn Http, url: Option<&str>, r: &BugReport) -> Result<String, ReportError> {
    let Some(url) = url else {
        return Err(ReportError::new("report.error.not_configured", ""));
    };
    let version = crate::update::current_version();
    let parts = parts(r, &version, &os_version())?;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
        ^ u64::from(std::process::id());
    let b = boundary(&parts, seed);
    let body = multipart(&b, &parts);
    let ctype = format!("multipart/form-data; boundary={b}");
    tracing::info!(
        bytes = body.len(),
        parts = parts.len(),
        screenshots = r.screenshots.len(),
        journal = r.include_journal,
        context = r.context.is_some(),
        "report: sending"
    );
    let headers = [
        ("Content-Type", ctype.as_str()),
        ("X-Desk-Version", version.as_str()),
        ("Accept", "application/json"),
    ];
    match http.post(url, &headers, body, 64 * 1024, TIMEOUT) {
        Ok(answer) => {
            let id = answer_id(&answer).unwrap_or_default();
            tracing::info!(id = %id, "report: sent");
            Ok(id)
        }
        Err(FetchError::Status(429)) => {
            tracing::warn!("report: the relay says too many reports");
            Err(ReportError::new("report.error.rate_limited", "429"))
        }
        Err(FetchError::Status(c)) => {
            tracing::error!(status = c, "report: the relay refused");
            Err(ReportError::new("report.error.server", c.to_string()))
        }
        Err(e) => {
            tracing::error!(error = %e, "report: not sent");
            Err(ReportError::new(e.key(), e.to_string()))
        }
    }
}

// ------------------------------------------------------------ zip

/// A plain zip (deflate), what `SaveBugReport` writes.
pub fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let le16 = |v: u16| v.to_le_bytes();
    let le32 = |v: u32| v.to_le_bytes();
    for (name, data) in entries {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = e.write_all(data);
        let body = e.finish().unwrap_or_default();
        let mut c = flate2::Crc::new();
        c.update(data);
        let crc = c.sum();
        let off = out.len() as u32;
        let head = |v: &mut Vec<u8>, central: bool| {
            v.extend_from_slice(if central {
                b"PK\x01\x02"
            } else {
                b"PK\x03\x04"
            });
            if central {
                v.extend_from_slice(&le16(20));
            }
            v.extend_from_slice(&le16(20));
            v.extend_from_slice(&le16(0x0800)); // names are UTF-8
            v.extend_from_slice(&le16(8));
            v.extend_from_slice(&le16(0)); // time
            v.extend_from_slice(&le16(0x21)); // 1980-01-01
            v.extend_from_slice(&le32(crc));
            v.extend_from_slice(&le32(body.len() as u32));
            v.extend_from_slice(&le32(data.len() as u32));
            v.extend_from_slice(&le16(name.len() as u16));
            v.extend_from_slice(&le16(0));
        };
        head(&mut out, false);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&body);
        head(&mut central, true);
        central.extend_from_slice(&le16(0)); // comment
        central.extend_from_slice(&[0; 8]); // disk, attributes
        central.extend_from_slice(&le32(off));
        central.extend_from_slice(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&le16(entries.len() as u16));
    out.extend_from_slice(&le16(entries.len() as u16));
    out.extend_from_slice(&le32(central.len() as u32));
    out.extend_from_slice(&le32(cd_off));
    out.extend_from_slice(&le16(0));
    out
}

/// The zip of `SaveBugReport`: report.txt, context.json, journal.jsonl, screenshots.
pub fn save(r: &BugReport, to: &Path) -> Result<(), ReportError> {
    let version = crate::update::current_version();
    let parts = parts(r, &version, &os_version())?;
    let field = |n: &str| {
        parts
            .iter()
            .find(|p| p.name == n && p.file.is_none())
            .map(|p| String::from_utf8_lossy(&p.data).into_owned())
            .unwrap_or_default()
    };
    let mut text = format!(
        "{}\n\n{}\n\nВерсия: {}\nСистема: {}\n",
        field("subject"),
        field("body"),
        field("version"),
        field("os")
    );
    let reply = field("reply_to");
    if !reply.is_empty() {
        text.push_str(&format!("Ответить на: {reply}\n"));
    }
    let mut entries = vec![("report.txt".to_string(), text.into_bytes())];
    let ctx = field("context");
    if !ctx.is_empty() {
        entries.push(("context.json".into(), ctx.into_bytes()));
    }
    let mut n = 0;
    for p in &parts {
        if let Some((file, _)) = &p.file {
            let name = if p.name == "screenshot" {
                n += 1;
                format!("screenshots/{n}-{file}")
            } else {
                file.clone()
            };
            entries.push((name, p.data.clone()));
        }
    }
    let bytes = zip(&entries);
    let tmp = to.with_extension("zip.part");
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, to))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            tracing::error!(error = %e, "report: cannot save");
            ReportError::new("report.error.save", e.to_string())
        })?;
    tracing::info!(file = %to.display(), bytes = bytes.len(), "report: saved");
    Ok(())
}

// ------------------------------------------------------------ the draft

fn hint_phrase(key: &str) -> &'static str {
    match key {
        "tvfix.fail.no_exe" => "TradingView: не найден TradingView Desktop",
        "tvfix.fail.declined" => "TradingView: исправление остановлено",
        "tvfix.fail.no_free_port" => "TradingView: нет свободного порта",
        "tvfix.fail.cannot_close" => "TradingView: не закрывается",
        "tvfix.fail.port_silent" => "TradingView: порт не ответил",
        "tvfix.fail.no_flag" => "TradingView: запускается без порта",
        "tvfix.fail.port_taken" => "TradingView: порт занят другой программой",
        _ => "сообщение об ошибке",
    }
}

fn step_phrase(key: &str) -> &str {
    match key {
        "tvfix.step.probe" => "Проверка порта",
        "tvfix.step.find_exe" => "Поиск TradingView Desktop",
        "tvfix.step.inspect" => "Процессы TradingView и владелец порта",
        "tvfix.step.pick_port" => "Выбор свободного порта",
        "tvfix.step.close" => "Закрытие TradingView",
        "tvfix.step.force_close" => "Принудительное закрытие",
        "tvfix.step.launch_shell" => "Запуск через оболочку Windows",
        "tvfix.step.deep_probe" => "Долгая проверка порта",
        "tvfix.step.launch_direct" => "Прямой запуск",
        other => other,
    }
}

fn outcome_phrase(o: StepOutcome) -> &'static str {
    match o {
        StepOutcome::Ok => "получилось",
        StepOutcome::Failed => "не получилось",
        StepOutcome::Skipped => "пропущено",
    }
}

/// One journal line, short: «09:30:12 WARN tradingview: … (port=9223)».
fn compact(line: &str) -> String {
    let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(line) else {
        return line.chars().take(200).collect();
    };
    let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let time = s("ts").get(11..19).unwrap_or("");
    let fields: Vec<String> = m
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "ts" | "lvl" | "target" | "msg"))
        .take(3)
        .map(|(k, v)| {
            let v = match v {
                serde_json::Value::String(t) => t.clone(),
                other => other.to_string(),
            };
            format!("{k}={}", v.chars().take(60).collect::<String>())
        })
        .collect();
    let mut out = format!("{time} {} {}", s("lvl"), s("msg"));
    if !fields.is_empty() {
        out.push_str(&format!(" ({})", fields.join(", ")));
    }
    out.chars().take(240).collect()
}

/// The ten lines worth reading: warnings and errors first (newest), then
/// the newest of the rest; in the journal's order.
fn key_lines(excerpt: &[String]) -> Vec<String> {
    let lvl = |l: &str| {
        serde_json::from_str::<serde_json::Value>(l)
            .ok()
            .and_then(|v| v.get("lvl").and_then(|x| x.as_str()).map(str::to_owned))
            .unwrap_or_default()
    };
    let mut pick: Vec<usize> = (0..excerpt.len())
        .rev()
        .filter(|i| matches!(lvl(&excerpt[*i]).as_str(), "WARN" | "ERROR"))
        .take(10)
        .collect();
    for i in (0..excerpt.len()).rev() {
        if pick.len() >= 10 {
            break;
        }
        if !pick.contains(&i) {
            pick.push(i);
        }
    }
    pick.sort_unstable();
    pick.into_iter().map(|i| compact(&excerpt[i])).collect()
}

/// The subject and text the owner sees before sending (and may change).
pub fn draft_from(ctx: &BugContext) -> (String, String) {
    let version = if ctx.version.is_empty() {
        crate::update::current_version()
    } else {
        ctx.version.clone()
    };
    let phrase = hint_phrase(&ctx.title_hint);
    let subject = format!("Strategy Desk {version} · {phrase}");
    let mut body = format!("Что случилось: {phrase}.\n");
    if !ctx.steps.is_empty() {
        body.push_str("\nЧто пробовали:\n");
        for (k, o) in &ctx.steps {
            body.push_str(&format!("- {}: {}\n", step_phrase(k), outcome_phrase(*o)));
        }
    }
    body.push_str(&format!("\nВерсия: {version}. Система: {}.\n", ctx.os));
    let lines = key_lines(&ctx.journal_excerpt);
    if !lines.is_empty() {
        body.push_str("\nГлавное из журнала:\n");
        for l in lines {
            body.push_str(&l);
            body.push('\n');
        }
    }
    (subject, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::FakeHttp;

    const FAKE_SESSION: &str = "rep0rtfakesessi0n00000000000000x";

    fn line(lvl: &str, msg: &str) -> String {
        format!(
            r#"{{"ts":"2026-11-30T09:30:12.000+02:00","lvl":"{lvl}","target":"desk_app::tv_fix","msg":"{msg}","port":9223}}"#
        )
    }

    fn ctx() -> BugContext {
        let mut excerpt: Vec<String> = (0..30)
            .map(|i| line("INFO", &format!("step {i}")))
            .collect();
        excerpt[5] = line("WARN", "tradingview: the port did not answer");
        excerpt[20] = line("ERROR", "tv_fix: deep probe silent");
        BugContext {
            title_hint: "tvfix.fail.port_silent".into(),
            steps: vec![
                ("tvfix.step.probe".into(), StepOutcome::Failed),
                ("tvfix.step.launch_shell".into(), StepOutcome::Failed),
                ("tvfix.step.deep_probe".into(), StepOutcome::Failed),
            ],
            journal_excerpt: excerpt,
            version: "0.4.0".into(),
            os: "Windows 11 (26100)".into(),
        }
    }

    #[test]
    fn the_draft_reads_at_a_glance() {
        let (subject, body) = draft_from(&ctx());
        assert_eq!(
            subject,
            "Strategy Desk 0.4.0 · TradingView: порт не ответил"
        );
        assert!(
            body.starts_with("Что случилось: TradingView: порт не ответил.\n"),
            "{body}"
        );
        assert!(body.contains("- Проверка порта: не получилось\n"));
        assert!(body.contains("- Долгая проверка порта: не получилось\n"));
        assert!(body.contains("Версия: 0.4.0. Система: Windows 11 (26100)."));
        let journal: Vec<&str> = body
            .split("Главное из журнала:\n")
            .nth(1)
            .unwrap()
            .lines()
            .collect();
        assert_eq!(journal.len(), 10);
        assert!(journal
            .iter()
            .any(|l| l.contains("WARN tradingview: the port did not answer")));
        assert!(journal
            .iter()
            .any(|l| l.contains("ERROR tv_fix: deep probe silent")));
        assert!(journal[0].starts_with("09:30:12 "), "{}", journal[0]);
        assert!(
            journal.last().unwrap().contains("step 29"),
            "the newest last"
        );
        let (s, b) = draft_from(&BugContext::default());
        assert!(s.ends_with("· сообщение об ошибке"));
        assert!(!b.contains("Что пробовали"));
    }

    #[test]
    fn checks_before_anything_is_read() {
        let ok = BugReport {
            subject: "x".into(),
            ..BugReport::default()
        };
        assert_eq!(check(&ok), Ok(()));
        let k = |r: BugReport| check(&r).unwrap_err().key;
        assert_eq!(k(BugReport::default()), "report.error.subject_empty");
        assert_eq!(
            k(BugReport {
                subject: "я".repeat(201),
                ..ok.clone()
            }),
            "report.error.too_long"
        );
        assert_eq!(
            k(BugReport {
                reply_to: Some("not an address".into()),
                ..ok.clone()
            }),
            "report.error.reply_to"
        );
        assert_eq!(
            check(&BugReport {
                reply_to: Some("  ".into()),
                ..ok.clone()
            }),
            Ok(()),
            "blank = none"
        );
        assert_eq!(
            k(BugReport {
                screenshots: (0..6).map(|i| PathBuf::from(format!("{i}.png"))).collect(),
                ..ok.clone()
            }),
            "report.error.too_many_files"
        );
        assert_eq!(
            k(BugReport {
                screenshots: vec!["a.gif".into()],
                ..ok.clone()
            }),
            "report.error.bad_type"
        );
        for good in ["a.PNG", "b.jpg", "c.jpeg", "d.webp"] {
            assert!(content_type(Path::new(good)).is_some(), "{good}");
        }
        assert!(email_ok("owner@example.com") && !email_ok("a@b") && !email_ok("a b@c.d"));
    }

    #[test]
    fn a_screenshot_over_5_mb_is_refused_and_the_total_is_capped() {
        let d = tempfile::tempdir().unwrap();
        let big = d.path().join("big.png");
        std::fs::write(&big, vec![0u8; MAX_SHOT_BYTES as usize + 1]).unwrap();
        let r = BugReport {
            subject: "s".into(),
            screenshots: vec![big],
            ..BugReport::default()
        };
        assert_eq!(
            parts(&r, "v", "os").unwrap_err().key,
            "report.error.file_too_large"
        );
        let missing = BugReport {
            subject: "s".into(),
            screenshots: vec![d.path().join("gone.png")],
            ..BugReport::default()
        };
        assert_eq!(
            parts(&missing, "v", "os").unwrap_err().key,
            "report.error.read"
        );
        // Four files of 4.9 MB each: each fine, together over 18 MB.
        let shots: Vec<PathBuf> = (0..4)
            .map(|i| {
                let p = d.path().join(format!("{i}.jpg"));
                std::fs::write(&p, vec![1u8; 4_900_000]).unwrap();
                p
            })
            .collect();
        let r = BugReport {
            subject: "s".into(),
            screenshots: shots,
            ..BugReport::default()
        };
        assert_eq!(
            parts(&r, "v", "os").unwrap_err().key,
            "report.error.too_large"
        );
    }

    /// A tiny RFC 7578 reader for the tests: (name, filename, content type, data).
    #[allow(clippy::type_complexity)]
    fn read_multipart(
        body: &[u8],
        boundary: &str,
    ) -> Vec<(String, Option<String>, String, Vec<u8>)> {
        let sep = format!("--{boundary}");
        let text = body;
        let mut out = Vec::new();
        let mut pos = 0;
        let find = |hay: &[u8], needle: &[u8], from: usize| {
            hay[from..]
                .windows(needle.len())
                .position(|w| w == needle)
                .map(|i| i + from)
        };
        while let Some(start) = find(text, sep.as_bytes(), pos) {
            let after = start + sep.len();
            if text[after..].starts_with(b"--") {
                break;
            }
            let head_end = find(text, b"\r\n\r\n", after).unwrap();
            let head = String::from_utf8_lossy(&text[after + 2..head_end]).into_owned();
            let next = find(text, format!("\r\n{sep}").as_bytes(), head_end).unwrap();
            let data = text[head_end + 4..next].to_vec();
            let attr = |k: &str| {
                head.split(&format!("{k}=\""))
                    .nth(1)
                    .map(|r| r.split('"').next().unwrap_or("").to_string())
            };
            let ctype = head
                .lines()
                .find_map(|l| l.strip_prefix("Content-Type: "))
                .unwrap_or("")
                .to_string();
            out.push((attr("name").unwrap(), attr("filename"), ctype, data));
            pos = next + 2;
        }
        out
    }

    #[test]
    fn the_multipart_body_round_trips() {
        let parts = vec![
            Part::field("subject", "Тема \"в кавычках\""),
            Part::file(
                "screenshot",
                "экран.png",
                "image/png",
                vec![0, 1, 2, 255, 13, 10],
            ),
        ];
        let b = boundary(&parts, 7);
        assert_eq!(b, "----strategy-desk-0000000000000007");
        let body = multipart(&b, &parts);
        assert!(body.ends_with(format!("--{b}--\r\n").as_bytes()));
        let back = read_multipart(&body, &b);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].0, "subject");
        assert_eq!(back[0].3, "Тема \"в кавычках\"".as_bytes());
        assert_eq!(back[0].2, "text/plain; charset=utf-8");
        assert_eq!(back[1].1.as_deref(), Some("экран.png"));
        assert_eq!(back[1].2, "image/png");
        assert_eq!(back[1].3, vec![0, 1, 2, 255, 13, 10]);
        // A part that contains the first boundary gets another one.
        let tricky = vec![Part::field("body", "----strategy-desk-0000000000000007")];
        assert_ne!(boundary(&tricky, 7), b);
    }

    #[test]
    fn the_journal_part_is_redacted_again_and_capped() {
        let d = tempfile::tempdir().unwrap();
        let cur = d.path().join("app-2026-11-30_09-00-00-2.jsonl");
        let prev = d.path().join("app-2026-11-29_09-00-00-1.jsonl");
        // Written before the secret was known to the redactor.
        std::fs::write(
            &cur,
            format!(
                "{}\n{}\n",
                line("INFO", "a"),
                line("WARN", &format!("cookie {FAKE_SESSION}"))
            ),
        )
        .unwrap();
        let filler = line("INFO", &"x".repeat(900));
        let big: String = std::iter::repeat_n(filler.as_str(), 3000)
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&prev, big).unwrap();
        crate::journal::set_secrets(&[FAKE_SESSION]);
        let j = journal_attachment(Some(&cur), Some(&prev));
        let text = String::from_utf8(j.clone()).unwrap();
        assert!(
            !text.contains(FAKE_SESSION),
            "the sessionid in the journal part"
        );
        assert!(text.contains("cookie ***"));
        assert!(j.len() as u64 <= MAX_JOURNAL_BYTES, "{}", j.len());
        assert!(text.contains("report: previous session"));
        assert!(
            text.trim_end().ends_with(&line("WARN", "cookie ***")),
            "the current session last, whole"
        );
        for l in text.lines() {
            serde_json::from_str::<serde_json::Value>(l).expect("whole lines only");
        }
        assert!(journal_attachment(None, None).is_empty());
    }

    #[test]
    fn send_posts_one_multipart_and_reads_the_id() {
        let http = FakeHttp::default();
        let url = "https://relay.example/report";
        http.route(&format!("POST {url}"), Ok(br#"{"id":"rep_42"}"#.to_vec()));
        let r = BugReport {
            subject: "Тест".into(),
            body: format!("текст с {FAKE_SESSION}"),
            reply_to: Some("owner@example.com".into()),
            context: Some(ctx()),
            ..BugReport::default()
        };
        crate::journal::set_secrets(&[FAKE_SESSION]);
        assert_eq!(send(&http, Some(url), &r), Ok("rep_42".into()));
        let posts = http.posts.lock().unwrap().clone();
        assert_eq!(posts.len(), 1);
        let (u, headers, body) = &posts[0];
        assert_eq!(u, url);
        let h = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(h("X-Desk-Version"), Some(crate::update::current_version()));
        let ct = h("Content-Type").unwrap();
        let b = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
        let back = read_multipart(body, b);
        let names: Vec<&str> = back.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(
            names,
            ["subject", "body", "version", "os", "reply_to", "context"]
        );
        let ctx_back: BugContext = serde_json::from_slice(&back[5].3).unwrap();
        assert_eq!(ctx_back.title_hint, "tvfix.fail.port_silent");
        // The owner's text goes as written, except a known secret.
        assert_eq!(String::from_utf8_lossy(&back[1].3), "текст с ***");
        assert!(!body
            .windows(FAKE_SESSION.len())
            .any(|w| w == FAKE_SESSION.as_bytes()));
        assert_eq!(
            send(&http, None, &r).unwrap_err().key,
            "report.error.not_configured"
        );
        http.route(&format!("POST {url}"), Err(FetchError::Status(429)));
        assert_eq!(
            send(&http, Some(url), &r).unwrap_err().key,
            "report.error.rate_limited"
        );
        http.route(&format!("POST {url}"), Err(FetchError::Status(500)));
        let e = send(&http, Some(url), &r).unwrap_err();
        assert_eq!((e.key, e.detail.as_str()), ("report.error.server", "500"));
        http.route(
            &format!("POST {url}"),
            Err(FetchError::Network("down".into())),
        );
        assert_eq!(
            send(&http, Some(url), &r).unwrap_err().key,
            "fetch.error.network"
        );
    }

    #[test]
    fn save_writes_a_zip_with_the_report_and_the_screenshots() {
        let d = tempfile::tempdir().unwrap();
        let shot = d.path().join("экран.png");
        std::fs::write(&shot, [137, 80, 78, 71]).unwrap();
        let to = d.path().join("report.zip");
        let r = BugReport {
            subject: "Тема".into(),
            body: "Текст".into(),
            screenshots: vec![shot],
            context: Some(ctx()),
            ..BugReport::default()
        };
        save(&r, &to).unwrap();
        let z = std::fs::read(&to).unwrap();
        let txt = crate::fetch::zip_member(&z, "report.txt").unwrap();
        let txt = String::from_utf8(txt).unwrap();
        assert!(txt.starts_with("Тема\n\nТекст\n"), "{txt}");
        assert_eq!(
            crate::fetch::zip_member(&z, "screenshots/1-экран.png").unwrap(),
            vec![137, 80, 78, 71]
        );
        assert!(crate::fetch::zip_member(&z, "context.json").is_ok());
        assert!(!d.path().join("report.zip.part").exists());
    }

    /// The request the Worker's test parses (relay/bug-report/sample.multipart):
    /// the same bytes on both sides, so a change to either is caught.
    fn sample_parts() -> Vec<Part> {
        vec![
            Part::field(
                "subject",
                "Strategy Desk 0.4.0 · TradingView: порт не ответил",
            ),
            Part::field("body", "Что случилось: порт не ответил.\nСтрока два."),
            Part::field("version", "0.4.0"),
            Part::field("os", "Windows 11 (26100)"),
            Part::field("reply_to", "trader@example.com"),
            Part::field(
                "context",
                r#"{"title_hint":"tvfix.fail.port_silent","steps":[["tvfix.step.probe","failed"]],"journal_excerpt":[],"version":"0.4.0","os":"Windows 11 (26100)"}"#,
            ),
            Part::file(
                "journal",
                "journal.jsonl",
                "application/x-ndjson",
                b"{\"msg\":\"session_start\"}\n".to_vec(),
            ),
            Part::file(
                "screenshot",
                "экран.png",
                "image/png",
                vec![137, 80, 78, 71, 13, 10, 26, 10, 0, 255],
            ),
        ]
    }

    #[test]
    fn the_worker_parses_what_the_desk_sends() {
        let parts = sample_parts();
        let body = multipart(&boundary(&parts, 0x5d), &parts);
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../relay/bug-report/sample.multipart"
        );
        if std::env::var_os("UPDATE_REPORT_SAMPLE").is_some() {
            std::fs::write(path, &body).unwrap();
        }
        let sample = std::fs::read(path).expect("relay/bug-report/sample.multipart");
        assert_eq!(body, sample, "the desk's multipart changed: UPDATE_REPORT_SAMPLE=1 and re-run node relay/bug-report/test.mjs");
    }

    #[test]
    fn this_build_names_a_relay_or_none() {
        // pins.toml names the owner's Worker (or "" in a build without one);
        // unit tests never see it, so no test can mail the owner.
        assert!(crate::pins::get("report_url").is_some(), "the key exists");
        assert_eq!(report_url(), None);
        assert!(!report_configured());
    }
}
