//! «Итог дня» as plan against fact (owner's request of 13.12.2026): the
//! accuracy chart, each window's scale with the plan's needle (dashed) and
//! the fact's (solid) next to the arguments marked ✓ / ✗, and the trajectory
//! plans with what the price really did.
//!
//! Every mark comes from a file: `review_<D>.json` (`factors[].hit`,
//! `facts`), `ott_<D>_<SYM>.json` (`review.theses[].ok`).

use desk_app::{Command, Snapshot};
use desk_core::accuracy::{self, AccuracyPoint, WindowAccuracy};
use desk_core::gauge::split_factors;
use desk_core::ott::{review_shot_name, Ott, OttPlan};
use desk_core::stats::fmt;
use desk_core::vault::{ReviewRegion, ScaleFactor};
use desk_core::{Day, Region};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, Ui};

use super::kit::{self, bold, txt, CardKind, Tone};
use super::shots::{self, ShotTextures, ShotView};
use crate::gauge::Gauge;
use crate::i18n::{t, tf};
use crate::theme::{space, text, Palette};

const CHART_H: f32 = 132.0;
/// The fact's line on the skill's review picture, and the mean on the chart.
const MEAN_DAYS: usize = 5;

fn pct(x: f64) -> String {
    format!("{}", x.round() as i64)
}

// ---------------------------------------------------------------- the chart

/// «Точность анализа»: one point per reviewed day of the last month.
pub fn accuracy_card(ui: &mut Ui, p: &Palette, points: &[AccuracyPoint]) {
    if points.is_empty() {
        return;
    }
    let avg = points.iter().map(|x| x.total).sum::<f64>() / points.len() as f64;
    let head = tf(
        "desk.pf.accHead",
        &[("avg", &pct(avg)), ("n", &points.len())],
    );
    let extra = |ui: &mut Ui| {
        ui.label(txt(&head, text::SM, p.fg_muted));
    };
    kit::card_ex(
        ui,
        p,
        Some(t("desk.pf.accTitle")),
        CardKind::Plain,
        extra,
        |ui| {
            if points.len() < 2 {
                kit::para(
                    ui,
                    txt(
                        tf("desk.pf.accOne", &[("v", &pct(points[0].total))]),
                        text::BASE,
                        p.fg,
                    ),
                );
            } else {
                chart(ui, p, points);
            }
            kit::para(ui, txt(t("desk.pf.accNote"), text::SM, p.fg_muted));
        },
    );
}

fn parts_text(w: &WindowAccuracy) -> String {
    [
        ("desk.pf.partSide", w.side),
        ("desk.pf.partPath", w.path),
        ("desk.pf.partArgs", w.args),
        ("desk.pf.partScale", w.scale),
    ]
    .iter()
    .filter_map(|(k, v)| v.map(|v| format!("{} {} %", t(k), pct(v * 100.0))))
    .collect::<Vec<_>>()
    .join(", ")
}

fn point_tip(x: &AccuracyPoint) -> String {
    let mut s = tf(
        "desk.pf.accTip",
        &[("d", &x.date.format("%d.%m")), ("v", &pct(x.total))],
    );
    for (r, w) in [(Region::Eu, x.eu), (Region::Us, x.us)] {
        if let Some(w) = w {
            s.push_str(&format!(
                "\n{}: {} % ({})",
                t(&format!("macro.window.{}", r.as_str())),
                pct(w.total),
                parts_text(&w)
            ));
        }
    }
    s
}

fn dashed(painter: &egui::Painter, pts: &[egui::Pos2], stroke: Stroke) {
    painter.extend(Shape::dashed_line(pts, stroke, 5.0, 4.0));
}

fn chart(ui: &mut Ui, p: &Palette, points: &[AccuracyPoint]) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, CHART_H), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    let font = FontId::proportional(text::XS);
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 8.0), rect.max - vec2(10.0, 18.0));
    let y = |v: f64| plot.bottom() - plot.height() * (v as f32 / 100.0).clamp(0.0, 1.0);
    for v in [0.0, 50.0, 100.0] {
        painter.hline(plot.x_range(), y(v), Stroke::new(1.0, p.border));
        painter.text(
            pos2(plot.left() - 6.0, y(v)),
            Align2::RIGHT_CENTER,
            pct(v),
            font.clone(),
            p.fg_muted,
        );
    }
    // Days are placed by date, so a gap in the reviews is a gap on the axis.
    let (first, last) = (points[0].date, points[points.len() - 1].date);
    let span = (last - first).num_days().max(1) as f32;
    let x =
        |d: chrono::NaiveDate| plot.left() + plot.width() * (d - first).num_days() as f32 / span;
    let line: Vec<_> = points.iter().map(|a| pos2(x(a.date), y(a.total))).collect();
    let mean: Vec<_> = (0..points.len())
        .map(|i| pos2(line[i].x, y(accuracy::trailing_mean(points, i, MEAN_DAYS))))
        .collect();
    dashed(&painter, &mean, Stroke::new(1.5, p.ok));
    painter.add(Shape::line(line.clone(), Stroke::new(2.0, p.accent)));
    for q in &line {
        painter.circle_filled(*q, 2.5, p.accent);
    }
    // Date labels: the ends and, when there is room, the middle.
    let mut marks = vec![0, points.len() - 1];
    if points.len() > 4 && plot.width() > 420.0 {
        marks.insert(1, points.len() / 2);
    }
    for i in marks {
        let align = if i == 0 {
            Align2::LEFT_TOP
        } else if i == points.len() - 1 {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        painter.text(
            pos2(line[i].x, plot.bottom() + 4.0),
            align,
            points[i].date.format("%d.%m").to_string(),
            font.clone(),
            p.fg_muted,
        );
    }
    // The open day's value by its point; the hovered day's in a tooltip.
    let end = line[line.len() - 1];
    painter.circle_filled(end, 4.5, p.accent);
    let above = end.y - plot.top() > 18.0;
    painter.text(
        end + vec2(
            if above { 0.0 } else { -10.0 },
            if above { -8.0 } else { 6.0 },
        ),
        if above {
            Align2::RIGHT_BOTTOM
        } else {
            Align2::RIGHT_TOP
        },
        format!("{} %", pct(points[points.len() - 1].total)),
        FontId::proportional(text::MD),
        p.fg,
    );
    if let Some(pos) = resp.hover_pos() {
        let i = line
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1.x - pos.x).abs().total_cmp(&(b.1.x - pos.x).abs()))
            .map_or(0, |a| a.0);
        painter.circle_stroke(line[i], 5.0, Stroke::new(1.5, p.fg));
        resp.on_hover_text_at_pointer(point_tip(&points[i]));
    }
}

// ---------------------------------------------------------------- one window

/// The gauge with the plan (dashed) and the fact (solid), and the arguments
/// of the plan marked by how the window went.
pub fn scale_and_args(ui: &mut Ui, p: &Palette, day: &Day, region: Region, rv: &ReviewRegion) {
    let plan = accuracy::plan_needle(rv);
    let fact = accuracy::fact_needle(rv);
    kit::split2(ui, 0.42, 190.0, 250.0, |ui, i, side_by_side| {
        if i == 0 {
            ui.spacing_mut().item_spacing.y = space::S2;
            let dial = |ui: &mut Ui| {
                let g = match fact {
                    Some(f) => Gauge::new(f as f32, day.zones.clone())
                        .before(plan.map(|x| x as f32))
                        .ghost_key("desk.pf.planNeedle"),
                    None => Gauge::new(plan.unwrap_or(0.0) as f32, day.zones.clone()),
                };
                g.id_salt(("planfact-gauge", region.as_str())).show(ui);
            };
            if side_by_side {
                dial(ui);
            } else {
                // Stacked on a narrow card: the dial does not need the whole row.
                ui.allocate_ui(vec2(260.0, 0.0), dial);
            }
            let k = if fact.is_some() {
                "desk.pf.needles"
            } else {
                "desk.pf.noFact"
            };
            kit::para(ui, txt(t(k), text::SM, p.fg_muted));
        } else {
            args(ui, p, day, region, rv);
        }
    });
}

fn hit_of<'a>(rv: &'a ReviewRegion, id: &str) -> Option<&'a str> {
    rv.factors
        .iter()
        .find(|x| x.factor.as_deref() == Some(id))
        .and_then(|x| x.hit.as_deref())
}

fn arg_row(
    ui: &mut Ui,
    p: &Palette,
    color: Color32,
    hit: Option<&str>,
    share: f64,
    why: &str,
    name: &str,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::S3;
        let (mark, c) = match hit {
            Some("1") => ("✓", p.ok),
            Some("0") => ("✗", p.err),
            _ => ("", p.fg_muted),
        };
        ui.add_sized([14.0, 18.0], egui::Label::new(bold(mark, text::BASE, c)));
        ui.add_sized(
            [44.0, 18.0],
            egui::Label::new(bold(format!("{} %", fmt(Some(share), 1)), text::MD, color)),
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::S1;
            let head = if why.is_empty() { name } else { why };
            ui.add(egui::Label::new(txt(head, text::MD, p.fg)).wrap());
            if !why.is_empty() && !name.is_empty() {
                ui.add(egui::Label::new(txt(name, text::XS, p.fg_muted)).wrap());
            }
        });
    });
}

fn args(ui: &mut Ui, p: &Palette, day: &Day, region: Region, rv: &ReviewRegion) {
    ui.label(bold(t("desk.pf.argsTitle"), text::BASE, p.fg));
    let scale = day.region(region).scale.as_ref().map(|s| s.get());
    let name_of = |f: &ScaleFactor| -> String {
        f.id.as_deref()
            .and_then(|id| day.factor_name_in(region, id))
            .or(f.name.as_deref())
            .unwrap_or("")
            .to_owned()
    };
    // The plan's own arguments when the day's scale is on disk; else the
    // rows the review kept.
    let (long, short): (Vec<_>, Vec<_>) = match scale {
        Some(s) => {
            let sp = split_factors(&s.factors);
            let row = |f: &&ScaleFactor| {
                (
                    hit_of(rv, f.id.as_deref().unwrap_or("")).map(str::to_owned),
                    f.points(),
                    f.why.clone().unwrap_or_default(),
                    name_of(f),
                )
            };
            (
                sp.long.iter().map(row).collect(),
                sp.short.iter().map(row).collect(),
            )
        }
        None => {
            let rows = |side: &str| -> Vec<_> {
                rv.factors
                    .iter()
                    .filter(|x| x.side.as_deref() == Some(side))
                    .map(|x| {
                        let id = x.factor.clone().unwrap_or_default();
                        (
                            x.hit.clone(),
                            x.share.as_ref().and_then(|s| s.as_f64()).unwrap_or(0.0),
                            String::new(),
                            day.factor_name_in(region, &id).unwrap_or(&id).to_owned(),
                        )
                    })
                    .collect()
            };
            (rows("LONG"), rows("SHORT"))
        }
    };
    let dir = rv.facts.as_ref().and_then(|f| f.dir.as_deref());
    kit::columns_or_stack(ui, 2, 280.0, |i, ui| {
        let (list, color, k) = if i == 0 {
            (&long, p.ok, "macro.forLongTitle")
        } else {
            (&short, p.err, "macro.forShortTitle")
        };
        // The side is judged once, in its head (owner, 13.12.2026: a tick on
        // every row of a side says nothing). A row keeps its own mark only
        // when the review scored it differently from its side.
        let side = if i == 0 { "LONG" } else { "SHORT" };
        let side_hit = match dir {
            Some(d) if d == side => Some("1"),
            Some("LONG" | "SHORT") => Some("0"),
            _ => None,
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S3;
            ui.label(bold(t(k), text::MD, color));
            match side_hit {
                Some("1") => {
                    ui.label(txt(t("desk.pf.sideRight"), text::SM, p.ok));
                }
                Some(_) => {
                    ui.label(txt(t("desk.pf.sideWrong"), text::SM, p.fg_muted));
                }
                None => {}
            }
        });
        if list.is_empty() {
            ui.label(txt(t("macro.noneSide"), text::MD, p.fg_muted));
        }
        for (hit, share, why, name) in list {
            let own = hit.as_deref().filter(|h| Some(*h) != side_hit);
            arg_row(ui, p, color, own, *share, why, name);
        }
    });
    kit::para(ui, txt(t("desk.pf.argsHint"), text::SM, p.fg_muted));
}

// ---------------------------------------------------------------- trajectory

/// What the card asks of the screen: a picture of `region`'s plans to open.
pub type OpenOtt = (Region, usize);

/// «Траектория ОТТ: план и факт»: one tab per instrument of the day.
pub fn ott_card(
    ui: &mut Ui,
    p: &Palette,
    day: &Day,
    tex: &mut ShotTextures,
    snap: &Snapshot,
    out: &mut Vec<Command>,
) -> Option<OpenOtt> {
    let plans: Vec<(Region, &Ott, &OttPlan)> = [Region::Eu, Region::Us]
        .into_iter()
        .flat_map(|r| {
            let ott = &day.region(r).ott;
            ott.plans.iter().map(move |pl| (r, ott, pl))
        })
        .filter(|x| !x.2.skipped)
        .collect();
    if plans.is_empty() {
        return None;
    }
    let mut open = None;
    kit::card(ui, p, Some(t("desk.pf.ottTitle")), CardKind::Plain, |ui| {
        kit::para(ui, txt(t("desk.pf.ottLegend"), text::SM, p.fg_muted));
        let id = ui.make_persistent_id(("planfact-ott-tab", day.date));
        let mut tab: usize = ui.data(|d| d.get_temp(id)).unwrap_or(0);
        tab = tab.min(plans.len() - 1);
        if plans.len() > 1 {
            let items: Vec<(&str, Tone)> = plans
                .iter()
                .map(|x| (x.2.symbol.as_str(), Tone::Accent))
                .collect();
            if let Some(i) = kit::seg(ui, p, &items, Some(tab), false) {
                tab = i;
                ui.data_mut(|d| d.insert_temp(id, tab));
            }
            ui.add_space(space::S4);
        }
        let (region, ott, plan) = plans[tab];
        kit::split2(ui, 0.42, 340.0, 420.0, |ui, i, _| {
            if i == 0 {
                if let Some(k) = picture(ui, p, ott, plan, tex, snap, out) {
                    open = Some((region, k));
                }
            } else {
                plan_fact(ui, p, plan);
            }
        });
    });
    open
}

/// The picture of the fact when the skill made one, else the plan's.
fn picture(
    ui: &mut Ui,
    p: &Palette,
    ott: &Ott,
    plan: &OttPlan,
    tex: &mut ShotTextures,
    snap: &Snapshot,
    out: &mut Vec<Command>,
) -> Option<usize> {
    let list = &ott.shots.as_ref()?.shots;
    for name in [review_shot_name(&plan.key), plan.key.clone()] {
        let Some(i) = ott.shot_index(&name) else {
            continue;
        };
        let view = tex.view(ui.ctx(), snap, &list[i].path, out);
        // The place of the fact's picture is a convention: no file, no frame.
        if view == ShotView::Missing && name != plan.key {
            continue;
        }
        return shots::frame(ui, p, view, &list[i], ui.available_width()).then_some(i);
    }
    None
}

fn plan_fact(ui: &mut Ui, p: &Palette, plan: &OttPlan) {
    ui.spacing_mut().item_spacing.y = space::S4;
    let Some(rv) = plan.review.as_ref() else {
        kit::para(ui, txt(t("desk.pf.ottNoReview"), text::BASE, p.fg_muted));
        for x in plan.poi() {
            kit::para(ui, txt(format!("{}: {}", x.thesis, x.plan), text::MD, p.fg));
        }
        return;
    };
    if !rv.summary.is_empty() {
        kit::para(ui, bold(&rv.summary, text::BASE, p.fg));
    }
    if !rv.theses.is_empty() {
        // Three text columns share the row; the mark keeps its own 20 px.
        // The fact is the longest text: it gets half of the row.
        let free = (ui.available_width() - 20.0 - 3.0 * space::S5).max(270.0);
        let widths = [free * 0.2, free * 0.3, free * 0.5];
        egui::Grid::new(("planfact-theses", &plan.key))
            .num_columns(4)
            .striped(true)
            .spacing([space::S5, space::S2])
            .show(ui, |ui| {
                ui.label("");
                for k in ["desk.pf.colPoint", "desk.pf.colPlan", "desk.pf.colFact"] {
                    ui.label(txt(t(k), text::XS, p.fg_muted));
                }
                ui.end_row();
                for x in &rv.theses {
                    let (mark, c) = match x.ok {
                        Some(true) => ("✓", p.ok),
                        Some(false) => ("✗", p.err),
                        None => ("·", p.fg_muted),
                    };
                    ui.label(bold(mark, text::BASE, c));
                    for (k, (s, color)) in
                        [(&x.thesis, p.fg), (&x.plan, p.fg_muted), (&x.fact, p.fg)]
                            .into_iter()
                            .enumerate()
                    {
                        ui.scope(|ui| {
                            let w = widths[k];
                            ui.set_min_width(w);
                            ui.set_max_width(w);
                            ui.add(egui::Label::new(txt(s, text::MD, color)).wrap());
                        });
                    }
                    ui.end_row();
                }
            });
    }
    // Plan and fact parted: why, and what changes in the next plan.
    for x in rv.theses.iter().filter(|x| x.ok == Some(false)) {
        let why: Vec<&str> = [x.tech.as_str(), x.macro_why.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if why.is_empty() && x.action.is_empty() {
            continue;
        }
        kit::tinted(ui, p.bg_elev, |ui| {
            ui.spacing_mut().item_spacing.y = space::S2;
            ui.label(bold(&x.thesis, text::MD, p.fg));
            if !why.is_empty() {
                ui.label(txt(t("desk.pf.why"), text::XS, p.fg_muted));
                kit::para(ui, txt(why.join(" "), text::MD, p.fg));
            }
            if !x.action.is_empty() {
                ui.label(txt(t("desk.pf.change"), text::XS, p.fg_muted));
                kit::para(ui, txt(&x.action, text::MD, p.fg));
            }
        });
    }
    let (ok, n) = rv.held();
    let mut foot = Vec::new();
    if n > 0 {
        foot.push(tf("desk.pf.held", &[("ok", &ok), ("n", &n)]));
    }
    if !plan.path_verdict.is_empty() {
        foot.push(tf("desk.pf.verdict", &[("v", &plan.path_verdict)]));
    }
    if !foot.is_empty() {
        kit::para(ui, txt(foot.join(" "), text::SM, p.fg_muted));
    }
}
