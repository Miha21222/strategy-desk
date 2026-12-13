//! «Траектория ОТТ» (0.5, replaces «Что делать»): the daily-trading-plan
//! skill's plan of the window. The H1 chart with the path from POI, the move
//! of the window from IB, the path in words, why the agent waits for this
//! move, and the indicator: BIAS, who set it, alerts, how the window ended.
//! Every word comes from the skill's `ott_<D>_<SYM>.json`.

use desk_app::tasks::TaskId;
use desk_app::{Command, Snapshot};
use desk_core::ott::{Ott, OttIb, OttIndicator, OttOutcome, OttPlan};
use desk_core::vault::{HumanSide, Region};
use eframe::egui::{self, Ui};

use super::kit::{self, bold, txt, CardKind, Tone};
use super::shots::{self, ShotTextures};
use crate::i18n::{t, tf};
use crate::theme::{space, text, Palette};

/// The card. `tab` = which instrument is open. Returns the picture to open
/// in the magnifier (index into `ott.shots`).
#[allow(clippy::too_many_arguments)]
pub fn card(
    ui: &mut Ui,
    p: &Palette,
    region: Region,
    ott: &Ott,
    tab: &mut usize,
    can_run: bool,
    desk_side: Option<HumanSide>,
    tex: &mut ShotTextures,
    snap: &Snapshot,
    out: &mut Vec<Command>,
) -> Option<usize> {
    let mut open = None;
    kit::card(ui, p, Some(t("desk.ott.title")), CardKind::Plain, |ui| {
        if can_run {
            run_now(ui, p, snap, out);
        }
        if ott.plans.is_empty() {
            kit::para(
                ui,
                txt(
                    t(match region {
                        Region::Eu => "desk.ott.none.eu",
                        Region::Us => "desk.ott.none.us",
                    }),
                    text::BASE,
                    p.fg_muted,
                ),
            );
            return;
        }
        *tab = (*tab).min(ott.plans.len() - 1);
        if ott.plans.len() > 1 {
            let labels: Vec<&str> = ott.plans.iter().map(|x| x.symbol.as_str()).collect();
            let items: Vec<(&str, Tone)> = labels.iter().map(|s| (*s, Tone::Accent)).collect();
            if let Some(i) = kit::seg(ui, p, &items, Some(*tab), false) {
                *tab = i;
            }
        }
        let plan = &ott.plans[*tab];
        if plan_body(ui, p, plan, ott, desk_side, tex, snap, out) {
            open = ott.shot_index(&plan.key);
        }
    });
    open
}

/// «Построить план сейчас» and the state of a run started from here.
fn run_now(ui: &mut Ui, p: &Palette, snap: &Snapshot, out: &mut Vec<Command>) {
    let task = snap.tasks.get(TaskId::PlanNow);
    let running = task.is_some_and(|t| t.running);
    ui.horizontal_wrapped(|ui| {
        if kit::button(ui, p, t("desk.ott.runNow"), false, !running).clicked() {
            out.push(Command::RunTask(TaskId::PlanNow));
        }
        let note = match task {
            Some(x) if x.running => Some((t("desk.ott.running"), p.fg_muted)),
            Some(x) if x.ok == Some(false) => Some((t("desk.ott.runFailed"), p.err)),
            Some(x) if x.ok == Some(true) => Some((t("desk.ott.runDone"), p.fg_muted)),
            _ => None,
        };
        if let Some((s, c)) = note {
            ui.label(txt(s, text::SM, c));
        }
    });
}

/// One instrument. Returns whether its picture was clicked.
#[allow(clippy::too_many_arguments)]
fn plan_body(
    ui: &mut Ui,
    p: &Palette,
    plan: &OttPlan,
    ott: &Ott,
    desk_side: Option<HumanSide>,
    tex: &mut ShotTextures,
    snap: &Snapshot,
    out: &mut Vec<Command>,
) -> bool {
    ui.spacing_mut().item_spacing.y = space::S4;
    if plan.test {
        kit::chip(ui, p, t("desk.ott.test"), Tone::Neutral, text::SM);
    }
    if plan.skipped {
        kit::tinted(ui, p.bg_elev, |ui| {
            kit::para(
                ui,
                bold(
                    tf("desk.ott.skipped", &[("why", &plan.reason)]),
                    text::BASE,
                    p.fg,
                ),
            );
            if !plan.next.is_empty() {
                kit::para(ui, txt(&plan.next, text::SM, p.fg_muted));
            }
        });
        return false;
    }
    if let Some(ib) = &plan.ib {
        window_line(ui, p, ib);
    } else if !plan.summary.is_empty() {
        kit::para(ui, bold(&plan.summary, text::BASE, p.fg));
    }
    let mut clicked = false;
    if let Some(i) = ott.shot_index(&plan.key) {
        if let Some(s) = ott.shots.as_ref().and_then(|s| s.shots.get(i)) {
            let view = tex.view(ui.ctx(), snap, &s.path, out);
            clicked = shots::frame(ui, p, view, s, ui.available_width());
        }
    }
    let path: Vec<String> = plan
        .poi()
        .map(|x| {
            if x.plan.is_empty() {
                x.thesis.clone()
            } else {
                format!("{}: {}", x.thesis, x.plan)
            }
        })
        .collect();
    if !path.is_empty() {
        kit::sub(ui, p, t("desk.ott.path"));
        kit::numbered(ui, p, &path, text::MD);
    }
    why(ui, p, plan);
    if let Some(c) = plan.thesis("Отмена").filter(|c| !c.plan.is_empty()) {
        kit::tinted(ui, p.bg_elev, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(bold(t("macro.cancelTitle"), text::MD, p.fg));
                ui.add(egui::Label::new(txt(&c.plan, text::MD, p.fg)).wrap());
            });
        });
    }
    if let Some(ind) = &plan.indicator {
        indicator(ui, p, ind, desk_side);
    }
    if let Some(o) = &plan.outcome {
        outcome(ui, p, o, &plan.path_verdict);
    }
    if !plan.run_at.is_empty() {
        ui.label(txt(
            tf("desk.ott.runAt", &[("at", &short_time(&plan.run_at))]),
            text::XS,
            p.fg_muted,
        ));
    }
    clicked
}

/// «Окно 16:30–18:30: шорт до IB1, цель у POI-3» + a warning chip.
fn window_line(ui: &mut Ui, p: &Palette, ib: &OttIb) {
    let side = match ib.side.as_str() {
        "LONG" => t("desk.ott.side.long"),
        "SHORT" => t("desk.ott.side.short"),
        _ => t("desk.ott.side.neutral"),
    };
    let mut line = if ib.window.is_empty() {
        side.to_owned()
    } else {
        tf("desk.ott.window", &[("w", &ib.window), ("side", &side)])
    };
    if ib.side != "NEUTRAL" && !ib.reach.is_empty() {
        line.push_str(&tf("desk.ott.reach", &[("r", &ib.reach)]));
    }
    if !ib.poi.is_empty() {
        line.push_str(&tf("desk.ott.poi", &[("poi", &ib.poi)]));
    }
    let tone = match ib.side.as_str() {
        "LONG" => p.long_strong,
        "SHORT" => p.short_strong,
        _ => p.fg,
    };
    ui.add(egui::Label::new(bold(line, text::LG, tone)).wrap());
    if ib.in_adr == Some(false) {
        // Its own row: beside a long window line the chip wrapped word by word.
        ui.horizontal(|ui| {
            kit::chip(ui, p, t("desk.ott.outOfAdr"), Tone::Warn, text::SM);
        });
    }
}

/// «Почему жду этот ход»: the window's reason, the trade and what may break it.
fn why(ui: &mut Ui, p: &Palette, plan: &OttPlan) {
    let ib_why = plan.ib.as_ref().map(|i| i.why.as_str()).unwrap_or("");
    let window = plan.thesis("Окно от IB");
    let trade = plan.thesis("Сделка в окне");
    let killers: &[String] = plan
        .ib
        .as_ref()
        .and_then(|i| i.trade.as_ref())
        .map_or(&[], |t| &t.killers);
    if ib_why.is_empty() && window.is_none() && trade.is_none() && killers.is_empty() {
        return;
    }
    kit::sub(ui, p, t("desk.ott.why"));
    let mut lines: Vec<String> = Vec::new();
    if let Some(w) = window.filter(|w| !w.why.is_empty()) {
        lines.push(w.why.clone());
    }
    if !ib_why.is_empty() && !lines.iter().any(|l| l == ib_why) {
        lines.push(ib_why.to_owned());
    }
    if let Some(tr) = trade {
        let mut s = tf("desk.ott.trade", &[("plan", &tr.plan)]);
        if !tr.why.is_empty() {
            s.push_str(&tf("desk.ott.tradeRisk", &[("why", &tr.why)]));
        }
        lines.push(s);
    }
    kit::bullets(ui, p, &lines, text::MD);
    if !killers.is_empty() {
        ui.label(txt(t("desk.ott.killers"), text::SM, p.fg_muted));
        kit::bullets(ui, p, killers, text::SM);
    }
}

/// The indicator's BIAS as a side; `None` when it says nothing.
fn bias_side(set: &str) -> Option<HumanSide> {
    match set {
        "Лонг" | "Long" => Some(HumanSide::Long),
        "Шорт" | "Short" => Some(HumanSide::Short),
        "Нет" => Some(HumanSide::Neutral),
        _ => None,
    }
}

/// The BIAS as the glossary of 13.12.2026 spells it: the indicator's own
/// list still says «Лонг» / «Шорт», the screen says Long / Short.
pub fn bias_label(set: &str) -> &str {
    match set {
        "Лонг" => "Long",
        "Шорт" => "Short",
        s => s,
    }
}

/// The indicator's BIAS and the desk's scale disagree («не торгую» and «не
/// знаю» are both «Нет»).
pub fn bias_differs(set: &str, desk: HumanSide) -> bool {
    let norm = |s: HumanSide| match s {
        HumanSide::NoTrade => HumanSide::Neutral,
        s => s,
    };
    bias_side(set).is_some_and(|b| norm(b) != norm(desk))
}

fn indicator(ui: &mut Ui, p: &Palette, ind: &OttIndicator, desk_side: Option<HumanSide>) {
    kit::sub(ui, p, t("desk.ott.indicator"));
    ui.horizontal_wrapped(|ui| {
        let set = if ind.set.is_empty() {
            "—"
        } else {
            bias_label(&ind.set)
        };
        let tone = match set {
            "Long" => Tone::Good,
            "Short" => Tone::Bad,
            _ => Tone::Neutral,
        };
        ui.label(txt(t("desk.ott.bias"), text::MD, p.fg));
        kit::chip(ui, p, set, tone, text::SM);
        if !ind.day.is_empty() {
            ui.label(txt(
                tf("desk.ott.biasDay", &[("d", &ind.day)]),
                text::SM,
                p.fg_muted,
            ));
        }
        let by = match ind.by.as_str() {
            "human" => t("desk.ott.by.human"),
            "skill" => t("desk.ott.by.skill"),
            _ => "",
        };
        if !by.is_empty() {
            ui.label(txt(by, text::SM, p.fg_muted));
        }
    });
    // Owner's decision of 10.12.2026: «Нет» and a BIAS against the desk's
    // scale say why, in one short phrase of the skill.
    let differs = desk_side.filter(|d| bias_differs(&ind.set, *d));
    if let Some(d) = differs {
        kit::para(
            ui,
            txt(
                tf(
                    "desk.ott.biasDiffers",
                    &[
                        ("desk", &t(&crate::screen::region::human_side_key(d))),
                        ("set", &bias_label(&ind.set)),
                    ],
                ),
                text::SM,
                p.warn,
            ),
        );
    }
    let why = ind.why.trim();
    if !why.is_empty() {
        kit::para(
            ui,
            txt(
                tf(
                    "desk.ott.biasWhy",
                    &[("set", &bias_label(&ind.set)), ("why", &why)],
                ),
                text::SM,
                p.fg,
            ),
        );
    } else if ind.set == "Нет" || differs.is_some() {
        kit::para(
            ui,
            txt(
                tf("desk.ott.biasNoWhy", &[("set", &bias_label(&ind.set))]),
                text::SM,
                p.fg_muted,
            ),
        );
    }
    let (alerts, tone) = match ind.alerts.as_str() {
        "ok" => (t("desk.ott.alerts.ok"), Tone::Good),
        "pending" => (t("desk.ott.alerts.pending"), Tone::Warn),
        "fail" => (t("desk.ott.alerts.fail"), Tone::Bad),
        _ => (t("desk.ott.alerts.none"), Tone::Neutral),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(txt(t("desk.ott.alerts"), text::MD, p.fg));
        kit::chip(ui, p, alerts, tone, text::SM);
    });
    if ind.confidence == "low" {
        let why = if ind.confidence_why.is_empty() {
            t("desk.ott.lowConf").to_owned()
        } else {
            tf("desk.ott.lowConfWhy", &[("why", &ind.confidence_why)])
        };
        kit::para(ui, txt(why, text::SM, p.warn));
    }
    if !ind.ban.is_empty() {
        kit::para(
            ui,
            txt(tf("desk.ott.ban", &[("b", &ind.ban)]), text::SM, p.fg_muted),
        );
    }
}

fn outcome(ui: &mut Ui, p: &Palette, o: &OttOutcome, path_verdict: &str) {
    kit::sub(ui, p, t("desk.ott.outcome"));
    let (label, tone) = match o.outcome.as_str() {
        "win" => (t("desk.ott.out.win"), Tone::Good),
        "be" => (t("desk.ott.out.be"), Tone::Neutral),
        "loss" => (t("desk.ott.out.loss"), Tone::Bad),
        "missed" => (t("desk.ott.out.missed"), Tone::Warn),
        "skip_ok" => (t("desk.ott.out.skip_ok"), Tone::Good),
        other => (other, Tone::Neutral),
    };
    ui.horizontal_wrapped(|ui| {
        kit::chip(ui, p, label, tone, text::SM);
        if let Some(r) = o.r {
            ui.label(txt(format!("{r:+.1} R"), text::MD, p.fg));
        }
        if let Some(r) = o.potential_r {
            ui.label(txt(
                tf("desk.ott.potential", &[("r", &format!("{r:.1}"))]),
                text::SM,
                p.fg_muted,
            ));
        }
    });
    let mut lines: Vec<String> = Vec::new();
    if !o.dead_rule.is_empty() {
        lines.push(tf("desk.ott.deadRule", &[("r", &o.dead_rule)]));
    }
    lines.extend(o.causes.iter().map(|c| {
        if c.kind.is_empty() {
            c.text.clone()
        } else {
            format!("{}: {}", c.kind, c.text)
        }
    }));
    if !path_verdict.is_empty() {
        lines.push(tf("desk.ott.pathVerdict", &[("v", &path_verdict)]));
    }
    kit::bullets(ui, p, &lines, text::SM);
    if !o.lesson.is_empty() {
        kit::para(
            ui,
            txt(tf("desk.ott.lesson", &[("l", &o.lesson)]), text::SM, p.fg),
        );
    }
}

/// «2026-12-08T15:04:00+02:00» → «08.12 15:04».
fn short_time(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(d) => d.format("%d.%m %H:%M").to_string(),
        Err(_) => iso.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_time_is_short() {
        assert_eq!(short_time("2026-12-08T15:04:00+02:00"), "08.12 15:04");
        assert_eq!(short_time("утром"), "утром");
    }
}
