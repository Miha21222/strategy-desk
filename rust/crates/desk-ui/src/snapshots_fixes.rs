//! kittest tests of the TradingView ladder («Исправить» on its row) and the
//! «Сообщить об ошибке» dialog. desk-app's halves are not there yet, so the
//! states are hand-made (`tvfix::model`, `report::model`, mirrors).

use std::path::PathBuf;

use desk_core::WindowId;
use eframe::egui::{self, accesskit::Role, Theme};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;

use crate::app::DeskApp;
use crate::chat::Page;
use crate::connect::SettingsTab;
use crate::report::{ReportCommand, ReportState, ReportView, MAX_SHOTS};
use crate::snapshots::{has, screen_sized, TODAY};
#[cfg(target_os = "linux")]
use crate::snapshots::{snapshot_options, theme_name};
use crate::snapshots_connect::sample_conn;
use crate::tvfix::{StepLine, StepState, TvFixCommand, TvFixState, TvFixView, NOT_INSTALLED};

fn step(id: &str, state: StepState, detail: &str) -> StepLine {
    StepLine {
        step: id.into(),
        state,
        detail: detail.into(),
    }
}

/// The ladder's states, named for the pictures.
fn ladders() -> Vec<(&'static str, TvFixView)> {
    let found = step("find_exe", StepState::Ok, "TradingView.exe");
    let flagless = step("check_running", StepState::Ok, "без порта");
    vec![
        (
            "running",
            TvFixView {
                state: TvFixState::Running {
                    step: "wait_port".into(),
                },
                steps: vec![
                    found.clone(),
                    step("check_running", StepState::Ok, "не запущен"),
                    step("close", StepState::Skipped, ""),
                    step("launch", StepState::Ok, ""),
                    step("wait_port", StepState::Running, "9222"),
                ],
            },
        ),
        (
            "confirm",
            TvFixView {
                state: TvFixState::NeedsConfirm {
                    question_key: "tvfix.confirm.restart".into(),
                    vars: Vec::new(),
                },
                steps: vec![found.clone(), flagless.clone()],
            },
        ),
        (
            "fixed",
            TvFixView {
                state: TvFixState::Fixed,
                steps: vec![
                    found.clone(),
                    flagless.clone(),
                    step("close", StepState::Ok, ""),
                    step("launch", StepState::Ok, ""),
                    step("wait_port", StepState::Ok, "9222"),
                    step("check_chart", StepState::Ok, ""),
                ],
            },
        ),
        (
            "failed",
            TvFixView {
                state: TvFixState::Failed {
                    error_key: "tvfix.error.port_timeout".into(),
                    detail: "30 с".into(),
                },
                steps: vec![
                    found,
                    flagless,
                    step("close", StepState::Ok, ""),
                    step("launch", StepState::Ok, ""),
                    step("wait_port", StepState::Failed, "9222"),
                ],
            },
        ),
        (
            "missing",
            TvFixView {
                state: TvFixState::Failed {
                    error_key: NOT_INSTALLED.into(),
                    detail: String::new(),
                },
                steps: vec![step("find_exe", StepState::Failed, "")],
            },
        ),
    ]
}

fn ladder(name: &str) -> TvFixView {
    ladders()
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
        .unwrap()
}

fn diagnostics(theme: Theme, tvfix: Option<TvFixView>, height: f32) -> Harness<'static, DeskApp> {
    let mut h = screen_sized(theme, TODAY, "2026-10-26", Some(WindowId::Eu), height);
    h.state_mut().set_conn(sample_conn());
    if let Some(v) = tvfix {
        h.state_mut().set_tvfix(v);
    }
    h.state_mut().chat_mut().page = Page::Settings;
    h.state_mut().conn_ui_mut().tab = SettingsTab::Diagnostics;
    h
}

/// The TradingView row's «Исправить» (on the line of its name).
fn tv_fix<'a>(h: &'a Harness<'_, DeskApp>) -> egui_kittest::Node<'a> {
    let rows: Vec<_> = h.query_all_by_label("Исправить").collect();
    rows.into_iter()
        .find(|n| {
            // The button sits on the row named «TradingView».
            let r = n.rect();
            h.query_all_by_label("TradingView Desktop")
                .any(|t| (t.rect().center().y - r.center().y).abs() < 12.0)
        })
        .expect("the TradingView row has «Исправить»")
}

#[test]
fn fix_on_the_tradingview_row_starts_the_ladder() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.run();
    tv_fix(&h).click();
    h.run();
    assert_eq!(h.state().tvfix_sent, vec![TvFixCommand::Fix]);
    assert!(
        !h.state()
            .sent
            .contains(&desk_app::Command::LaunchTradingView),
        "the ladder replaces the single launch"
    );
    // While it runs, the button waits.
    h.state_mut().set_tvfix(ladder("running"));
    h.run();
    assert!(tv_fix(&h).accesskit_node().is_disabled());
    for s in [
        "Ищу TradingView Desktop",
        "Жду, пока откроется порт",
        "9222",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
}

#[test]
fn the_question_answers_yes_or_no() {
    for (button, yes) in [("Да", true), ("Нет", false)] {
        let mut h = diagnostics(Theme::Light, Some(ladder("confirm")), 1400.0);
        h.run();
        assert!(has(&h, "TradingView открыт без порта отладки"));
        h.get_by_role_and_label(Role::Button, button).click();
        h.run();
        assert_eq!(h.state().tvfix_sent, vec![TvFixCommand::Confirm(yes)]);
    }
}

#[test]
fn a_missing_tradingview_offers_the_download() {
    let mut h = diagnostics(Theme::Light, Some(ladder("missing")), 1400.0);
    h.run();
    assert!(has(&h, "TradingView Desktop не нашёлся"));
    h.get_by_label("Установить TradingView").click();
    h.run();
    assert_eq!(
        h.state().tvfix_sent,
        vec![TvFixCommand::OpenUrl(crate::tvfix::TV_DOWNLOAD_URL.into())]
    );
}

#[test]
fn a_failed_ladder_reports_with_the_subject_and_the_steps() {
    let mut h = diagnostics(Theme::Light, Some(ladder("failed")), 1400.0);
    h.run();
    assert!(has(
        &h,
        "TradingView запущен, но порт так и не открылся: 30 с"
    ));
    assert!(!has(&h, "Установить TradingView"), "the exe is there");
    h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .click();
    h.run();
    h.run();
    let ui = h.state_mut().report_ui_mut();
    assert!(ui.open);
    assert_eq!(ui.subject, "TradingView не исправился");
    assert!(ui.body.contains("порт так и не открылся"), "{}", ui.body);
    assert!(
        ui.body.contains("✗ Жду, пока откроется порт: 9222"),
        "{}",
        ui.body
    );
    ui.email = "owner@example.com".into();
    h.run();
    assert!(has(&h, "Приложить журнал работы"));
    assert!(has(&h, "паролей, sessionid и текста чатов в нём не бывает"));
    h.get_by_role_and_label(Role::Button, "Отправить").click();
    h.run();
    let sent = &h.state().report_sent;
    assert_eq!(sent.len(), 1, "{sent:?}");
    let ReportCommand::Send(r) = &sent[0] else {
        panic!("{sent:?}")
    };
    assert_eq!(r.subject, "TradingView не исправился");
    assert!(r.attach_journal && r.screenshots.is_empty());
    assert_eq!(r.email.as_deref(), Some("owner@example.com"));
    assert_eq!(r.context.as_ref().map(|c| c.area.as_str()), Some("tvfix"));
}

#[test]
fn the_dialog_opens_from_settings_and_help_and_says_how_it_went() {
    let mut h = diagnostics(Theme::Light, None, 2600.0);
    h.state_mut().conn_ui_mut().tab = SettingsTab::Settings;
    h.run();
    h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .click();
    h.run();
    {
        let ui = h.state_mut().report_ui_mut();
        assert!(ui.open && ui.subject.is_empty() && ui.body.is_empty());
    }
    // Nothing to send without words.
    let send = h.get_by_role_and_label(Role::Button, "Отправить");
    assert!(send.accesskit_node().is_disabled());
    h.state_mut().report_ui_mut().body = "Шкала не обновилась после 09:30".into();
    h.run();
    h.get_by_role_and_label(Role::Button, "Отправить").click();
    h.run();
    h.state_mut().set_report(ReportView {
        state: ReportState::Sending,
    });
    // The spinner keeps painting: a few steps, not `run`.
    h.run_steps(3);
    assert!(has(&h, "Отправляю…"));
    assert!(h
        .get_by_role_and_label(Role::Button, "Отправить")
        .accesskit_node()
        .is_disabled());
    h.state_mut().set_report(ReportView {
        state: ReportState::Sent {
            id: "R-1042".into(),
        },
    });
    h.run();
    assert!(has(&h, "Отправлено, спасибо · номер R-1042"));
    h.get_by_role_and_label(Role::Button, "Закрыть").click();
    h.run();
    assert!(!h.state_mut().report_ui_mut().open);

    // «Справка» has it in its top bar.
    h.state_mut().chat_mut().page = Page::Help;
    h.run();
    h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .click();
    h.run();
    assert!(h.state_mut().report_ui_mut().open);
    assert_eq!(h.state_mut().report_ui_mut().from, "help");
}

#[test]
fn not_configured_offers_the_file() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.run();
    h.state_mut().report_ui_mut().dir = Some(PathBuf::from("/data/reports"));
    h.state_mut().report_ui_mut().open("settings", None);
    h.state_mut().report_ui_mut().body = "текст".into();
    h.run();
    h.get_by_role_and_label(Role::Button, "Отправить").click();
    h.run();
    h.state_mut().set_report(ReportView {
        state: ReportState::Failed {
            error_key: crate::report::NOT_CONFIGURED.into(),
            detail: String::new(),
        },
    });
    h.run();
    assert!(has(&h, "Отправка в этой сборке не настроена"));
    h.get_by_role_and_label(Role::Button, "Сохранить в файл…")
        .click();
    h.run();
    let saved = h
        .state()
        .report_sent
        .iter()
        .any(|c| matches!(c, ReportCommand::Save(_, p) if p.starts_with("/data/reports")));
    // Windows asks where (a native dialog); elsewhere it goes next to the snapshots.
    assert_eq!(saved, !crate::report::view::HAS_DIALOGS);
}

#[test]
fn a_sixth_screenshot_is_refused_and_a_removed_one_frees_its_place() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.state_mut().report_ui_mut().dir = Some(PathBuf::from("/data/reports"));
    h.state_mut().report_ui_mut().open("settings", None);
    for i in 0..MAX_SHOTS {
        assert!(h
            .state_mut()
            .report_ui_mut()
            .add_shot(PathBuf::from(format!("/pics/shot{i}.jpg")), 0.0));
    }
    assert!(!h
        .state_mut()
        .report_ui_mut()
        .add_shot(PathBuf::from("/pics/six.png"), 0.0));
    h.run();
    assert!(has(&h, "5 из 5"));
    assert!(has(&h, "Больше 5 не помещается"));
    assert!(h
        .get_by_role_and_label(Role::Button, "Снимок окна Desk")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Убрать shot0.jpg").click();
    h.run();
    assert!(has(&h, "4 из 5"));
    assert!(!h
        .get_by_role_and_label(Role::Button, "Снимок окна Desk")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn an_error_on_the_day_has_a_report_link() {
    let mut h = screen_sized(
        Theme::Light,
        TODAY,
        "2026-10-26",
        Some(WindowId::Eu),
        1000.0,
    );
    let mut snap = h.state().snapshot().clone();
    snap.errors = std::sync::Arc::new(vec![desk_app::UserError::new("chat.error.no_vault")]);
    h.state_mut().set_snapshot(snap);
    h.run();
    h.get_by_role_and_label(Role::Button, "Сообщить").click();
    h.run();
    h.run();
    let ui = h.state_mut().report_ui_mut();
    assert!(ui.open);
    assert_eq!(ui.from, "toast");
    assert!(!ui.subject.is_empty());
    assert_eq!(
        ui.context.as_ref().map(|c| c.error_key.as_str()),
        Some("chat.error.no_vault")
    );
}

/// The ladder under the TradingView row, every state, both themes.
#[cfg(target_os = "linux")]
#[test]
fn ladder_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for (name, v) in ladders() {
            let mut h = Harness::builder()
                .with_size(egui::vec2(720.0, 250.0))
                .with_theme(theme)
                .with_context_setup(crate::snapshots::setup)
                .build_ui_state(
                    |ui, v: &mut TvFixView| {
                        let p = crate::theme::Palette::of(ui);
                        egui::Frame::new()
                            .fill(p.bg_chat)
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(ui.available_height());
                                let mut out = Vec::new();
                                crate::tvfix::ladder(ui, &p, v, &mut out);
                            });
                    },
                    v,
                );
            h.run();
            let name = format!("tvfix_{}_{name}", theme_name(theme));
            results.add(h.try_snapshot_options(name, &snapshot_options()));
        }
    }
}

/// The dialog over the window: from a failed ladder, and after a failed send.
#[cfg(target_os = "linux")]
#[test]
fn report_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        let mut h = diagnostics(theme, Some(ladder("failed")), 900.0);
        h.state_mut().report_ui_mut().dir = Some(PathBuf::from("/data/reports"));
        h.run();
        h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
            .click();
        h.run();
        h.run();
        let name = format!("report_{}", theme_name(theme));
        results.add(h.try_snapshot_options(name, &snapshot_options()));

        h.state_mut().report_ui_mut().asked = true;
        h.state_mut().set_report(ReportView {
            state: ReportState::Failed {
                error_key: "report.error.failed".into(),
                detail: "github.com не ответил".into(),
            },
        });
        h.run();
        let name = format!("report_{}_failed", theme_name(theme));
        results.add(h.try_snapshot_options(name, &snapshot_options()));
    }
}
