//! The ladder under the TradingView row («Диагностика» and the wizard's
//! TradingView page): a line per step, the question, the result.

use eframe::egui::{self, Color32, Ui};

use super::model::{exe_missing, StepState, TvFixCommand, TvFixState, TvFixView, TV_DOWNLOAD_URL};
use crate::connect::diag::say;
use crate::i18n::t;
use crate::screen::kit::{self, bold, txt};
use crate::theme::{radius, space, text, Palette};

/// What the ladder asks of the window (besides desk-app's commands).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvFixEvent {
    /// «Сообщить об ошибке» under a failed ladder.
    Report,
}

/// The glyph of a step.
pub fn step_mark(s: StepState) -> &'static str {
    match s {
        StepState::Running => "…",
        StepState::Ok => "✓",
        StepState::Failed => "✗",
        StepState::Skipped => "–",
    }
}

fn step_color(p: &Palette, s: StepState) -> Color32 {
    match s {
        StepState::Running => p.accent,
        StepState::Ok => p.ok,
        StepState::Failed => p.err,
        StepState::Skipped => p.fg_muted,
    }
}

/// A step's Russian name; an id the UI does not know yet reads as itself.
pub fn step_name(id: &str) -> String {
    let key = format!("tvfix.step.{id}");
    let s = t(&key);
    if s == key {
        id.to_owned()
    } else {
        s.to_owned()
    }
}

/// A failure in words: its key's sentence with the detail, or the general
/// one with the raw key when the key has no words yet.
pub fn failure_text(key: &str, detail: &str) -> String {
    let known = !key.is_empty() && t(key) != key;
    let (key, detail) = if known {
        (key, detail.to_owned())
    } else if key.is_empty() {
        ("tvfix.error.failed", detail.to_owned())
    } else {
        (
            "tvfix.error.failed",
            format!("{key} {detail}").trim().to_owned(),
        )
    };
    let detail_k = "detail".to_owned();
    say(key, [(&detail_k, &detail)])
}

/// The box: the steps, then the question, the success or the failure.
pub fn ladder(
    ui: &mut Ui,
    p: &Palette,
    v: &TvFixView,
    out: &mut Vec<TvFixCommand>,
) -> Option<TvFixEvent> {
    let mut ev = None;
    egui::Frame::new()
        .fill(p.bg_elev)
        .corner_radius(egui::CornerRadius::same(radius::SM))
        .inner_margin(egui::Margin::symmetric(space::S5 as i8, space::S4 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::S2;
            for s in &v.steps {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S3;
                    ui.add_sized(
                        [16.0, 18.0],
                        egui::Label::new(bold(
                            step_mark(s.state),
                            text::MD,
                            step_color(p, s.state),
                        )),
                    );
                    let fg = if s.state == StepState::Skipped {
                        p.fg_muted
                    } else {
                        p.fg
                    };
                    ui.label(txt(step_name(&s.step), text::MD, fg));
                    if !s.detail.is_empty() {
                        ui.label(txt(&s.detail, text::SM, p.fg_muted));
                    }
                });
            }
            match &v.state {
                TvFixState::Idle | TvFixState::Running { .. } => {}
                TvFixState::NeedsConfirm { question_key, vars } => {
                    ui.add_space(space::S2);
                    let q = say(question_key, vars.iter().map(|(k, v)| (k, v)));
                    kit::para(ui, bold(q, text::MD, p.fg));
                    ui.horizontal(|ui| {
                        if kit::button(ui, p, t("tvfix.yes"), true, true).clicked() {
                            out.push(TvFixCommand::Confirm(true));
                        }
                        if kit::button(ui, p, t("tvfix.no"), false, true).clicked() {
                            out.push(TvFixCommand::Confirm(false));
                        }
                    });
                }
                TvFixState::Fixed => {
                    ui.add_space(space::S2);
                    kit::para(ui, bold(t("tvfix.fixed"), text::MD, p.ok));
                }
                TvFixState::Failed { error_key, detail } => {
                    ui.add_space(space::S2);
                    kit::para(ui, bold(failure_text(error_key, detail), text::MD, p.err));
                    ui.horizontal(|ui| {
                        if exe_missing(v)
                            && kit::button(ui, p, t("tvfix.install"), true, true).clicked()
                        {
                            out.push(TvFixCommand::OpenUrl(TV_DOWNLOAD_URL.to_owned()));
                        }
                        if kit::button(ui, p, t("report.open"), false, true).clicked() {
                            ev = Some(TvFixEvent::Report);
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

    #[test]
    fn every_known_step_and_error_reads_as_words() {
        for id in [
            "find_exe",
            "check_running",
            "close",
            "launch",
            "wait_port",
            "check_chart",
        ] {
            assert_ne!(step_name(id), id, "no words for step {id}");
        }
        assert_eq!(step_name("brand_new_step"), "brand_new_step");
        for key in [
            "tvfix.error.not_installed",
            "tvfix.error.declined",
            "tvfix.error.close_failed",
            "tvfix.error.launch_failed",
            "tvfix.error.port_timeout",
            "tvfix.error.no_chart",
        ] {
            let s = failure_text(key, "x");
            assert!(!s.contains("tvfix."), "{key}: {s}");
        }
        assert!(failure_text("tvfix.error.brand_new", "7").contains("tvfix.error.brand_new 7"));
    }
}
