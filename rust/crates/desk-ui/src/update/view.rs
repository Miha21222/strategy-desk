//! «Обновления» in «Настройки»: the version, the last check, one button for
//! the next step, the progress, and why «Установить» waits, in words. Below,
//! the two switches: checking by itself, and the tray reminder.

use std::sync::Arc;

use eframe::egui::{self, Ui};

use super::{BlockReason, UpdateCommand, UpdatePrefs, UpdateState, UpdateView};
use crate::chat::markdown::{self, Doc};
use crate::connect::diag::say;
use crate::connect::kyiv_hm_ms;
use crate::i18n::{t, tf};
use crate::screen::kit::{self, bold, txt, CardKind};
use crate::theme::{text, Palette};

/// The parsed release notes, kept while they stay the same.
#[derive(Debug, Default)]
pub struct NotesCache(Option<(String, Arc<Doc>)>);

impl NotesCache {
    fn get(&mut self, notes: &str) -> Arc<Doc> {
        match &self.0 {
            Some((src, d)) if src == notes => d.clone(),
            _ => {
                let d = Arc::new(Doc::of(notes));
                self.0 = Some((notes.to_owned(), d.clone()));
                d
            }
        }
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.0}", bytes as f64 / 1_048_576.0)
}

pub fn reason_key(r: BlockReason) -> &'static str {
    match r {
        BlockReason::ChatRunning => "upd.reason.chat",
        BlockReason::TaskRunning => "upd.reason.task",
        BlockReason::ReviewRunning => "upd.reason.review",
    }
}

/// The state line under the version.
pub fn state_line(up: &UpdateView) -> String {
    match &up.state {
        UpdateState::Idle => String::new(),
        UpdateState::Checking => t("upd.checking").to_owned(),
        UpdateState::UpToDate => t("upd.upToDate").to_owned(),
        UpdateState::Available { version, .. } => tf("upd.available", &[("v", version)]),
        UpdateState::Downloading {
            version,
            done,
            total,
        } => tf(
            "upd.downloading",
            &[("v", version), ("done", &mb(*done)), ("total", &mb(*total))],
        ),
        UpdateState::Ready { version } => tf("upd.ready", &[("v", version)]),
        UpdateState::Blocked { version, reason } => tf(
            "upd.blocked",
            &[("v", version), ("reason", &t(reason_key(*reason)))],
        ),
        UpdateState::Failed { error_key, detail } => {
            let vars = std::collections::BTreeMap::from([("detail".to_owned(), detail.clone())]);
            let key = if error_key.is_empty() || t(error_key) == error_key.as_str() {
                "upd.failed"
            } else {
                error_key.as_str()
            };
            say(key, &vars)
        }
    }
}

pub fn card(
    ui: &mut Ui,
    p: &Palette,
    up: &UpdateView,
    prefs: UpdatePrefs,
    notes: &mut NotesCache,
    out: &mut Vec<UpdateCommand>,
) {
    kit::card(ui, p, Some(t("upd.title")), CardKind::Plain, |ui| {
        ui.horizontal(|ui| {
            ui.label(bold(
                tf("upd.current", &[("v", &up.current)]),
                text::BASE,
                p.fg,
            ));
            let checked = if up.checked_at > 0 {
                tf("upd.checkedAt", &[("time", &kyiv_hm_ms(up.checked_at))])
            } else {
                t("upd.never").to_owned()
            };
            ui.label(txt(checked, text::SM, p.fg_muted));
        });
        let line = state_line(up);
        if !line.is_empty() {
            let color = match up.state {
                UpdateState::Failed { .. } => p.err,
                UpdateState::Blocked { .. } => p.warn,
                UpdateState::Available { .. } | UpdateState::Ready { .. } => p.accent,
                UpdateState::UpToDate => p.ok,
                _ => p.fg_muted,
            };
            ui.add(egui::Label::new(bold(line, text::MD, color)).wrap());
        }
        if let UpdateState::Downloading { done, total, .. } = up.state {
            let frac = if total > 0 {
                done as f32 / total as f32
            } else {
                0.0
            };
            kit::meter(ui, p, frac, p.accent_solid, false);
        }
        if let UpdateState::Available { notes: n, .. } = &up.state {
            if !n.trim().is_empty() {
                let doc = notes.get(n);
                egui::ScrollArea::vertical()
                    .id_salt("update-notes")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| markdown::show(ui, p, &doc));
            }
        }
        ui.horizontal(|ui| match &up.state {
            UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed { .. } => {
                if kit::button(ui, p, t("upd.check"), false, true).clicked() {
                    out.push(UpdateCommand::CheckUpdate);
                }
            }
            UpdateState::Checking => {
                kit::button(ui, p, t("upd.checking"), false, false);
            }
            UpdateState::Available { .. } => {
                if kit::button(ui, p, t("upd.download"), true, true).clicked() {
                    out.push(UpdateCommand::DownloadUpdate);
                }
            }
            UpdateState::Downloading { .. } => {
                kit::button(ui, p, t("upd.install"), false, false);
            }
            UpdateState::Ready { .. } | UpdateState::Blocked { .. } => {
                let ready = matches!(up.state, UpdateState::Ready { .. });
                if kit::button(ui, p, t("upd.install"), ready, ready).clicked() {
                    out.push(UpdateCommand::InstallUpdate);
                }
            }
        });
        let mut auto = prefs.update_check;
        if ui
            .checkbox(&mut auto, txt(t("upd.auto"), text::BASE, p.fg))
            .changed()
        {
            out.push(UpdateCommand::SavePrefs(UpdatePrefs {
                update_check: auto,
                ..prefs
            }));
        }
    });
}

/// The tray reminder switch (TZ item 24, off until the owner says yes).
pub fn tray_card(ui: &mut Ui, p: &Palette, prefs: UpdatePrefs, out: &mut Vec<UpdateCommand>) {
    kit::card(ui, p, Some(t("tray.title")), CardKind::Plain, |ui| {
        let mut on = prefs.tray_reminder;
        if ui
            .checkbox(&mut on, txt(t("tray.switch"), text::BASE, p.fg))
            .changed()
        {
            out.push(UpdateCommand::SavePrefs(UpdatePrefs {
                tray_reminder: on,
                ..prefs
            }));
        }
        kit::para(ui, txt(t("tray.hint"), text::SM, p.fg_muted));
    });
}
