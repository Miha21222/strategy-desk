//! kittest tests of the TradingView ladder («Исправить» on its row) and the
//! «Сообщить об ошибке» dialog, on desk-app's types (CONTRACTS
//! «Автоисправление TradingView», «Отчёт об ошибке»). The states are drawn
//! from hand-made views; the commands are read from what the window sent.

use std::path::PathBuf;

use desk_app::{BugContext, Command};
use desk_core::WindowId;
use eframe::egui::{self, accesskit::Role, Theme};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;

use crate::app::DeskApp;
use crate::chat::Page;
use crate::connect::SettingsTab;
use crate::report::{draft_from, ReportState, ReportView, MAX_SHOTS, NOT_CONFIGURED};
use crate::snapshots::{has, screen_sized, TODAY};
#[cfg(target_os = "linux")]
use crate::snapshots::{snapshot_options, theme_name};
use crate::snapshots_connect::sample_conn;
use crate::tvfix::{StepOutcome, TvFixState, TvFixView, NO_EXE, TV_DESKTOP_URL};

fn steps(list: &[(&str, StepOutcome)]) -> Vec<(String, StepOutcome)> {
    list.iter()
        .map(|(k, o)| (format!("tvfix.step.{k}"), *o))
        .collect()
}

fn port(p: &str) -> Vec<(String, String)> {
    vec![("port".into(), p.into())]
}

/// What desk-app hands the report for a failed ladder.
fn context(hint: &str, s: &[(&str, StepOutcome)]) -> BugContext {
    BugContext {
        title_hint: hint.into(),
        steps: steps(s),
        journal_excerpt: vec!["WARN desk_app::tv_fix tv_fix: port silent".into()],
        version: "0.4.0".into(),
        os: "Windows 11 Pro 24H2".into(),
    }
}

/// The ladder's states, named for the pictures.
fn ladders() -> Vec<(&'static str, TvFixView)> {
    use StepOutcome::{Failed, Ok, Skipped};
    let start = [("probe", Failed), ("find_exe", Ok), ("inspect", Ok)];
    let failed_steps = [
        ("probe", Failed),
        ("find_exe", Ok),
        ("inspect", Ok),
        ("pick_port", Skipped),
        ("launch_shell", Ok),
        ("deep_probe", Failed),
    ];
    vec![
        (
            "running",
            TvFixView {
                state: TvFixState::Running {
                    step: "tvfix.step.launch_shell".into(),
                },
                steps: steps(&start),
            },
        ),
        (
            "confirm",
            TvFixView {
                state: TvFixState::NeedsConfirm {
                    question_key: "tvfix.ask.restart".into(),
                    vars: Vec::new(),
                },
                steps: steps(&start),
            },
        ),
        (
            "fixed",
            TvFixView {
                state: TvFixState::Fixed {
                    how_key: "tvfix.how.started".into(),
                    vars: port("9222"),
                },
                steps: steps(&[
                    ("probe", Failed),
                    ("find_exe", Ok),
                    ("inspect", Ok),
                    ("close", Ok),
                    ("launch_shell", Ok),
                ]),
            },
        ),
        (
            "failed",
            TvFixView {
                state: TvFixState::Failed {
                    summary_key: "tvfix.fail.port_silent".into(),
                    vars: port("9222"),
                    report: context("tvfix.fail.port_silent", &failed_steps),
                },
                steps: steps(&failed_steps),
            },
        ),
        (
            "missing",
            TvFixView {
                state: TvFixState::Failed {
                    summary_key: NO_EXE.into(),
                    vars: Vec::new(),
                    report: context(NO_EXE, &[("probe", Failed), ("find_exe", Failed)]),
                },
                steps: steps(&[("probe", Failed), ("find_exe", Failed)]),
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
            let r = n.rect();
            h.query_all_by_label("TradingView Desktop")
                .any(|t| (t.rect().center().y - r.center().y).abs() < 12.0)
        })
        .expect("the TradingView row has «Исправить»")
}

fn sent(h: &Harness<'_, DeskApp>) -> Vec<Command> {
    h.state().sent.clone()
}

fn reports_sent(h: &Harness<'_, DeskApp>) -> Vec<Command> {
    sent(h)
        .into_iter()
        .filter(|c| matches!(c, Command::SendBugReport(_) | Command::SaveBugReport(..)))
        .collect()
}

#[test]
fn fix_on_the_tradingview_row_starts_the_ladder() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.run();
    tv_fix(&h).click();
    h.run();
    assert!(sent(&h).contains(&Command::FixTradingView));
    assert!(!sent(&h).contains(&Command::LaunchTradingView));
    // While it runs, the button waits; the running step is the last line.
    h.state_mut().set_tvfix(ladder("running"));
    h.run();
    assert!(tv_fix(&h).accesskit_node().is_disabled());
    for s in [
        "Проверка порта",
        "Поиск TradingView Desktop",
        "Запуск через оболочку Windows",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
}

#[test]
fn the_question_answers_yes_or_no() {
    for (button, yes) in [("Да", true), ("Нет", false)] {
        let mut h = diagnostics(Theme::Light, Some(ladder("confirm")), 1400.0);
        h.run();
        assert!(has(&h, "Закрыть TradingView и открыть заново с портом?"));
        assert!(
            tv_fix(&h).accesskit_node().is_disabled(),
            "it waits for the answer"
        );
        h.get_by_role_and_label(Role::Button, button).click();
        h.run();
        assert!(sent(&h).contains(&Command::TvFixConfirm(yes)));
    }
}

#[test]
fn fixed_says_how_and_missing_offers_the_download() {
    let mut h = diagnostics(Theme::Light, Some(ladder("fixed")), 1400.0);
    h.run();
    assert!(has(&h, "Готово · TradingView запущен с портом и отвечает"));
    let mut h = diagnostics(Theme::Light, Some(ladder("missing")), 1400.0);
    h.run();
    assert!(has(&h, "TradingView Desktop не нашёлся на этом компьютере"));
    h.get_by_label("Установить TradingView").click();
    h.run();
    assert!(sent(&h).contains(&Command::OpenUrl(TV_DESKTOP_URL.into())));
}

#[test]
fn a_failed_ladder_reports_with_desk_apps_draft() {
    let mut h = diagnostics(Theme::Light, Some(ladder("failed")), 1400.0);
    h.state_mut().set_report_configured(true);
    h.run();
    assert!(has(&h, "TradingView запущен с портом 9222, но порт молчит"));
    assert!(!has(&h, "Установить TradingView"), "the exe is there");
    h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .click();
    h.run();
    h.run();
    let TvFixState::Failed { report, .. } = ladder("failed").state else {
        unreachable!()
    };
    let (subject, body) = draft_from(&report);
    {
        let ui = h.state_mut().report_ui_mut();
        assert!(ui.open);
        assert_eq!(
            (ui.subject.as_str(), ui.body.as_str()),
            (subject.as_str(), body.as_str())
        );
        ui.email = "owner@example.com".into();
    }
    h.run();
    assert!(has(&h, "Приложить журнал работы"));
    assert!(has(&h, "паролей, sessionid и текста чатов в нём не бывает"));
    h.get_by_role_and_label(Role::Button, "Отправить").click();
    h.run();
    let out = reports_sent(&h);
    assert_eq!(out.len(), 1, "{out:?}");
    let Command::SendBugReport(r) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(r.subject, subject.trim());
    assert!(r.include_journal && r.screenshots.is_empty());
    assert_eq!(r.reply_to.as_deref(), Some("owner@example.com"));
    assert_eq!(r.context.as_ref(), Some(&report));
}

#[test]
fn the_dialog_opens_from_settings_and_help_and_says_how_it_went() {
    let mut h = diagnostics(Theme::Light, None, 2600.0);
    h.state_mut().set_report_configured(true);
    h.state_mut().conn_ui_mut().tab = SettingsTab::Settings;
    h.run();
    h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .click();
    h.run();
    {
        let ui = h.state_mut().report_ui_mut();
        assert!(ui.open && ui.subject.is_empty() && ui.body.is_empty());
    }
    // Nothing to send without a subject and words.
    assert!(h
        .get_by_role_and_label(Role::Button, "Отправить")
        .accesskit_node()
        .is_disabled());
    {
        let ui = h.state_mut().report_ui_mut();
        ui.subject = "Шкала не обновилась".into();
        ui.body = "После 09:30 стрелка стояла на месте".into();
    }
    h.run();
    h.get_by_role_and_label(Role::Button, "Отправить").click();
    h.run();
    assert_eq!(reports_sent(&h).len(), 1);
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

    // «Справка» has it in its top bar (pictures decoded in place: a
    // background decode would keep the harness repainting).
    h.state_mut().help_mut().sync = true;
    h.state_mut().chat_mut().page = Page::Help;
    h.run();
    // The first one: the contents below link to the section of the same name.
    h.query_all_by_role_and_label(Role::Button, "Сообщить об ошибке")
        .next()
        .expect("the top bar's button")
        .click();
    h.run();
    assert!(h.state_mut().report_ui_mut().open);
    assert_eq!(h.state_mut().report_ui_mut().from, "help");
}

#[test]
fn without_a_report_address_the_file_is_the_way() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.state_mut().set_report_configured(false);
    h.state_mut().report_ui_mut().dir = Some(PathBuf::from("/data/reports"));
    h.state_mut().report_ui_mut().open("settings", None);
    {
        let ui = h.state_mut().report_ui_mut();
        ui.subject = "Тема".into();
        ui.body = "текст".into();
    }
    h.run();
    assert!(has(
        &h,
        "Отправка ещё не настроена — сохрани отчёт в файл и пришли его Михаилу"
    ));
    assert!(h
        .get_by_role_and_label(Role::Button, "Отправить")
        .accesskit_node()
        .is_disabled());
    h.get_by_role_and_label(Role::Button, "Сохранить в файл…")
        .click();
    h.run();
    let saved = reports_sent(&h)
        .iter()
        .any(|c| matches!(c, Command::SaveBugReport(_, p) if p.starts_with("/data/reports")));
    // Windows asks where (a native dialog); elsewhere it goes next to the snapshots.
    assert_eq!(saved, !crate::report::view::HAS_DIALOGS);
    h.state_mut().set_report(ReportView {
        state: ReportState::Saved {
            path: PathBuf::from("/data/reports/strategy-desk-report.zip"),
        },
    });
    h.run();
    assert!(has(&h, "Сохранено: /data/reports/strategy-desk-report.zip"));
    assert!(has(&h, "Открыть папку"));

    // A send refused for the same reason reads the same.
    h.state_mut().set_report(ReportView {
        state: ReportState::Failed {
            error_key: NOT_CONFIGURED.into(),
            detail: String::new(),
        },
    });
    h.state_mut().report_ui_mut().open("settings", None);
    h.state_mut().report_ui_mut().asked = true;
    h.run();
    assert!(has(&h, "Отправка ещё не настроена"));
}

#[test]
fn every_report_error_reads_as_words() {
    let mut h = diagnostics(Theme::Light, None, 1400.0);
    h.state_mut().set_report_configured(true);
    for (key, want) in [
        ("report.error.subject_empty", "Нужна тема"),
        ("report.error.rate_limited", "Слишком много отчётов подряд"),
        ("report.error.server", "Сервер не принял отчёт: код 502"),
        ("report.error.file_too_large", "Файл больше 5 МБ: 502"),
        (
            "report.error.brand_new",
            "Не отправилось: report.error.brand_new 502",
        ),
    ] {
        h.state_mut().report_ui_mut().open("settings", None);
        h.state_mut().report_ui_mut().asked = true;
        h.state_mut().set_report(ReportView {
            state: ReportState::Failed {
                error_key: key.into(),
                detail: "502".into(),
            },
        });
        h.run();
        assert!(has(&h, want), "{key}: no «{want}»");
    }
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
    assert!(ui.body.contains("(chat.error.no_vault)"), "{}", ui.body);
}

/// The ladder under the TradingView row, every state, both themes.
#[cfg(target_os = "linux")]
#[test]
fn ladder_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for (name, v) in ladders() {
            let mut h = Harness::builder()
                .with_size(egui::vec2(720.0, 300.0))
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

/// The dialog over the window: from a failed ladder (a build that sends and
/// one that does not), and after a failed send.
#[cfg(target_os = "linux")]
#[test]
fn report_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for (suffix, configured) in [("", true), ("_notconfigured", false)] {
            let mut h = diagnostics(theme, Some(ladder("failed")), 900.0);
            h.state_mut().set_report_configured(configured);
            h.state_mut().report_ui_mut().dir = Some(PathBuf::from("/data/reports"));
            h.run();
            h.get_by_role_and_label(Role::Button, "Сообщить об ошибке")
                .click();
            h.run();
            h.run();
            let name = format!("report_{}{suffix}", theme_name(theme));
            results.add(h.try_snapshot_options(name, &snapshot_options()));
            if !configured {
                continue;
            }
            h.state_mut().report_ui_mut().asked = true;
            h.state_mut().set_report(ReportView {
                state: ReportState::Failed {
                    error_key: "report.error.server".into(),
                    detail: "502".into(),
                },
            });
            h.run();
            let name = format!("report_{}_failed", theme_name(theme));
            results.add(h.try_snapshot_options(name, &snapshot_options()));
        }
    }
}
