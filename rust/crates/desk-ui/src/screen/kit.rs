//! Small building blocks of the macro screen, after `cards.css` and
//! `macro.css`: cards, captions, chips, segmented buttons, bullet lists.

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Margin, Response, RichText, Sense, Shadow, Stroke, Ui,
};

use crate::fonts;
use crate::i18n::t;
use crate::theme::{radius, space, text, Palette};

/// Text at a size and colour.
pub fn txt(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    // Leading 1.4: wrapped Russian text at 12–15 px reads as a block, not as
    // a stack of lines (design review of 13.12.2026).
    RichText::new(s)
        .size(size)
        .color(color)
        .line_height(Some((size * 1.4).round()))
}

/// Semibold text (Inter SemiBold).
pub fn bold(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    txt(s, size, color).family(fonts::bold())
}

/// A wrapped label.
/// The longest line of running text: about 95 characters at the base size.
pub const MEASURE: f32 = 760.0;

pub fn para(ui: &mut Ui, r: RichText) -> Response {
    // A line over the whole 1500 px card loses the eye on the way back.
    let w = ui.available_width().min(MEASURE);
    ui.scope(|ui| {
        ui.set_max_width(w);
        ui.add(egui::Label::new(r).wrap())
    })
    .inner
}

/// `.macro .sub`: a small muted caption above a block.
pub fn sub(ui: &mut Ui, p: &Palette, s: &str) {
    ui.label(bold(s.to_uppercase(), text::SM, p.fg_muted));
}

/// The look of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CardKind {
    #[default]
    Plain,
    /// A question to the owner (`.card.human.ask`): accent border.
    Ask,
    /// `.card.memo`: the memory cards, a quieter head.
    Memo,
    /// A section of «Справка»: plain, and never with a «?» of its own.
    Doc,
}

/// `.card` with an optional `.card-head`; `extra` paints on the right of the head.
pub fn card<R>(
    ui: &mut Ui,
    p: &Palette,
    title: Option<&str>,
    kind: CardKind,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    card_ex(ui, p, title, kind, |_| {}, body)
}

pub fn card_ex<R>(
    ui: &mut Ui,
    p: &Palette,
    title: Option<&str>,
    kind: CardKind,
    extra: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let r = radius::MD;
    let border = match kind {
        CardKind::Ask => p.accent,
        _ => p.border,
    };
    Frame::new()
        .fill(p.bg_raised)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(r))
        .shadow(Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 60 } else { 16 }),
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(title) = title {
                let head_fill = match kind {
                    CardKind::Ask => p.accent_soft,
                    _ => p.bg_elev,
                };
                let head = Frame::new()
                    .fill(head_fill)
                    .corner_radius(CornerRadius {
                        nw: r - 1,
                        ne: r - 1,
                        sw: 0,
                        se: 0,
                    })
                    .inner_margin(Margin::symmetric(space::S6 as i8, space::S3 as i8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(bold(title, text::LG, p.fg));
                            if kind != CardKind::Doc {
                                if let Some((hint, sec)) = super::hints::for_title(title) {
                                    super::hints::button(ui, p, title, hint, sec);
                                }
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), extra);
                        });
                    })
                    .response;
                ui.painter().hline(
                    head.rect.x_range(),
                    head.rect.bottom(),
                    Stroke::new(1.0, p.border),
                );
            }
            // A card in an equal-height row ([`grid2_cells`]) fills up to the
            // height its neighbour had on the last frame.
            let fill_to = ui
                .ctx()
                .data_mut(|d| d.remove_temp::<f32>(row_fill_id()))
                .unwrap_or(0.0);
            let out = Frame::new()
                .inner_margin(Margin::symmetric(space::S6 as i8, space::S5 as i8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = space::S5;
                    body(ui)
                })
                .inner;
            let natural = ui.min_rect().height();
            ui.ctx().data_mut(|d| d.insert_temp(row_last_id(), natural));
            if fill_to > natural + 0.5 {
                ui.allocate_space(egui::vec2(ui.available_width(), fill_to - natural));
            }
            out
        })
        .inner
}

fn row_fill_id() -> egui::Id {
    egui::Id::NULL.with("desk-row-fill")
}

fn row_last_id() -> egui::Id {
    egui::Id::NULL.with("desk-row-last")
}

/// A tinted box (`.mlight`, `.demo-banner`, `.todo .cancel`).
pub fn tinted<R>(ui: &mut Ui, fill: Color32, body: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(radius::SM))
        .inner_margin(Margin::symmetric(space::S6 as i8, space::S4 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
}

/// How a chip is tinted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Warn,
    Neutral,
    Accent,
}

pub fn tone_colors(p: &Palette, tone: Tone) -> (Color32, Color32) {
    match tone {
        Tone::Good => (p.ok_soft, p.ok),
        Tone::Bad => (p.err_soft, p.err),
        Tone::Warn => (p.warn_soft, p.warn),
        Tone::Neutral => (p.bg_elev, p.fg_muted),
        Tone::Accent => (p.accent_solid, p.accent_fg),
    }
}

/// `.chip` / `.fhit` / `.wt-badge`: a pill with text.
pub fn chip(ui: &mut Ui, p: &Palette, s: &str, tone: Tone, size: f32) -> Response {
    let (fill, fg) = tone_colors(p, tone);
    Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(space::S4 as i8, 1))
        .show(ui, |ui| ui.label(bold(s, size, fg)))
        .response
}

/// `.seg`: a row of mutually exclusive buttons. Returns the index clicked.
pub fn seg(
    ui: &mut Ui,
    p: &Palette,
    items: &[(&str, Tone)],
    selected: Option<usize>,
    big: bool,
) -> Option<usize> {
    let mut clicked = None;
    let size = if big { text::LG } else { text::MD };
    let pad = if big {
        egui::vec2(space::S8, space::S4)
    } else {
        egui::vec2(space::S6, space::S2)
    };
    Frame::new()
        .stroke(Stroke::new(1.0, p.border_control))
        .corner_radius(CornerRadius::same(radius::SM))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().button_padding = pad;
            ui.horizontal(|ui| {
                for (i, (label, tone)) in items.iter().enumerate() {
                    let on = selected == Some(i);
                    let (fill, fg) = if on {
                        match tone {
                            Tone::Good => (p.ok_soft, p.ok),
                            Tone::Bad => (p.err_soft, p.err),
                            _ => (p.accent_soft, p.accent),
                        }
                    } else {
                        (Color32::TRANSPARENT, p.fg)
                    };
                    let label = if on {
                        bold(*label, size, fg)
                    } else {
                        txt(*label, size, fg)
                    };
                    let b = egui::Button::new(label)
                        .fill(fill)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::ZERO)
                        .selected(on);
                    if ui.add(b).clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
    clicked
}

/// A plain button in the desk style; `primary` is the filled accent one.
pub fn button(ui: &mut Ui, p: &Palette, s: &str, primary: bool, enabled: bool) -> Response {
    let b = if primary && enabled {
        egui::Button::new(bold(s, text::BASE, p.accent_fg)).fill(p.accent_solid)
    } else {
        egui::Button::new(txt(s, text::BASE, if enabled { p.fg } else { p.fg_muted }))
    };
    ui.add_enabled(enabled, b)
}

/// A text-only button (`button.link` / `.ghost`).
pub fn link(ui: &mut Ui, p: &Palette, s: &str) -> Response {
    ui.add(egui::Button::new(txt(s, text::MD, p.accent)).frame(false))
}

/// `<ul>`: one wrapped line per item with a dot.
pub fn bullets(ui: &mut Ui, p: &Palette, items: &[String], size: f32) {
    for x in items {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S3;
            ui.label(txt("•", size, p.fg_muted));
            ui.add(egui::Label::new(txt(x, size, p.fg)).wrap());
        });
    }
}

/// `<ol>`.
pub fn numbered(ui: &mut Ui, p: &Palette, items: &[String], size: f32) {
    for (i, x) in items.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S3;
            ui.label(bold(format!("{}.", i + 1), size, p.fg_muted));
            ui.add(egui::Label::new(txt(x, size, p.fg)).wrap());
        });
    }
}

/// A coloured left rule beside a block (`.opinion`, `.talk`).
pub fn ruled<R>(ui: &mut Ui, color: Color32, body: impl FnOnce(&mut Ui) -> R) -> R {
    let inner = Frame::new()
        .inner_margin(Margin {
            left: space::S5 as i8,
            right: 0,
            top: 2,
            bottom: 2,
        })
        .show(ui, body);
    let r = inner.response.rect;
    ui.painter()
        .vline(r.left() + 1.5, r.y_range(), Stroke::new(3.0, color));
    inner.inner
}

/// `ui.columns` with plain top-down columns: egui's own columns are
/// justified, and justified layouts stretch wrapped text to both edges.
pub fn columns(ui: &mut Ui, n: usize, mut cell: impl FnMut(usize, &mut Ui)) {
    ui.columns(n, |cols| {
        for (i, col) in cols.iter_mut().enumerate() {
            col.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| cell(i, ui));
        }
    });
}

/// `n` columns when each gets at least `min_col` points, else the cells one
/// under the other (narrow windows, Windows scaling 125–150 %).
pub fn columns_or_stack(ui: &mut Ui, n: usize, min_col: f32, mut cell: impl FnMut(usize, &mut Ui)) {
    let gap = ui.spacing().item_spacing.x;
    if ui.available_width() >= n as f32 * min_col + (n.saturating_sub(1)) as f32 * gap {
        columns(ui, n, cell);
    } else {
        for i in 0..n {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| cell(i, ui));
        }
    }
}

/// Two cards side by side when there is room (`.macro-grid`: columns of at
/// least 360 px), else one under the other.
pub fn grid2(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    if w >= 2.0 * 360.0 + space::S6 {
        let (mut left, mut right) = (Some(left), Some(right));
        columns(ui, 2, |i, ui| {
            ui.spacing_mut().item_spacing.y = space::S6;
            if i == 0 {
                if let Some(f) = left.take() {
                    f(ui);
                }
            } else if let Some(f) = right.take() {
                f(ui);
            }
        });
    } else {
        left(ui);
        right(ui);
    }
}

/// [`grid2`] with one closure that gets the cell index (0 = left, 1 = right),
/// for cells that share mutable state.
pub fn grid2_cells(ui: &mut Ui, mut cell: impl FnMut(&mut Ui, usize)) {
    let w = ui.available_width();
    if w >= 2.0 * 360.0 + space::S6 {
        // Equal heights: each cell's first card fills up to the taller of the
        // two as measured on the last frame (owner, 13.12.2026: no ragged row).
        let id = ui.next_auto_id().with("row-heights");
        let prev: [f32; 2] = ui.ctx().data(|d| d.get_temp(id)).unwrap_or([0.0; 2]);
        let target = prev[0].max(prev[1]);
        let mut now = [0.0_f32; 2];
        columns(ui, 2, |i, ui| {
            ui.spacing_mut().item_spacing.y = space::S6;
            ui.ctx().data_mut(|d| {
                d.insert_temp(row_fill_id(), target);
                d.remove_temp::<f32>(row_last_id());
            });
            cell(ui, i);
            now[i] = ui.ctx().data_mut(|d| {
                d.remove_temp::<f32>(row_fill_id());
                d.remove_temp::<f32>(row_last_id()).unwrap_or(0.0)
            });
        });
        if now != prev {
            ui.ctx().data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
    } else {
        cell(ui, 0);
        cell(ui, 1);
    }
}

/// Two columns of unequal width: the left one gets `left_frac` of the row
/// (never less than `min_left`), the right one the rest. When the row is
/// narrower than `min_left + min_right`, `cell(ui, 0, false)` and
/// `cell(ui, 1, false)` draw one under the other. The last argument says
/// whether the columns stand side by side, so a caller can move a card
/// between them on a narrow window.
pub fn split2(
    ui: &mut Ui,
    left_frac: f32,
    min_left: f32,
    min_right: f32,
    mut cell: impl FnMut(&mut Ui, usize, bool),
) {
    let gap = space::S6;
    let w = ui.available_width();
    if w < min_left + min_right + gap {
        cell(ui, 0, false);
        cell(ui, 1, false);
        return;
    }
    let left_w = ((w - gap) * left_frac).clamp(min_left, w - gap - min_right);
    let right_w = w - gap - left_w;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (i, cw) in [(0, left_w), (1, right_w)] {
            ui.allocate_ui_with_layout(
                egui::vec2(cw, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(cw);
                    ui.spacing_mut().item_spacing.y = space::S6;
                    cell(ui, i, true);
                },
            );
        }
    });
}

/// A rounded bar from 0 to `frac` of the width (`.stat-track`).
pub fn meter(ui: &mut Ui, p: &Palette, frac: f32, fill: Color32, mid_line: bool) -> Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), Sense::hover());
    let painter = ui.painter_at(rect.expand(3.0));
    painter.rect_filled(rect, CornerRadius::same(radius::XS), p.track);
    let mut bar = rect;
    bar.set_width(rect.width() * frac.clamp(0.0, 1.0));
    painter.rect_filled(bar, CornerRadius::same(radius::XS), fill);
    if mid_line {
        let x = rect.center().x;
        painter.vline(
            x,
            rect.top() - 2.0..=rect.bottom() + 2.0,
            Stroke::new(1.0, p.fg_muted),
        );
    }
    resp
}

/// A page's scroll area. It goes with [`to_top`]: a press on «Наверх» is
/// remembered under `salt` and the next frame starts from the top (egui keeps
/// the offset to itself, so the button cannot set it directly).
pub fn page_scroll(ui: &Ui, salt: &'static str) -> egui::ScrollArea {
    let area = egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false);
    let asked = ui.data_mut(|d| d.remove_temp::<bool>(to_top_id(salt)));
    if asked == Some(true) {
        area.vertical_scroll_offset(0.0)
    } else {
        area
    }
}

fn to_top_id(salt: &'static str) -> egui::Id {
    egui::Id::NULL.with(("desk-to-top", salt))
}

/// «Наверх»: a round button in the corner of a scrolled page once it is a
/// screen or so down (owner, 13.12.2026 19:38). Call it right after the
/// [`page_scroll`] area of the same `salt`, with what `show` returned.
pub fn to_top<R>(
    ui: &mut Ui,
    p: &Palette,
    salt: &'static str,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
) {
    const FROM: f32 = 600.0;
    const SIDE: f32 = 38.0;
    if out.state.clamped_offset().y < FROM {
        return;
    }
    let corner = out.inner_rect.right_bottom() - egui::vec2(SIDE + space::S12, SIDE + space::S8);
    let rect = egui::Rect::from_min_size(corner, egui::vec2(SIDE, SIDE));
    let b = egui::Button::new(bold("↑", text::LG, p.fg))
        .fill(p.bg_elev)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same((SIDE / 2.0) as u8));
    if ui.put(rect, b).on_hover_text(t("desk.toTop")).clicked() {
        ui.data_mut(|d| d.insert_temp(to_top_id(salt), true));
        ui.ctx().request_repaint();
    }
}
