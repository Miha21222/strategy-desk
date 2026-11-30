//! «Настройки → Журнал работы»: where the files are, a button that opens the
//! folder, the «Подробный журнал» switch and what is never written.

use std::path::PathBuf;

use eframe::egui::{self, Ui};

use crate::i18n::t;
use crate::screen::kit::{self, txt, CardKind};
use crate::theme::{text, Palette};

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalView {
    /// The journal's folder (`<data>/logs`); `None` when there is no data dir.
    pub dir: Option<PathBuf>,
    /// `settings.journal_detailed` (on by default).
    pub detailed: bool,
}

impl Default for JournalView {
    fn default() -> Self {
        Self {
            dir: None,
            detailed: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalEvent {
    OpenFolder,
    SetDetailed(bool),
}

pub fn card(ui: &mut Ui, p: &Palette, v: &JournalView) -> Option<JournalEvent> {
    let mut ev = None;
    kit::card(ui, p, Some(t("journal.title")), CardKind::Plain, |ui| {
        kit::para(ui, txt(t("journal.hint"), text::MD, p.fg_muted));
        ui.horizontal(|ui| {
            let path = v
                .dir
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| t("journal.noDir").to_owned());
            if kit::button(ui, p, t("journal.open"), false, v.dir.is_some()).clicked() {
                ev = Some(JournalEvent::OpenFolder);
            }
            ui.add(
                egui::Label::new(txt(path, text::SM, p.fg).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
        let mut on = v.detailed;
        if ui
            .checkbox(&mut on, txt(t("journal.detailed"), text::BASE, p.fg))
            .changed()
        {
            ev = Some(JournalEvent::SetDetailed(on));
        }
        kit::para(ui, txt(t("journal.detailedHint"), text::SM, p.fg_muted));
        kit::para(ui, txt(t("journal.never"), text::SM, p.fg_muted));
    });
    ev
}
