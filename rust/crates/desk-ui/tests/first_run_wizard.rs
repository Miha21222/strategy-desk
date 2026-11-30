//! The first-run wizard opens by itself for a fresh user — but not over
//! `--demo` or a bench run, which exist to show / measure the day screen.
//!
//! Found by `.github/workflows/rust-e2e-windows.yml`: on a clean Windows user
//! `strategy-desk --demo --bench-data-ready` printed `data_ready_ms: null`
//! and exited 1, because the wizard covered the day (the screenshot of the
//! same run showed «Мастер настройки · Шаг 1 из 6»).

use desk_ui::app::{demo_vault, wizard_on_first_run, DeskApp};
use desk_ui::chat::Page;
use desk_ui::cli::{self, Cli, WindowOpts};
use desk_ui::clock::{parse_now, Clock};
use desk_ui::connect::model::ConnView;
use eframe::egui;
use egui_kittest::Harness;

fn opts(args: &[&str]) -> WindowOpts {
    match cli::parse(args.iter().map(std::ffi::OsString::from)) {
        Ok(Cli::Window(o)) => o,
        other => panic!("{args:?}: {other:?}"),
    }
}

#[test]
fn the_wizard_opens_by_itself_only_for_a_plain_start() {
    for plain in [
        &[][..],
        &["--vault", "D:/v"],
        &["--now", "2026-10-26T10:15"],
    ] {
        assert!(wizard_on_first_run(&opts(plain)), "{plain:?}");
    }
    for no in [
        &["--demo"][..],
        &["--demo", "--bench-data-ready"],
        &["--bench-data-ready"],
        &["--bench-first-frame"],
        &["--bench-switch", "5"],
    ] {
        assert!(!wizard_on_first_run(&opts(no)), "{no:?}");
    }
}

fn first_run_window(wizard: bool) -> Harness<'static, DeskApp> {
    let ctx = egui::Context::default();
    let clock = Clock::Fixed(parse_now("2026-10-26T10:15").unwrap());
    let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
    app.set_conn(ConnView {
        first_run: true,
        ..ConnView::default()
    });
    app.set_wizard_on_first_run(wizard);
    Harness::builder()
        .with_size(egui::vec2(1280.0, 860.0))
        // The harness has its own context: the desk's fonts carry the Cyrillic.
        .with_context_setup(|ctx| {
            desk_ui::fonts::install(ctx);
            desk_ui::theme::apply(ctx, egui::ThemePreference::System);
        })
        .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app)
}

#[test]
fn a_fresh_user_gets_the_wizard_and_a_demo_or_bench_keeps_the_day() {
    let mut plain = first_run_window(true);
    plain.run();
    assert_eq!(plain.state_mut().chat_mut().page, Page::Wizard);

    let mut demo = first_run_window(false);
    demo.run();
    assert_eq!(demo.state_mut().chat_mut().page, Page::Day);
}
