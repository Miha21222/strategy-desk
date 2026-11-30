//! «Автоисправление TradingView» (CONTRACTS, 0.4.0): the decision table of
//! the ladder. desk-app gathers facts into a [`Memo`] and performs the
//! [`Action`] that [`decide`] names, then asks again; nothing here touches a
//! process, a port or a file.
//!
//! The one rule above all: TradingView is closed only after the owner said
//! yes ([`Question::Restart`], then [`Question::Force`] for a forced close,
//! [`Question::RestartDirect`] before the last resort).

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// Where a free debugging port is looked for (c).
pub const PORT_RANGE: RangeInclusive<u16> = 9222..=9240;

/// The flag TradingView must be started with.
pub const FLAG: &str = "--remote-debugging-port=";

/// How a step ended, for the list the owner sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    Ok,
    Failed,
    Skipped,
}

/// What the first probe heard on the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Probe {
    /// TradingView answered (CDP up, a TradingView target).
    pub tradingview: bool,
    /// Something answered CDP, and it is not TradingView.
    pub other: bool,
}

/// Who listens on the port, as the OS says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortOwner {
    pub pid: u32,
    pub name: String,
    pub is_tv: bool,
}

/// TradingView's processes and the port's owner.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inspect {
    pub tv_running: bool,
    /// The port in the main process's flag (`None` = no flag, or no main process).
    pub main_flag_port: Option<u16>,
    /// `None` = nobody listens, or the OS could not say (non-Windows).
    pub owner: Option<PortOwner>,
}

/// After a launch: did the port answer, and what runs now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Launch {
    pub answered: bool,
    pub after: Inspect,
}

/// Everything learned so far. `None` = not asked / not done yet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Memo {
    /// `settings.cdp_port` when the ladder started.
    pub port: u16,
    pub probe: Option<Probe>,
    pub exe_found: Option<bool>,
    pub inspect: Option<Inspect>,
    /// c: `Some(None)` = no free port in [`PORT_RANGE`].
    pub new_port: Option<Option<u16>>,
    pub close_yes: Option<bool>,
    /// The graceful close worked (TradingView gone within 15 s).
    pub closed: Option<bool>,
    pub force_yes: Option<bool>,
    pub force_closed: Option<bool>,
    pub shell: Option<Launch>,
    /// e': the 10 s probe answered.
    pub deep: Option<bool>,
    pub direct_yes: Option<bool>,
    /// f: the port answered after the direct start.
    pub direct: Option<bool>,
}

impl Memo {
    pub fn new(port: u16) -> Self {
        Memo {
            port,
            ..Memo::default()
        }
    }

    /// The port the ladder works with (after a switch in c).
    pub fn port(&self) -> u16 {
        self.new_port.flatten().unwrap_or(self.port)
    }
}

/// A question for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// «Закрыть TradingView и открыть заново с портом? Вкладки и разметка сохранятся».
    Restart,
    /// «TradingView не закрылся за 15 секунд. Закрыть принудительно?».
    Force,
    /// «TradingView открылся без порта. Закрыть его и запустить другим способом?».
    RestartDirect,
}

impl Question {
    pub fn key(self) -> &'static str {
        match self {
            Question::Restart => "tvfix.ask.restart",
            Question::Force => "tvfix.ask.force",
            Question::RestartDirect => "tvfix.ask.restart_direct",
        }
    }
}

/// How the ladder ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Fixed {
        how_key: &'static str,
        vars: Vec<(String, String)>,
    },
    Failed {
        summary_key: &'static str,
        vars: Vec<(String, String)>,
    },
}

/// What desk-app does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// a: `cdp_probe`, 3 s.
    Probe,
    /// b: TradingView.exe.
    FindExe,
    /// Processes and the port's owner.
    Inspect,
    /// c: the first free port in [`PORT_RANGE`], saved to the settings.
    PickPort,
    Ask(Question),
    /// d: `CloseMainWindow`, wait ≤ 15 s.
    CloseGraceful,
    /// d': `Stop-Process -Force`.
    CloseForce,
    /// e: through the shell, wait 40 s.
    LaunchShell,
    /// e': one 10 s probe and a raw dump into the journal.
    DeepProbe,
    /// f: CreateProcess (the old way); close the flagless copy first (the
    /// owner said yes to [`Question::RestartDirect`]).
    LaunchDirect {
        close_first: bool,
    },
    Done(Outcome),
}

impl Action {
    /// The step the owner sees while this runs (`tvfix.step.*`).
    pub fn step_key(&self) -> &'static str {
        match self {
            Action::Probe => "tvfix.step.probe",
            Action::FindExe => "tvfix.step.find_exe",
            Action::Inspect => "tvfix.step.inspect",
            Action::PickPort => "tvfix.step.pick_port",
            Action::Ask(Question::Restart) | Action::CloseGraceful => "tvfix.step.close",
            Action::Ask(Question::Force) | Action::CloseForce => "tvfix.step.force_close",
            Action::Ask(Question::RestartDirect) | Action::LaunchDirect { .. } => {
                "tvfix.step.launch_direct"
            }
            Action::LaunchShell => "tvfix.step.launch_shell",
            Action::DeepProbe => "tvfix.step.deep_probe",
            Action::Done(_) => "",
        }
    }
}

fn fixed(how_key: &'static str) -> Action {
    Action::Done(Outcome::Fixed {
        how_key,
        vars: Vec::new(),
    })
}

fn failed(summary_key: &'static str, vars: Vec<(String, String)>) -> Action {
    Action::Done(Outcome::Failed { summary_key, vars })
}

fn port_var(p: u16) -> Vec<(String, String)> {
    vec![("port".into(), p.to_string())]
}

/// The ladder (CONTRACTS «Автоисправление TradingView», steps a–f).
pub fn decide(m: &Memo) -> Action {
    // a
    let Some(probe) = m.probe else {
        return Action::Probe;
    };
    if probe.tradingview {
        return fixed("tvfix.how.already");
    }
    // b
    match m.exe_found {
        None => return Action::FindExe,
        Some(false) => return failed("tvfix.fail.no_exe", Vec::new()),
        Some(true) => {}
    }
    let Some(ins) = m.inspect.as_ref() else {
        return Action::Inspect;
    };
    // c: the port belongs to somebody else
    let taken = probe.other || ins.owner.as_ref().is_some_and(|o| !o.is_tv);
    if taken {
        match m.new_port {
            None => return Action::PickPort,
            Some(None) => return failed("tvfix.fail.no_free_port", Vec::new()),
            Some(Some(_)) => {}
        }
    }
    let port = m.port();
    // d: TradingView runs without the flag for this port
    if ins.tv_running && ins.main_flag_port != Some(port) {
        match m.close_yes {
            None => return Action::Ask(Question::Restart),
            Some(false) => return failed("tvfix.fail.declined", Vec::new()),
            Some(true) => {}
        }
        match m.closed {
            None => return Action::CloseGraceful,
            Some(true) => {}
            Some(false) => {
                match m.force_yes {
                    None => return Action::Ask(Question::Force),
                    Some(false) => return failed("tvfix.fail.declined", Vec::new()),
                    Some(true) => {}
                }
                match m.force_closed {
                    None => return Action::CloseForce,
                    Some(false) => return failed("tvfix.fail.cannot_close", Vec::new()),
                    Some(true) => {}
                }
            }
        }
    } else if ins.tv_running && m.shell.is_none() {
        // Running WITH the flag, and the probe was silent: e' at once.
        return deep(m, port);
    }
    // e
    let Some(launch) = m.shell.as_ref() else {
        return Action::LaunchShell;
    };
    if launch.answered {
        return if m.new_port.flatten().is_some() {
            Action::Done(Outcome::Fixed {
                how_key: "tvfix.how.port_switched",
                vars: port_var(port),
            })
        } else {
            fixed("tvfix.how.started")
        };
    }
    let after = &launch.after;
    if after.main_flag_port == Some(port) {
        if let Some(o) = after.owner.as_ref().filter(|o| !o.is_tv) {
            let mut vars = port_var(port);
            vars.push(("owner".into(), format!("{} (pid {})", o.name, o.pid)));
            return failed("tvfix.fail.port_taken", vars);
        }
        return deep(m, port);
    }
    // f: the shell launch never brought the flag
    if after.tv_running {
        match m.direct_yes {
            None => return Action::Ask(Question::RestartDirect),
            Some(false) => return failed("tvfix.fail.declined", Vec::new()),
            Some(true) => {}
        }
    }
    match m.direct {
        None => Action::LaunchDirect {
            close_first: after.tv_running,
        },
        Some(true) => fixed("tvfix.how.direct"),
        Some(false) => failed("tvfix.fail.no_flag", Vec::new()),
    }
}

fn deep(m: &Memo, port: u16) -> Action {
    match m.deep {
        None => Action::DeepProbe,
        Some(true) => fixed("tvfix.how.slow"),
        Some(false) => failed("tvfix.fail.port_silent", port_var(port)),
    }
}

// ------------------------------------------------------------ fact parsing

/// The port in a command line's `--remote-debugging-port=N`.
pub fn flag_port(cmdline: &str) -> Option<u16> {
    let i = cmdline.find(FLAG)? + FLAG.len();
    let digits: String = cmdline[i..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// From TradingView's processes (pid, command line): is it running, and the
/// main process's flag port. The main process is the one WITHOUT `--type=`
/// (Chromium's renderers, GPU and utility children all carry one).
pub fn inspect_processes(procs: &[(u32, String)]) -> (bool, Option<u16>) {
    let main = procs.iter().find(|(_, c)| !c.contains("--type="));
    (!procs.is_empty(), main.and_then(|(_, c)| flag_port(c)))
}

/// One line of the port-owner query: `127.0.0.1:9223 pid 4242 TradingView`.
pub fn parse_port_owner(line: &str) -> Option<PortOwner> {
    let mut it = line.split_whitespace();
    let _addr = it.next()?;
    (it.next()? == "pid").then_some(())?;
    let pid: u32 = it.next()?.parse().ok()?;
    let name = it.collect::<Vec<_>>().join(" ");
    let is_tv = name.eq_ignore_ascii_case("tradingview");
    Some(PortOwner { pid, name, is_tv })
}

/// c: the first port of [`PORT_RANGE`] other than `current` that `is_free` accepts.
pub fn pick_free_port(current: u16, is_free: impl Fn(u16) -> bool) -> Option<u16> {
    PORT_RANGE.filter(|p| *p != current).find(|p| is_free(*p))
}

/// d: ask every TradingView window to close (what the owner's own click on ×
/// does: TradingView saves its tabs and drawings). Never forces.
pub const CLOSE_SCRIPT: &str = "Get-Process -Name TradingView -ErrorAction SilentlyContinue | ForEach-Object { $null = $_.CloseMainWindow() }; exit 0";

/// d': the forced close, only after the second yes.
pub const FORCE_SCRIPT: &str =
    "Stop-Process -Name TradingView -Force -ErrorAction SilentlyContinue; exit 0";

#[cfg(test)]
mod tests {
    use super::*;

    const P: u16 = 9223;

    fn tv(pid: u32) -> PortOwner {
        PortOwner {
            pid,
            name: "TradingView".into(),
            is_tv: true,
        }
    }

    fn other() -> PortOwner {
        PortOwner {
            pid: 77,
            name: "msedgewebview2".into(),
            is_tv: false,
        }
    }

    fn silent() -> Memo {
        Memo {
            probe: Some(Probe::default()),
            exe_found: Some(true),
            ..Memo::new(P)
        }
    }

    fn running_flagless() -> Memo {
        Memo {
            inspect: Some(Inspect {
                tv_running: true,
                main_flag_port: None,
                owner: None,
            }),
            ..silent()
        }
    }

    fn not_running() -> Memo {
        Memo {
            inspect: Some(Inspect::default()),
            ..silent()
        }
    }

    fn done_key(a: Action) -> &'static str {
        match a {
            Action::Done(Outcome::Fixed { how_key, .. }) => how_key,
            Action::Done(Outcome::Failed { summary_key, .. }) => summary_key,
            other => panic!("not done: {other:?}"),
        }
    }

    #[test]
    fn a_and_b_probe_first_then_the_exe() {
        assert_eq!(decide(&Memo::new(P)), Action::Probe);
        let up = Memo {
            probe: Some(Probe {
                tradingview: true,
                other: false,
            }),
            ..Memo::new(P)
        };
        assert_eq!(done_key(decide(&up)), "tvfix.how.already");
        let m = Memo {
            probe: Some(Probe::default()),
            ..Memo::new(P)
        };
        assert_eq!(decide(&m), Action::FindExe);
        let m = Memo {
            exe_found: Some(false),
            ..m
        };
        assert_eq!(done_key(decide(&m)), "tvfix.fail.no_exe");
        assert_eq!(decide(&silent()), Action::Inspect);
    }

    #[test]
    fn c_another_owner_switches_the_port_then_launches() {
        let mut m = Memo {
            inspect: Some(Inspect {
                tv_running: false,
                main_flag_port: None,
                owner: Some(other()),
            }),
            ..silent()
        };
        assert_eq!(decide(&m), Action::PickPort);
        // CDP answering as somebody else counts the same, even when the OS cannot say.
        let mut m2 = not_running();
        m2.probe = Some(Probe {
            tradingview: false,
            other: true,
        });
        assert_eq!(decide(&m2), Action::PickPort);
        m.new_port = Some(None);
        assert_eq!(done_key(decide(&m)), "tvfix.fail.no_free_port");
        m.new_port = Some(Some(9224));
        assert_eq!(m.port(), 9224);
        assert_eq!(decide(&m), Action::LaunchShell);
        m.shell = Some(Launch {
            answered: true,
            after: Inspect::default(),
        });
        assert_eq!(
            decide(&m),
            Action::Done(Outcome::Fixed {
                how_key: "tvfix.how.port_switched",
                vars: vec![("port".into(), "9224".into())]
            })
        );
    }

    #[test]
    fn d_a_flagless_tradingview_is_closed_only_after_yes() {
        let mut m = running_flagless();
        assert_eq!(decide(&m), Action::Ask(Question::Restart));
        m.close_yes = Some(false);
        assert_eq!(done_key(decide(&m)), "tvfix.fail.declined");
        m.close_yes = Some(true);
        assert_eq!(decide(&m), Action::CloseGraceful);
        m.closed = Some(true);
        assert_eq!(decide(&m), Action::LaunchShell);
        // Still alive after 15 s: a second question before any force.
        m.closed = Some(false);
        assert_eq!(decide(&m), Action::Ask(Question::Force));
        m.force_yes = Some(false);
        assert_eq!(done_key(decide(&m)), "tvfix.fail.declined");
        m.force_yes = Some(true);
        assert_eq!(decide(&m), Action::CloseForce);
        m.force_closed = Some(false);
        assert_eq!(done_key(decide(&m)), "tvfix.fail.cannot_close");
        m.force_closed = Some(true);
        assert_eq!(decide(&m), Action::LaunchShell);
        // A flag for another port is no flag for this one.
        let mut wrong = running_flagless();
        wrong.inspect.as_mut().unwrap().main_flag_port = Some(9222);
        assert_eq!(decide(&wrong), Action::Ask(Question::Restart));
        // After a port switch, the old flag does not count either.
        let mut switched = running_flagless();
        switched.inspect.as_mut().unwrap().main_flag_port = Some(P);
        switched.inspect.as_mut().unwrap().owner = Some(other());
        switched.new_port = Some(Some(9230));
        assert_eq!(decide(&switched), Action::Ask(Question::Restart));
    }

    #[test]
    fn e_shell_launch_and_the_deep_probe() {
        let mut m = not_running();
        assert_eq!(decide(&m), Action::LaunchShell);
        m.shell = Some(Launch {
            answered: true,
            after: Inspect::default(),
        });
        assert_eq!(done_key(decide(&m)), "tvfix.how.started");
        // Started WITH the flag, owns the port, silent: the 10 s probe.
        m.shell = Some(Launch {
            answered: false,
            after: Inspect {
                tv_running: true,
                main_flag_port: Some(P),
                owner: Some(tv(10)),
            },
        });
        assert_eq!(decide(&m), Action::DeepProbe);
        m.deep = Some(true);
        assert_eq!(done_key(decide(&m)), "tvfix.how.slow");
        m.deep = Some(false);
        assert_eq!(
            decide(&m),
            Action::Done(Outcome::Failed {
                summary_key: "tvfix.fail.port_silent",
                vars: vec![("port".into(), P.to_string())]
            })
        );
        // The flag is there, but somebody else grabbed the port meanwhile.
        m.shell.as_mut().unwrap().after.owner = Some(other());
        m.deep = None;
        assert_eq!(done_key(decide(&m)), "tvfix.fail.port_taken");
        // Already running with the flag before any launch: deep probe at once.
        let mut w = silent();
        w.inspect = Some(Inspect {
            tv_running: true,
            main_flag_port: Some(P),
            owner: Some(tv(10)),
        });
        assert_eq!(decide(&w), Action::DeepProbe);
        w.deep = Some(false);
        assert_eq!(done_key(decide(&w)), "tvfix.fail.port_silent");
    }

    #[test]
    fn f_no_flag_after_the_shell_tries_the_direct_start_once() {
        let mut m = not_running();
        m.shell = Some(Launch {
            answered: false,
            after: Inspect::default(),
        });
        // Nothing runs: the direct start needs no close.
        assert_eq!(decide(&m), Action::LaunchDirect { close_first: false });
        m.direct = Some(true);
        assert_eq!(done_key(decide(&m)), "tvfix.how.direct");
        m.direct = Some(false);
        assert_eq!(done_key(decide(&m)), "tvfix.fail.no_flag");
        // It runs without the flag: ask before closing it again.
        let mut r = not_running();
        r.shell = Some(Launch {
            answered: false,
            after: Inspect {
                tv_running: true,
                main_flag_port: None,
                owner: None,
            },
        });
        assert_eq!(decide(&r), Action::Ask(Question::RestartDirect));
        r.direct_yes = Some(false);
        assert_eq!(done_key(decide(&r)), "tvfix.fail.declined");
        r.direct_yes = Some(true);
        assert_eq!(decide(&r), Action::LaunchDirect { close_first: true });
    }

    #[test]
    fn every_action_names_its_step() {
        for a in [
            Action::Probe,
            Action::FindExe,
            Action::Inspect,
            Action::PickPort,
            Action::Ask(Question::Restart),
            Action::Ask(Question::Force),
            Action::Ask(Question::RestartDirect),
            Action::CloseGraceful,
            Action::CloseForce,
            Action::LaunchShell,
            Action::DeepProbe,
            Action::LaunchDirect { close_first: true },
        ] {
            assert!(a.step_key().starts_with("tvfix.step."), "{a:?}");
        }
        assert_eq!(Question::Force.key(), "tvfix.ask.force");
    }

    #[test]
    fn facts_from_processes_and_the_port_owner() {
        let procs = vec![
            (
                11,
                r#""C:\…\TradingView.exe" --type=renderer --remote-debugging-port=9223"#
                    .to_string(),
            ),
            (
                10,
                r#""C:\…\TradingView.exe" --remote-debugging-port=9223 --foo"#.to_string(),
            ),
        ];
        assert_eq!(inspect_processes(&procs), (true, Some(9223)));
        let flagless = vec![(10, r#""C:\…\TradingView.exe""#.to_string())];
        assert_eq!(inspect_processes(&flagless), (true, None));
        assert_eq!(inspect_processes(&[]), (false, None));
        // Only children carry the flag: the main process has none.
        let kids = vec![(
            11,
            "TradingView.exe --type=gpu-process --remote-debugging-port=9223".to_string(),
        )];
        assert_eq!(inspect_processes(&kids), (true, None));
        assert_eq!(flag_port("x --remote-debugging-port=92x"), Some(92));
        assert_eq!(flag_port("x --remote-debugging-port="), None);
        assert_eq!(
            parse_port_owner("127.0.0.1:9223 pid 4242 TradingView"),
            Some(tv(4242))
        );
        let o = parse_port_owner("0.0.0.0:9223 pid 77 msedgewebview2").unwrap();
        assert!(!o.is_tv && o.pid == 77);
        assert!(parse_port_owner("garbage").is_none());
        assert!(parse_port_owner("1.2.3.4:1 pid x y").is_none());
    }

    #[test]
    fn the_free_port_is_the_first_free_one_but_never_the_current() {
        assert_eq!(pick_free_port(9222, |_| true), Some(9223));
        assert_eq!(pick_free_port(9223, |p| p >= 9223), Some(9224));
        assert_eq!(pick_free_port(9223, |p| p == 9240), Some(9240));
        assert_eq!(pick_free_port(9223, |_| false), None);
    }

    #[test]
    fn the_close_scripts_ask_then_force() {
        assert!(CLOSE_SCRIPT.contains("Get-Process -Name TradingView"));
        assert!(CLOSE_SCRIPT.contains("CloseMainWindow()"));
        assert!(
            !CLOSE_SCRIPT.contains("Stop-Process"),
            "the graceful close never forces"
        );
        assert!(!CLOSE_SCRIPT.contains("Kill"));
        assert!(FORCE_SCRIPT.starts_with("Stop-Process -Name TradingView -Force"));
    }
}
