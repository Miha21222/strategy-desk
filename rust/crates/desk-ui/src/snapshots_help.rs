//! kittest tests of stage 7: «Справка» and the update block. desk-app's
//! update half is not there yet, so the states are hand-made (`update::model`).

use desk_core::WindowId;
use eframe::egui::{self, Theme};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;

use crate::app::DeskApp;
use crate::chat::Page;
use crate::snapshots::{has, screen_sized, TODAY};
#[cfg(target_os = "linux")]
use crate::snapshots::{setup, snapshot_options, theme_name};
use crate::update::{BlockReason, UpdateCommand, UpdatePrefs, UpdateState, UpdateView};

fn view(state: UpdateState) -> UpdateView {
    UpdateView {
        state,
        current: "0.3.0".into(),
        checked_at: chrono::DateTime::parse_from_rfc3339("2026-11-29T07:12:00Z")
            .map(|t| t.timestamp_millis())
            .unwrap_or(0),
    }
}

/// Every state the block draws, with a name for the picture (Linux snapshots only).
#[cfg(target_os = "linux")]
fn states() -> Vec<(&'static str, UpdateState)> {
    vec![
        ("idle", UpdateState::Idle),
        ("checking", UpdateState::Checking),
        ("uptodate", UpdateState::UpToDate),
        (
            "available",
            UpdateState::Available {
                version: "0.3.1".into(),
                notes: "### 0.3.1\n\n- Напоминание в трее к началу окна\n- Справка с картинками\n- Исправлен «Пересобрать обзор» при открытом чате".into(),
            },
        ),
        (
            "downloading",
            UpdateState::Downloading {
                version: "0.3.1".into(),
                done: 87 * 1_048_576,
                total: 190 * 1_048_576,
            },
        ),
        (
            "ready",
            UpdateState::Ready {
                version: "0.3.1".into(),
            },
        ),
        (
            "blocked",
            UpdateState::Blocked {
                version: "0.3.1".into(),
                reason: BlockReason::ReviewRunning,
            },
        ),
        (
            "failed",
            UpdateState::Failed {
                error_key: "update.error.network".into(),
                detail: "github.com не ответил".into(),
            },
        ),
    ]
}

fn settings_with(state: UpdateState) -> Harness<'static, DeskApp> {
    let mut h = screen_sized(
        Theme::Light,
        TODAY,
        "2026-10-26",
        Some(WindowId::Eu),
        2600.0,
    );
    h.state_mut().set_update(view(state));
    h.state_mut().chat_mut().page = Page::Settings;
    h
}

#[test]
fn install_goes_out_when_ready_and_waits_when_blocked() {
    let ready = UpdateState::Ready {
        version: "0.3.1".into(),
    };
    let mut h = settings_with(ready);
    h.run();
    assert!(has(&h, "Версия 0.3.0"));
    assert!(has(&h, "Версия 0.3.1 скачана"));
    h.get_by_label("Установить и перезапустить").click();
    h.run();
    assert_eq!(h.state().update_sent, vec![UpdateCommand::InstallUpdate]);
    assert!(h.state().sent.contains(&desk_app::Command::InstallUpdate));

    let blocked = UpdateState::Blocked {
        version: "0.3.1".into(),
        reason: BlockReason::ChatRunning,
    };
    let mut h = settings_with(blocked);
    h.run();
    assert!(has(&h, "установка подождёт: агент ещё отвечает в чате"));
    let b = h.get_by_label("Установить и перезапустить");
    assert!(b.accesskit_node().is_disabled());
    b.click();
    h.run();
    assert!(h.state().update_sent.is_empty());
    assert!(!h.state().sent.contains(&desk_app::Command::InstallUpdate));
}

#[test]
fn check_download_and_the_two_switches() {
    let mut h = settings_with(UpdateState::UpToDate);
    h.run();
    assert!(has(&h, "Это последняя версия"));
    // The sessionid's «Проверить» comes first; the update block's is last.
    h.query_all_by_label("Проверить").last().unwrap().click();
    h.run();
    let avail = UpdateState::Available {
        version: "0.3.1".into(),
        notes: "- новое".into(),
    };
    h.state_mut().set_update(view(avail));
    h.run();
    assert!(has(&h, "новая версия"), "the sidebar's badge");
    h.get_by_label("Скачать").click();
    h.run();
    h.get_by_label("Значок в трее и напоминание к началу окна")
        .click();
    h.run();
    assert_eq!(
        h.state().update_sent,
        vec![
            UpdateCommand::CheckUpdate,
            UpdateCommand::DownloadUpdate,
            UpdateCommand::SavePrefs(UpdatePrefs {
                update_check: true,
                tray_reminder: true
            }),
        ]
    );
    // The switch is saved with the rest of the settings.
    let saved = h.state().sent.iter().any(
        |c| matches!(c, desk_app::Command::SaveSettings(s) if s.tray_reminder && s.update_check),
    );
    assert!(saved);
}

#[test]
fn the_guide_shows_the_rust_desk_and_gives_its_pictures_back() {
    let mut h = screen_sized(
        Theme::Light,
        TODAY,
        "2026-10-26",
        Some(WindowId::Eu),
        1400.0,
    );
    h.state_mut().help_mut().sync = true;
    h.state_mut().chat_mut().page = Page::Help;
    h.run();
    for s in [
        "Справка",
        "Главный экран",
        "Сначала твой взгляд",
        "Мастер настройки",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    assert!(
        h.state_mut().help_mut().live() >= 1,
        "the first picture is decoded"
    );
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Обзор дня")
        .click();
    h.run();
    assert_eq!(
        h.state_mut().help_mut().live(),
        0,
        "textures go with the page"
    );
}

#[test]
fn the_journal_card_says_where_and_switches_the_detail() {
    use crate::journal::card::JournalView;
    let mut h = settings_with(UpdateState::UpToDate);
    h.state_mut().set_journal_dir(Some(std::path::PathBuf::from(
        "/data/strategy-desk-rs/logs",
    )));
    h.run();
    for s in [
        "Журнал работы",
        "Открыть папку",
        "/data/strategy-desk-rs/logs",
        "Никогда не пишется: пароли, sessionid, текст чатов и ответов.",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    let detailed_saves = |h: &Harness<'static, DeskApp>| -> Vec<bool> {
        h.state()
            .sent
            .iter()
            .filter_map(|c| match c {
                desk_app::Command::SaveSettings(s) => Some(s.journal_detailed),
                _ => None,
            })
            .collect()
    };
    h.get_by_label("Подробный журнал").click();
    h.run();
    assert_eq!(detailed_saves(&h), vec![false]);
    // The pick shows before desk-app's snapshot brings it back.
    assert_eq!(
        h.get_by_label("Подробный журнал")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    h.get_by_label("Подробный журнал").click();
    h.run();
    assert_eq!(detailed_saves(&h), vec![false, true]);

    // The card alone: no folder = the button is off; a folder = it answers.
    for (dir, enabled) in [(None, false), (Some("/x/logs"), true)] {
        let v = JournalView {
            dir: dir.map(std::path::PathBuf::from),
            detailed: true,
        };
        let mut h = journal_harness(Theme::Light, v);
        h.run();
        let b = h.get_by_label("Открыть папку");
        assert_eq!(!b.accesskit_node().is_disabled(), enabled);
        b.click();
        h.run();
        let want = enabled.then_some(crate::journal::card::JournalEvent::OpenFolder);
        assert_eq!(h.state().1, want);
    }
}

type JournalState = (
    crate::journal::card::JournalView,
    Option<crate::journal::card::JournalEvent>,
);

fn journal_harness(
    theme: Theme,
    v: crate::journal::card::JournalView,
) -> Harness<'static, JournalState> {
    Harness::builder()
        .with_size(egui::vec2(720.0, 250.0))
        .with_theme(theme)
        .with_context_setup(crate::snapshots::setup)
        .build_ui_state(
            |ui, st: &mut JournalState| {
                let p = crate::theme::Palette::of(ui);
                egui::Frame::new()
                    .fill(p.bg_chat)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(ev) = crate::journal::card::card(ui, &p, &st.0) {
                            st.1 = Some(ev);
                        }
                    });
            },
            (v, None),
        )
}

/// The journal card in both themes.
#[cfg(target_os = "linux")]
#[test]
fn journal_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        let v = crate::journal::card::JournalView {
            dir: Some(std::path::PathBuf::from(
                "/home/trader/.local/share/strategy-desk-rs/logs",
            )),
            detailed: true,
        };
        let mut h = journal_harness(theme, v);
        h.run();
        let name = format!("journal_{}", theme_name(theme));
        results.add(h.try_snapshot_options(name, &snapshot_options()));
    }
}

/// «Справка» in both themes (the first screen).
#[cfg(target_os = "linux")]
#[test]
fn help_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        let mut h = screen_sized(theme, TODAY, "2026-10-26", Some(WindowId::Eu), 1000.0);
        h.state_mut().help_mut().sync = true;
        h.state_mut().chat_mut().page = Page::Help;
        h.run();
        h.run();
        let name = format!("help_{}", theme_name(theme));
        results.add(h.try_snapshot_options(name, &snapshot_options()));
    }
    // The page further down (light only): the day's review and «Почему так».
    let mut h = screen_sized(
        Theme::Light,
        TODAY,
        "2026-10-26",
        Some(WindowId::Eu),
        3200.0,
    );
    h.state_mut().help_mut().sync = true;
    h.state_mut().chat_mut().page = Page::Help;
    h.run();
    h.run();
    results.add(h.try_snapshot_options("help_light_long", &snapshot_options()));
    // Scrolled to a section from the contents: the section is lit there and
    // «Наверх» is in the corner (owner, 13.12.2026 19:38).
    let mut h = screen_sized(Theme::Dark, TODAY, "2026-10-26", Some(WindowId::Eu), 1000.0);
    h.state_mut().help_mut().sync = true;
    h.state_mut().chat_mut().page = Page::Help;
    h.run();
    h.state_mut().help_mut().jump = Some(8);
    h.run();
    h.run();
    let lit = h.state_mut().help_mut().current;
    assert_eq!(lit, 8, "the contents follow the scroll");
    h.get_by_label("↑");
    results.add(h.try_snapshot_options("help_dark_scrolled", &snapshot_options()));
    h.get_by_label("↑").click();
    h.run();
    h.run();
    assert!(h.query_by_label("↑").is_none(), "back at the top");
}

/// «?» by a block's title: the hint opens under it and «Подробнее в справке»
/// lands on the block's section (owner, 13.12.2026 20:16).
#[cfg(target_os = "linux")]
#[test]
fn a_blocks_hint_opens_and_leads_to_its_section_of_the_guide() {
    let mut h = screen_sized(Theme::Dark, TODAY, "2026-09-14", Some(WindowId::Eu), 1400.0);
    h.state_mut().help_mut().sync = true;
    h.run();
    assert!(h.query_by_label("Подробнее в справке").is_none());
    h.get_by_label("Пояснение: Куда смотрит рынок").click();
    h.run();
    h.run();
    h.get_by_label_contains("Шкала сводит все доводы в одно число");
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(h.try_snapshot_options("hint_dark", &snapshot_options()));
    h.get_by_label("Подробнее в справке").click();
    // The page scrolls to the section over a few frames.
    h.run_steps(12);
    assert_eq!(h.state_mut().chat_mut().page, Page::Help);
    let help = h.state_mut().help_mut();
    assert_eq!(help.current, 6, "«Куда смотрит рынок и почему так»");
    // The guide's own cards carry no «?».
    assert!(h.query_by_label_contains("Пояснение:").is_none());
}

/// The update block alone, in every state and both themes.
#[cfg(target_os = "linux")]
#[test]
fn update_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for (name, state) in states() {
            let up = view(state);
            let mut h = Harness::builder()
                .with_size(egui::vec2(720.0, 330.0))
                .with_theme(theme)
                .with_context_setup(setup)
                .build_ui_state(
                    |ui, up: &mut UpdateView| {
                        let p = crate::theme::Palette::of(ui);
                        egui::Frame::new()
                            .fill(p.bg_chat)
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let mut out = Vec::new();
                                let mut notes = crate::update::view::NotesCache::default();
                                crate::update::view::card(
                                    ui,
                                    &p,
                                    up,
                                    UpdatePrefs::default(),
                                    &mut notes,
                                    &mut out,
                                );
                            });
                    },
                    up,
                );
            h.run();
            let name = format!("update_{}_{name}", theme_name(theme));
            results.add(h.try_snapshot_options(name, &snapshot_options()));
        }
    }
}
