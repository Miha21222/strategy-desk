//! «?» next to a block's title (owner, 13.12.2026 20:16): a small window with
//! the key notions of the block and a button that opens the block's section
//! of «Справка». A card gets its «?» by its title, so a new card with a title
//! from [`HINTS`] has one without a line of code.

use eframe::egui::{self, Stroke, Ui};

use super::kit::{self, bold, txt};
use crate::i18n::t;
use crate::theme::{space, text, Palette};

/// (the title's i18n key, the hint's i18n key, the `## ` section of GUIDE.md).
/// A title matches when it is the key's text or starts with it («Европа» with
/// the accuracy on the right, «Неделя в пять строк · 07–11.12»); longer keys
/// are looked at first.
pub const HINTS: &[(&str, &str, &str)] = &[
    ("macro.yourReadTitle", "hint.read", "Сначала твой взгляд"),
    ("macro.card.title", "hint.decision", "Обзор окна"),
    ("macro.rememberTitle", "hint.remember", "Обзор окна"),
    ("macro.driftTitle", "hint.drift", "Обзор окна"),
    (
        "macro.whereTitle",
        "hint.where",
        "Куда смотрит рынок и почему так",
    ),
    (
        "macro.whyTitle",
        "hint.why",
        "Куда смотрит рынок и почему так",
    ),
    (
        "macro.discussion",
        "hint.discussion",
        "Куда смотрит рынок и почему так",
    ),
    (
        "macro.groups",
        "hint.groups",
        "Куда смотрит рынок и почему так",
    ),
    (
        "macro.allFactors",
        "hint.allFactors",
        "Куда смотрит рынок и почему так",
    ),
    ("desk.newsCal", "hint.news", "Новости и календарь"),
    ("macro.context", "hint.context", "Новости и календарь"),
    ("desk.pf.ottTitle", "hint.ottFact", "Итог дня"),
    ("desk.ott.title", "hint.ott", "Траектория ОТТ"),
    ("desk.ott.agentPlan", "hint.agentPlan", "Траектория ОТТ"),
    ("macro.planTitle", "hint.plan", "Похожие дни"),
    ("macro.shotsTitle", "hint.shots", "Похожие дни"),
    ("desk.similar.title", "hint.similar", "Похожие дни"),
    ("desk.pf.accTitle", "hint.accuracy", "Итог дня"),
    ("macro.reviewSummary", "hint.summary", "Итог дня"),
    ("desk.pf.change", "hint.change", "Итог дня"),
    ("macro.yourDayTitle", "hint.yourDay", "Итог дня"),
    ("macro.window.eu", "hint.windowFact", "Итог дня"),
    ("macro.window.us", "hint.windowFact", "Итог дня"),
    ("macro.stats", "hint.stats", "Итог дня"),
    ("macro.weightIdeas", "hint.weightIdeas", "Итог дня"),
    ("macro.lessonsLog", "hint.lessons", "Итог дня"),
    ("macro.weekTitle", "hint.week", "Итог дня"),
    ("macro.ideasTitle", "hint.ideas", "Итог дня"),
];

/// The hint of a block by its title: (text key, guide section).
pub fn for_title(title: &str) -> Option<(&'static str, &'static str)> {
    let mut best: Option<(usize, &'static str, &'static str)> = None;
    for (key, hint, sec) in HINTS {
        let name = t(key);
        if title == name {
            return Some((hint, sec));
        }
        if title.starts_with(name) && best.is_none_or(|b| name.len() > b.0) {
            best = Some((name.len(), hint, sec));
        }
    }
    best.map(|(_, h, s)| (h, s))
}

fn jump_id() -> egui::Id {
    egui::Id::NULL.with("desk-help-jump")
}

/// The section of «Справка» a hint asked for on this frame (the app opens it).
pub fn take_jump(ctx: &egui::Context) -> Option<&'static str> {
    ctx.data_mut(|d| d.remove_temp::<&'static str>(jump_id()))
}

/// «?» in a circle after a title; a press opens the hint under it.
pub fn button(ui: &mut Ui, p: &Palette, title: &str, hint: &'static str, section: &'static str) {
    const SIDE: f32 = 18.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(SIDE, SIDE), egui::Sense::click());
    let label = format!("{}: {title}", t("hint.open"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let color = if resp.hovered() || open {
        p.accent
    } else {
        p.fg_muted
    };
    let painter = ui.painter();
    painter.circle_stroke(rect.center(), SIDE / 2.0 - 1.0, Stroke::new(1.2, color));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        egui::FontId::new(text::SM, crate::fonts::bold()),
        color,
    );
    egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(340.0)
        .gap(space::S3)
        .show(|ui| {
            ui.set_max_width(340.0);
            ui.spacing_mut().item_spacing.y = space::S4;
            ui.label(bold(title, text::BASE, p.fg));
            ui.add(egui::Label::new(txt(t(hint), text::MD, p.fg)).wrap());
            if kit::link(ui, p, t("hint.more")).clicked() {
                ui.data_mut(|d| d.insert_temp(jump_id(), section));
                ui.close();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_hint_has_its_words_and_its_section() {
        let guide = include_str!("../../../../../docs/rust/GUIDE.md");
        for (key, hint, sec) in HINTS {
            assert_ne!(t(key), *key, "no title {key}");
            assert_ne!(t(hint), *hint, "no words {hint}");
            assert!(t(hint).chars().count() <= 420, "{hint} is long");
            assert!(guide.contains(&format!("## {sec}\n")), "no section {sec}");
        }
        assert_eq!(
            for_title("Траектория ОТТ: план и факт").unwrap().0,
            "hint.ottFact"
        );
        assert_eq!(for_title("Траектория ОТТ").unwrap().0, "hint.ott");
        assert_eq!(for_title("Европа").unwrap().1, "Итог дня");
        assert!(for_title("Настройки").is_none());
    }
}
