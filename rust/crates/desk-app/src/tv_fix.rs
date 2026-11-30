//! «Автоисправление TradingView» (CONTRACTS, 0.4.0): the ladder's I/O half.
//! [`desk_core::tv_fix::decide`] says what to do next; this module does it,
//! records the answer in the [`Memo`] and reports every step to the app
//! (and the journal, target `desk_app::tv_fix`). TradingView is closed only
//! after the owner answered yes to the question the view shows.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use desk_core::tv_fix::{
    decide, inspect_processes, parse_port_owner, pick_free_port, Action, Inspect, Launch, Memo,
    Outcome, Probe, Question, StepOutcome, CLOSE_SCRIPT, FORCE_SCRIPT,
};
use tokio::sync::mpsc;

use crate::report::BugContext;
use crate::status::{cdp_probe, tv_running};
use crate::tv_launch;

/// Where TradingView Desktop is downloaded (b): the UI offers `OpenUrl` with it.
pub const TV_DESKTOP_URL: &str = "https://www.tradingview.com/desktop/";

const PROBE: Duration = Duration::from_secs(3);
const DEEP_PROBE: Duration = Duration::from_secs(10);
const LAUNCH_WAIT: Duration = Duration::from_secs(40);
const CLOSE_WAIT: Duration = Duration::from_secs(15);
const FORCE_WAIT: Duration = Duration::from_secs(5);
/// How much of a raw answer goes into the journal.
const RAW_DUMP: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TvFixView {
    pub state: TvFixState,
    pub steps: Vec<(String, StepOutcome)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TvFixState {
    #[default]
    Idle,
    Running {
        step: String,
    },
    NeedsConfirm {
        question_key: String,
        vars: Vec<(String, String)>,
    },
    Fixed {
        how_key: String,
        vars: Vec<(String, String)>,
    },
    Failed {
        summary_key: String,
        vars: Vec<(String, String)>,
        report: BugContext,
    },
}

impl TvFixState {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            TvFixState::Running { .. } | TvFixState::NeedsConfirm { .. }
        )
    }
}

/// What the ladder tells the app.
#[derive(Debug)]
pub enum TvFixEvent {
    View(TvFixView),
    /// c: save `settings.cdp_port`.
    SetPort(u16),
}

pub type Report = Arc<dyn Fn(TvFixEvent) + Send + Sync>;

/// The ladder, from the first probe to Fixed / Failed. `answers` carries the
/// owner's yes / no; a closed channel is a no.
pub async fn run(
    port: u16,
    configured_exe: String,
    mut answers: mpsc::UnboundedReceiver<bool>,
    report: Report,
) {
    let mut m = Memo::new(port);
    let mut view = TvFixView::default();
    let mut exe: Option<PathBuf> = None;
    tracing::info!(port, "tv_fix: start");
    loop {
        let action = decide(&m);
        let step = action.step_key().to_string();
        match action {
            Action::Done(outcome) => {
                view.state = match outcome {
                    Outcome::Fixed { how_key, vars } => {
                        tracing::info!(how = how_key, vars = ?vars, port = m.port(), "tv_fix: fixed");
                        TvFixState::Fixed {
                            how_key: how_key.into(),
                            vars,
                        }
                    }
                    Outcome::Failed { summary_key, vars } => {
                        tracing::error!(summary = summary_key, vars = ?vars, memo = ?m, "tv_fix: failed");
                        let ctx = tokio::task::spawn_blocking({
                            let steps = view.steps.clone();
                            move || BugContext::now(summary_key, steps)
                        })
                        .await
                        .unwrap_or_default();
                        TvFixState::Failed {
                            summary_key: summary_key.into(),
                            vars,
                            report: ctx,
                        }
                    }
                };
                report(TvFixEvent::View(view));
                return;
            }
            Action::Ask(q) => {
                view.state = TvFixState::NeedsConfirm {
                    question_key: q.key().into(),
                    vars: vec![("port".into(), m.port().to_string())],
                };
                report(TvFixEvent::View(view.clone()));
                tracing::info!(question = q.key(), "tv_fix: asking the owner");
                let yes = answers.recv().await.unwrap_or(false);
                tracing::info!(question = q.key(), yes, "tv_fix: the owner answered");
                if !yes {
                    view.steps.push((step, StepOutcome::Skipped));
                }
                match q {
                    Question::Restart => m.close_yes = Some(yes),
                    Question::Force => m.force_yes = Some(yes),
                    Question::RestartDirect => m.direct_yes = Some(yes),
                }
            }
            other => {
                view.state = TvFixState::Running { step: step.clone() };
                report(TvFixEvent::View(view.clone()));
                let ok = perform(&other, &mut m, &mut exe, &configured_exe, &report).await;
                tracing::info!(step = %step, ok, "tv_fix: step done");
                view.steps.push((
                    step,
                    if ok {
                        StepOutcome::Ok
                    } else {
                        StepOutcome::Failed
                    },
                ));
            }
        }
    }
}

/// Do one action, record its fact. Returns the step's outcome for the list.
async fn perform(
    a: &Action,
    m: &mut Memo,
    exe: &mut Option<PathBuf>,
    configured: &str,
    report: &Report,
) -> bool {
    let port = m.port();
    match a {
        Action::Probe => {
            let p = cdp_probe(port, PROBE).await;
            let probe = Probe {
                tradingview: p.up && p.tradingview,
                other: p.up && !p.tradingview,
            };
            tracing::info!(port, up = p.up, tradingview = p.tradingview, browser = %p.browser, "tv_fix: probe");
            m.probe = Some(probe);
            probe.tradingview
        }
        Action::FindExe => {
            *exe = tv_launch::find_exe(configured).await;
            tracing::info!(exe = ?exe, configured, "tv_fix: exe");
            m.exe_found = Some(exe.is_some());
            exe.is_some()
        }
        Action::Inspect => {
            m.inspect = Some(inspect(port).await);
            true
        }
        Action::PickPort => {
            let free = pick_free_port(m.port, port_free);
            tracing::info!(from = m.port, to = ?free, "tv_fix: port taken by another program, picking a free one");
            if let Some(p) = free {
                report(TvFixEvent::SetPort(p));
            }
            m.new_port = Some(free);
            free.is_some()
        }
        Action::CloseGraceful => {
            let gone = close(CLOSE_SCRIPT, CLOSE_WAIT).await;
            tracing::info!(
                gone,
                wait_s = CLOSE_WAIT.as_secs(),
                "tv_fix: graceful close"
            );
            m.closed = Some(gone);
            gone
        }
        Action::CloseForce => {
            let gone = close(FORCE_SCRIPT, FORCE_WAIT).await;
            tracing::warn!(gone, "tv_fix: forced close");
            m.force_closed = Some(gone);
            gone
        }
        Action::LaunchShell => {
            let Some(e) = exe.clone() else {
                m.shell = Some(Launch::default());
                return false;
            };
            if let Err(err) = tv_launch::start(&e, port) {
                tracing::error!(exe = %e.display(), error = %err, "tv_fix: shell start failed");
            } else {
                tracing::info!(exe = %e.display(), port, "tv_fix: started through the shell");
            }
            let answered = wait_port(port).await;
            let after = inspect(port).await;
            m.shell = Some(Launch { answered, after });
            answered
        }
        Action::DeepProbe => {
            let ok = deep_probe(port).await;
            m.deep = Some(ok);
            ok
        }
        Action::LaunchDirect { close_first } => {
            if *close_first {
                let gone =
                    close(CLOSE_SCRIPT, CLOSE_WAIT).await || close(FORCE_SCRIPT, FORCE_WAIT).await;
                tracing::info!(
                    gone,
                    "tv_fix: closed the flagless copy before the direct start"
                );
            }
            let Some(e) = exe.clone() else {
                m.direct = Some(false);
                return false;
            };
            match tv_launch::start_direct(&e, port) {
                Ok(c) => tracing::info!(pid = c.id(), "tv_fix: started directly"),
                Err(err) => tracing::error!(error = %err, "tv_fix: direct start failed"),
            }
            let ok = wait_port(port).await;
            let after = inspect(port).await;
            tracing::info!(ok, after = ?after, "tv_fix: after the direct start");
            m.direct = Some(ok);
            ok
        }
        Action::Ask(_) | Action::Done(_) => true,
    }
}

/// The processes and the port's owner, in the journal too.
async fn inspect(port: u16) -> Inspect {
    let procs = tokio::task::spawn_blocking(tv_launch::tv_process_list)
        .await
        .unwrap_or_default();
    let (tv_running, main_flag_port) = inspect_processes(&procs);
    let owner_line = tv_launch::port_owner(port).await;
    let owner = owner_line
        .as_deref()
        .and_then(|s| s.lines().find_map(parse_port_owner));
    tracing::info!(
        port,
        tv_running,
        main_flag_port = ?main_flag_port,
        owner = owner_line.as_deref().unwrap_or(""),
        processes = ?procs.iter().map(|(pid, c)| format!("{pid} {c}")).collect::<Vec<_>>(),
        "tv_fix: inspect"
    );
    Inspect {
        tv_running,
        main_flag_port,
        owner,
    }
}

/// Nobody listens on the port (a bind on loopback succeeds).
pub fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Run a close script, then wait up to `wait` for TradingView to be gone.
async fn close(script: &str, wait: Duration) -> bool {
    if cfg!(windows) {
        let _ = crate::status::output(
            std::path::Path::new("powershell"),
            &["-NoProfile", "-NonInteractive", "-Command", script],
            Duration::from_secs(20),
        )
        .await;
    }
    let until = tokio::time::Instant::now() + wait;
    loop {
        let running = tokio::task::spawn_blocking(tv_running)
            .await
            .unwrap_or(true);
        if !running {
            return true;
        }
        if tokio::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Probe every second (3 s each) for [`LAUNCH_WAIT`].
async fn wait_port(port: u16) -> bool {
    let until = tokio::time::Instant::now() + LAUNCH_WAIT;
    while tokio::time::Instant::now() < until {
        if cdp_probe(port, PROBE).await.up {
            return true;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

/// e': one 10 s request; the raw answer (status line, headers, the start of
/// the body: ≤ 2 KB) into the journal, whatever it is.
async fn deep_probe(port: u16) -> bool {
    let raw = raw_get(port, "/json/version", DEEP_PROBE).await;
    let shown = String::from_utf8_lossy(&raw[..raw.len().min(RAW_DUMP)]).into_owned();
    let ok = raw.starts_with(b"HTTP/1.1 200") || raw.starts_with(b"HTTP/1.0 200");
    if ok {
        tracing::info!(port, bytes = raw.len(), raw = %shown, "tv_fix: deep probe answered");
    } else {
        tracing::error!(port, bytes = raw.len(), raw = %shown, "tv_fix: deep probe got no usable answer");
    }
    ok
}

/// Whatever comes back in `timeout` (or until 2 KB): never more.
pub async fn raw_get(port: u16, path: &str, timeout: Duration) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fut = async {
        let mut buf = Vec::new();
        let Ok(mut s) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else {
            return b"(connect refused)".to_vec();
        };
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: strategy-desk\r\nConnection: close\r\n\r\n"
        );
        if s.write_all(req.as_bytes()).await.is_err() {
            return b"(write failed)".to_vec();
        }
        let mut chunk = [0u8; 1024];
        while buf.len() < RAW_DUMP {
            match s.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        buf
    };
    tokio::time::timeout(timeout, fut)
        .await
        .unwrap_or_else(|_| b"(timeout: no answer within the deep probe's time)".to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CDP endpoint that answers like TradingView: the ladder stops at a.
    #[tokio::test]
    async fn a_port_that_already_answers_is_fixed_at_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /json/list") {
                        r#"[{"type":"page","url":"https://www.tradingview.com/chart/x/","title":"DAX — TradingView"}]"#
                    } else {
                        r#"{"Browser":"Chrome/140","User-Agent":"TradingView/3.5.1"}"#
                    };
                    let _ = s
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        let views = Arc::new(std::sync::Mutex::new(Vec::new()));
        let v2 = Arc::clone(&views);
        let report: Report = Arc::new(move |e| {
            if let TvFixEvent::View(v) = e {
                v2.lock().unwrap().push(v);
            }
        });
        let (_tx, rx) = mpsc::unbounded_channel();
        run(port, String::new(), rx, report).await;
        let views = views.lock().unwrap().clone();
        let last = views.last().unwrap();
        assert_eq!(
            last.state,
            TvFixState::Fixed {
                how_key: "tvfix.how.already".into(),
                vars: Vec::new()
            }
        );
        assert_eq!(
            last.steps,
            vec![("tvfix.step.probe".to_string(), StepOutcome::Ok)]
        );
        assert!(
            matches!(views[0].state, TvFixState::Running { ref step } if step == "tvfix.step.probe")
        );
        // The deep probe's raw reader on the same endpoint.
        let raw = raw_get(port, "/json/version", Duration::from_secs(3)).await;
        assert!(raw.starts_with(b"HTTP/1.1 200 OK"));
    }

    #[test]
    fn a_bound_port_is_not_free() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        assert!(!port_free(p));
        drop(l);
        assert!(port_free(p));
    }

    #[test]
    fn busy_states() {
        assert!(TvFixState::Running { step: "x".into() }.busy());
        assert!(!TvFixState::Idle.busy());
    }
}
