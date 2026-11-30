//! The ladder under the TradingView row («Диагностика» and the wizard's
//! TradingView page): a line per step, the question, the result.

use desk_app::{BugContext, Command};
use eframe::egui::{self, Color32, Ui};

use super::model::{exe_missing, StepOutcome, TvFixState, TvFixView, TV_DESKTOP_URL};
use crate::connect::diag::{pairs, say};
use crate::i18n::t;
use crate::screen::kit::{self, bold, txt};
use crate::theme::{radius, space, text, Palette};

/// What the ladder asks of the window (besides desk-app's commands).
#[derive(Debug, Clone, PartialEq)]
pub enum TvFixEvent {
    /// «Сообщить об ошибке» under a failed ladder, with desk-app's context.
    Report(Box<BugContext>),
}

/// How a line of the ladder looks: a finished step, or the one running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Done(StepOutcome),
    Running,
}

/// The glyph of a line.
pub fn step_mark(m: Mark) -> &'static str {
    match m {
        Mark::Running => "…",
        Mark::Done(StepOutcome::Ok) => "✓",
        Mark::Done(StepOutcome::Failed) => "✗",
        Mark::Done(StepOutcome::Skipped) => "–",
    }
}

fn mark_color(p: &Palette, m: Mark) -> Color32 {
    match m {
        Mark::Running => p.accent,
        Mark::Done(StepOutcome::Ok) => p.ok,
        Mark::Done(StepOutcome::Failed) => p.err,
        Mark::Done(StepOutcome::Skipped) => p.fg_muted,
    }
}

/// A step's Russian name (`tvfix.step.*`); a key without words reads as itself.
pub fn step_name(key: &str) -> String {
    t(key).to_owned()
}

/// A summary (`tvfix.how.*`, `tvfix.fail.*`) in words; a key the UI has no
/// words for says «Не получилось: key detail».
pub fn summary_text(key: &str, vars: &[(String, String)]) -> String {
    if !key.is_empty() && t(key) != key {
        return say(key, pairs(vars));
    }
    let detail = std::iter::once(key.to_owned())
        .chain(vars.iter().map(|(k, v)| format!("{k}={v}")))
        .collect::<Vec<_>>()
        .join(" ");
    let k = "detail".to_owned();
    say("tvfix.fail.unknown", [(&k, &detail.trim().to_owned())])
}

/// The lines of the box: finished steps, then the running one.
pub fn lines(v: &TvFixView) -> Vec<(Mark, &str)> {
    let mut out: Vec<(Mark, &str)> = v
        .steps
        .iter()
        .map(|(k, o)| (Mark::Done(*o), k.as_str()))
        .collect();
    if let TvFixState::Running { step } = &v.state {
        out.push((Mark::Running, step.as_str()));
    }
    out
}

/// The box: the steps, then the question, the success or the failure.
pub fn ladder(
    ui: &mut Ui,
    p: &Palette,
    v: &TvFixView,
    out: &mut Vec<Command>,
) -> Option<TvFixEvent> {
    let mut ev = None;
    egui::Frame::new()
        .fill(p.bg_elev)
        .corner_radius(egui::CornerRadius::same(radius::SM))
        .inner_margin(egui::Margin::symmetric(space::S5 as i8, space::S4 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::S2;
            for (m, key) in lines(v) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S3;
                    ui.add_sized(
                        [16.0, 18.0],
                        egui::Label::new(bold(step_mark(m), text::MD, mark_color(p, m))),
                    );
                    let fg = if m == Mark::Done(StepOutcome::Skipped) {
                        p.fg_muted
                    } else {
                        p.fg
                    };
                    ui.label(txt(step_name(key), text::MD, fg));
                });
            }
            match &v.state {
                TvFixState::Idle | TvFixState::Running { .. } => {}
                TvFixState::NeedsConfirm { question_key, vars } => {
                    ui.add_space(space::S2);
                    kit::para(ui, bold(say(question_key, pairs(vars)), text::MD, p.fg));
                    ui.horizontal(|ui| {
                        if kit::button(ui, p, t("tvfix.yes"), true, true).clicked() {
                            tracing::info!(target: "desk_ui::action", yes = true, "tvfix: confirm");
                            out.push(Command::TvFixConfirm(true));
                        }
                        if kit::button(ui, p, t("tvfix.no"), false, true).clicked() {
                            tracing::info!(target: "desk_ui::action", yes = false, "tvfix: confirm");
                            out.push(Command::TvFixConfirm(false));
                        }
                    });
                }
                TvFixState::Fixed { how_key, vars } => {
                    ui.add_space(space::S2);
                    kit::para(ui, bold(summary_text(how_key, vars), text::MD, p.ok));
                }
                TvFixState::Failed {
                    summary_key,
                    vars,
                    report,
                } => {
                    ui.add_space(space::S2);
                    kit::para(ui, bold(summary_text(summary_key, vars), text::MD, p.err));
                    ui.horizontal(|ui| {
                        if exe_missing(v)
                            && kit::button(ui, p, t("tvfix.install"), true, true).clicked()
                        {
                            tracing::info!(target: "desk_ui::action", "tvfix: install link");
                            out.push(Command::OpenUrl(TV_DESKTOP_URL.to_owned()));
                        }
                        if kit::button(ui, p, t("report.open"), false, true).clicked() {
                            ev = Some(TvFixEvent::Report(Box::new(report.clone())));
                        }
                    });
                }
            }
        });
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key desk-core's ladder and desk-app can publish has words
    /// (CONTRACTS «Автоисправление TradingView», the i18n list).
    #[test]
    fn every_step_question_and_summary_reads_as_words() {
        let steps = [
            "probe",
            "find_exe",
            "inspect",
            "pick_port",
            "close",
            "force_close",
            "launch_shell",
            "deep_probe",
            "launch_direct",
        ];
        for s in steps {
            let key = format!("tvfix.step.{s}");
            assert_ne!(step_name(&key), key, "no words for {key}");
        }
        let vars = vec![
            ("port".to_owned(), "9223".to_owned()),
            ("owner".to_owned(), "chrome.exe (pid 7)".to_owned()),
        ];
        for k in ["restart", "force", "restart_direct"] {
            let key = format!("tvfix.ask.{k}");
            assert!(!say(&key, pairs(&vars)).contains("tvfix."), "{key}");
        }
        for k in ["already", "started", "port_switched", "slow", "direct"] {
            let s = summary_text(&format!("tvfix.how.{k}"), &vars);
            assert!(!s.contains("tvfix.") && !s.contains('{'), "{k}: {s}");
        }
        for k in [
            "no_exe",
            "declined",
            "no_free_port",
            "cannot_close",
            "port_silent",
            "no_flag",
            "port_taken",
        ] {
            let s = summary_text(&format!("tvfix.fail.{k}"), &vars);
            assert!(!s.contains("tvfix.") && !s.contains('{'), "{k}: {s}");
        }
        let unknown = summary_text("tvfix.fail.brand_new", &vars);
        assert!(
            unknown.starts_with("Не получилось: tvfix.fail.brand_new port=9223"),
            "{unknown}"
        );
        assert_eq!(step_name("tvfix.step.brand_new"), "tvfix.step.brand_new");
    }

    #[test]
    fn the_running_step_follows_the_finished_ones() {
        let v = TvFixView {
            state: TvFixState::Running {
                step: "tvfix.step.launch_shell".into(),
            },
            steps: vec![("tvfix.step.probe".into(), StepOutcome::Failed)],
        };
        assert_eq!(
            lines(&v),
            vec![
                (Mark::Done(StepOutcome::Failed), "tvfix.step.probe"),
                (Mark::Running, "tvfix.step.launch_shell"),
            ]
        );
    }
}
