//! egui_kittest tests of the gauge and the screen.
//!
//! Tree tests (accessible names, «Сначала человек», glyph coverage, the
//! needle easing) run everywhere. Image snapshots render through wgpu on a
//! software adapter (lavapipe on Linux) into `crates/desk-ui/snapshots/`; they
//! are compared on Linux only, because another rasteriser (WARP on
//! windows-latest) draws anti-aliased edges a few pixels differently. Update
//! them with `UPDATE_SNAPSHOTS=1 cargo test -p desk-ui`.
//!
//! The screen tests read the demo vault (`rust/fixtures/golden/vault`) the way
//! desk-app does, synchronously, and hand the snapshot to the app.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use desk_app::{Command, ShotState, Snapshot};
use desk_core::zones::Zones;
use desk_core::{Region, WindowId};
use eframe::egui::{self, Frame, Margin, Theme, ThemePreference, Ui};
use egui_kittest::kittest::Queryable as _;
use egui_kittest::Harness;

use crate::app::{demo_vault, DeskApp};
use crate::clock::{parse_now, Clock};
use crate::gauge::{Gauge, NeedleAnim, NEEDLE_TRAVEL_S};
use crate::i18n;
use crate::theme::{self, Palette};

pub(crate) fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

pub(crate) fn setup(ctx: &egui::Context) {
    crate::fonts::install(ctx);
    theme::apply(ctx, ThemePreference::System);
}

// ---------------------------------------------------------------- the gauge

/// The gauge on a card background, like in the hero card.
fn gauge_ui(ui: &mut Ui, value: f32) {
    let p = Palette::of(ui);
    Frame::new()
        .fill(p.bg_raised)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            Gauge::new(value, Zones::default()).show(ui);
        });
}

fn gauge_harness(theme: Theme, value: f32) -> Harness<'static, f32> {
    Harness::builder()
        .with_size(egui::vec2(360.0, 290.0))
        .with_theme(theme)
        .with_context_setup(setup)
        .build_ui_state(|ui, v: &mut f32| gauge_ui(ui, *v), value)
}

#[test]
fn gauge_names_value_and_zone() {
    for (v, expect) in [
        (-80.0, "−80%, сильный Short"),
        (0.0, "0%, нет перевеса"),
        (30.0, "+30%, Long"),
        (100.0, "+100%, сильный Long"),
    ] {
        let mut h = gauge_harness(Theme::Dark, v);
        h.run();
        let name = format!("{}: {expect}", i18n::t("macro.gauge"));
        h.get_by_label(&name);
    }
}

#[test]
fn gauge_follows_zone_inputs() {
    let wide = Zones::new(35.0, 70.0);
    let mut h = Harness::builder()
        .with_size(egui::vec2(360.0, 290.0))
        .build_ui(|ui| {
            Gauge::new(30.0, wide.clone()).show(ui);
        });
    h.run();
    h.get_by_label_contains("+30%, нет перевеса");
}

/// Target needle + the id the gauge keeps its animation under.
struct Travel {
    target: f32,
    id: Option<egui::Id>,
}

#[test]
fn needle_travels_in_point_three_seconds() {
    let step = 1.0 / 60.0;
    let mut h = Harness::builder()
        .with_size(egui::vec2(360.0, 290.0))
        .with_step_dt(step)
        .with_max_steps(120)
        .build_ui_state(
            |ui, s: &mut Travel| {
                // Same id the gauge derives for its default salt in this ui.
                s.id = Some(ui.make_persistent_id(egui::IdSalt::new("gauge")));
                Gauge::new(s.target, Zones::default()).show(ui);
            },
            Travel {
                target: -80.0,
                id: None,
            },
        );
    h.run();
    let shown = |h: &Harness<'_, Travel>| -> f32 {
        let id = h.state().id.unwrap_or(egui::Id::NULL);
        h.ctx
            .data(|d| d.get_temp::<NeedleAnim>(id))
            .map_or(f32::NAN, |a| a.shown)
    };
    assert_eq!(shown(&h), -80.0);

    h.state_mut().target = 100.0;
    let frames = (NEEDLE_TRAVEL_S / step).round() as usize;
    h.run_steps(frames / 2);
    let mid = shown(&h);
    assert!(mid > -80.0 && mid < 100.0, "mid-flight: {mid}");
    // Eased: past the linear midpoint (+10) at half time.
    assert!(mid > 10.0, "cubic-out leads the linear value: {mid}");
    // A little past 0.3 s the needle has arrived and egui stops repainting.
    h.run_steps(frames / 2 + 2);
    assert_eq!(shown(&h), 100.0);
    h.run();
}

#[test]
fn every_string_has_glyphs() {
    // The harness panics on a character no font can draw, so laying out the
    // whole dictionary proves Inter + egui's fallback cover our text.
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 1600.0))
        .with_context_setup(setup)
        .build_ui(|ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for s in i18n::all() {
                    ui.label(s);
                    ui.label(egui::RichText::new(s.to_uppercase()).family(crate::fonts::bold()));
                }
                ui.label("−+%·«»—…ё Ё ✓ ✗ ⚠ × ‹ › ≈ ← → •");
            });
        });
    h.run();
}

// ---------------------------------------------------------------- the screen

/// What desk-app would hold after `OpenDay(date)` and every `LoadShot`.
pub(crate) fn demo_snapshot(date: NaiveDate) -> Snapshot {
    let vault = demo_vault();
    let (index, marks) = desk_app::day::read_index(&vault);
    let day = desk_core::load_day(&desk_app::day::read_day(&vault, date), date);
    let shots: HashMap<String, ShotState> = day
        .shot_paths()
        .into_iter()
        .map(|p| {
            let s = match desk_app::shots::load_shot(&vault, p) {
                Ok(l) => ShotState::Ready(Arc::new(l)),
                Err(e) => ShotState::Refused(e),
            };
            (p.to_owned(), s)
        })
        .collect();
    Snapshot {
        day: Some(Arc::new(day)),
        days_index: Arc::new(marks),
        index: Arc::new(index),
        shots: Arc::new(shots),
        rev: 1,
        ..Snapshot::default()
    }
}

/// The window on the demo vault: `date` open, the clock at `now` (Kyiv).
fn screen(theme: Theme, now: &str, date: &str, win: Option<WindowId>) -> Harness<'static, DeskApp> {
    screen_sized(theme, now, date, win, 1900.0)
}

pub(crate) fn screen_sized(
    theme: Theme,
    now: &str,
    date: &str,
    win: Option<WindowId>,
    height: f32,
) -> Harness<'static, DeskApp> {
    let ctx = egui::Context::default();
    let clock = Clock::Fixed(parse_now(now).unwrap());
    let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
    app.set_snapshot(demo_snapshot(d(date)));
    app.textures_mut().sync = true;
    let s = app.screen_mut();
    s.go(d(date));
    s.win = win;
    Harness::builder()
        .with_size(egui::vec2(1280.0, height))
        .with_theme(theme)
        .with_context_setup(setup)
        .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app)
}

/// The «today» of the demo vault, at the hour of the reference shots.
pub(crate) const TODAY: &str = "2026-10-26T09:40";

pub(crate) fn has(h: &Harness<'_, DeskApp>, s: &str) -> bool {
    h.query_all_by_label_contains(s).next().is_some()
}

#[test]
fn ask_first_shows_only_the_question() {
    // TEST_PLAN §4 row 1 / UI_CHECKLIST §1: 26.10 EU, review there, no read.
    let mut h = screen(Theme::Light, TODAY, "2026-10-26", Some(WindowId::Eu));
    h.run();
    for s in [
        "Сначала твой взгляд",
        "Окно Европы, 10:00–12:00: куда пойдёт?",
        "вверх",
        "вниз",
        "не знаю",
        "не торгую",
        "Показать обзор без ответа",
        "после твоего взгляда",
        "Обзор готов",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    for s in [
        "Сегодня помни",
        "Что изменилось",
        "Куда смотрит рынок",
        "Траектория ОТТ",
        "Почему так",
        "Не согласен?",
        "Подробнее",
        "сильный Short",
        "−41%",
        "из 2 верно",
    ] {
        assert!(!has(&h, s), "must be hidden: {s}");
    }
    assert!(h.query_by_label("Понедельник, 26 октября").is_some());
    // Both window tiles ask first; «Сегодня» is not offered on today.
    assert_eq!(
        h.query_all_by_label_contains("сначала твой взгляд").count(),
        2
    );
    assert!(h.query_by_label("Сегодня").is_none());
}

#[test]
fn peek_opens_the_review_and_marks_the_answer() {
    // Rows 2 and 13: «Показать обзор без ответа», then an answer.
    let mut h = screen(Theme::Light, TODAY, "2026-10-26", Some(WindowId::Us));
    h.run();
    h.get_by_label("Показать обзор без ответа").click();
    h.run();
    for s in [
        "Сначала твой взгляд",
        "Окно США, 15:30–17:30: куда пойдёт?",
        "Куда смотрит рынок",
        "Траектория ОТТ",
        "Почему так",
        "Торгуем, риск 1 %",
    ] {
        assert!(has(&h, s), "missing after peek: {s}");
    }
    assert!(!has(&h, "Показать обзор без ответа"));
    // US has no drift signals: no empty «Что изменилось» frame.
    assert!(!has(&h, "Что изменилось"));
    // «Исход окна» left the window's review (owner, 13.12.2026 18:37).
    assert!(!has(&h, "ИСХОД ОКНА"));
    // The evening tile stays hidden while Europe is unanswered.
    assert!(has(&h, "после твоего взгляда"));
    h.get_by_label("вниз").click();
    h.run();
    let wrote = h.state().sent.iter().any(|c| {
        matches!(
            c,
            Command::WriteHumanRead {
                region: Region::Us,
                before_scale: false,
                ..
            }
        )
    });
    assert!(
        wrote,
        "answer after a peek is written with before_scale: false"
    );
}

#[test]
fn answer_before_the_gauge_is_before_scale() {
    let mut h = screen(Theme::Light, TODAY, "2026-10-26", Some(WindowId::Eu));
    h.run();
    h.get_by_label("вниз").click();
    h.run();
    assert!(h.state().sent.iter().any(|c| matches!(
        c,
        Command::WriteHumanRead {
            region: Region::Eu,
            before_scale: true,
            ..
        }
    )));
}

#[test]
fn said_day_shows_read_memory_and_every_factor() {
    // 14.09 seen on 14.09: the owner answered both windows (row 3).
    let mut h = screen(
        Theme::Light,
        "2026-09-14T11:00",
        "2026-09-14",
        Some(WindowId::Eu),
    );
    h.run();
    for s in [
        "Твой взгляд:",
        "Шкала:",
        "Сегодня помни",
        "Куда смотрит рынок",
        "Почему так",
        "Новости и календарь",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    assert!(!has(&h, "Сначала твой взгляд"));
    // Owner rule (TZ item 6): every factor that voted is listed in «Почему так».
    // The silent ones left the block on 13.12.2026 (they stay in «Подробнее»).
    assert!(!has(&h, "молчат:"));
    let day = demo_snapshot(d("2026-09-14")).day.unwrap();
    let scale = day.eu.scale.as_deref().unwrap();
    let split = desk_core::gauge::split_factors(&scale.factors);
    for f in split.long.iter().chain(&split.short) {
        // The tag is the config's current name, else the file's.
        let id = f.id.as_deref().unwrap();
        let name = day.factor_name_in(Region::Eu, id).unwrap();
        assert!(has(&h, name), "factor hidden: {name}");
    }
    // The argument's line is the observation, not the factor's name.
    for f in split.long.iter().chain(&split.short) {
        if let Some(why) = f.why.as_deref().filter(|w| !w.is_empty()) {
            assert!(has(&h, why), "thesis missing: {why}");
        }
    }
    // Silent factors are names only in the folded line: their `why` («… ·
    // молчит», or the old «сегодня молчит: …») and no «молчит» badge.
    for f in &split.silent {
        if let Some(why) = f.why.as_deref().filter(|w| !w.is_empty()) {
            assert!(!has(&h, why), "silent why shown: {why}");
        }
    }
    assert!(h.query_by_label("молчит").is_none());
    // Owner, 25.11: «Не согласен?» is off until settings turn it on.
    const { assert!(!crate::settings::DISCUSS) };
    assert!(!has(&h, "Не согласен?"));
    // News and the calendar are on the main screen, not in «Подробнее».
    assert!(has(&h, "Подробнее: уровни, все доводы, группы, фон дня"));
    // No similar days until desk-core writes them: no empty card.
    assert!(!has(&h, "Похожие дни"));
}

/// A hand-written `similar_<D>_eu.json`: the demo vault has no such file.
fn sample_similar(date: &str) -> desk_core::vault::Similar {
    let v = serde_json::json!({
        "date": date, "region": "eu", "asof": format!("{date} 09:31"),
        "days": [
            {"date": "2026-09-08", "score": 0.84, "match": ["боковик", "ход ETH ≥ 0.8 ADR", "перевес −41"],
             "day_move": {"side": "SHORT", "pct_adr": -0.62}, "ib_move": {"side": "SHORT", "reach": "IB1"},
             "verdict": "план дошёл до IB1"},
            {"date": "2026-08-27", "score": 0.71, "match": ["сняли PRE H", "новости за Short"],
             "day_move": {"side": "FLAT", "pct_adr": 0.18}, "ib_move": {"side": "LONG", "reach": "IB"}},
            {"date": "2026-08-13", "score": 0.66, "match": ["понедельник после тренда", "VIX растёт"],
             "day_move": {"side": "SHORT", "pct_adr": -0.91}, "ib_move": {"side": "SHORT", "reach": "IB2"}}
        ]
    });
    desk_core::normalize::normalize_similar(&v, date, Region::Eu).unwrap()
}

#[test]
fn badges_and_names_match_qa() {
    // QA (UI_CHECKLIST): hit rates over the last 20 reviewed days before the
    // date, from the score rows; no badge under 3 verdicts.
    let mut h = screen(
        Theme::Light,
        "2026-09-14T11:00",
        "2026-09-14",
        Some(WindowId::Eu),
    );
    h.run();
    assert!(has(&h, "6 из 8"), "bias_a 14.09 EU");
    let mut h = screen(Theme::Light, TODAY, "2026-10-26", Some(WindowId::Eu));
    h.run();
    h.get_by_label("Показать обзор без ответа").click();
    h.run();
    for s in [
        "Что снял премаркет",
        "Структура M15 (премаркет)",
        "9 из 13",
        "7 из 14",
        "4 из 13",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    use crate::screen::region::shown_hit_rate;
    let day = demo_snapshot(d("2026-10-26")).day.unwrap();
    let rate = |id| shown_hit_rate(&day, Region::Eu, id).map(|r| (r.hits, r.total));
    assert_eq!(rate("bias_a"), Some((9, 13)));
    assert_eq!(rate("night_sweep"), Some((7, 14)));
    assert_eq!(rate("room"), Some((4, 13)));
    for f in &day.eu.scale.as_deref().unwrap().factors {
        let id = f.id.as_deref().unwrap();
        if day.hit_rate(Region::Eu, id).is_some_and(|r| r.total < 3) {
            assert_eq!(
                shown_hit_rate(&day, Region::Eu, id),
                None,
                "{id}: badge under 3"
            );
        }
    }
}

#[test]
fn renamed_factor_shows_its_new_name_on_old_days() {
    // Owner, 25.11: question-like names were renamed in the vault config;
    // the day file still has the old one.
    let mut h = screen(Theme::Light, TODAY, "2026-09-14", Some(WindowId::Eu));
    {
        let app = h.state_mut();
        let mut snap = app.snapshot().clone();
        if let Some(day) = snap.day.as_mut() {
            let d = Arc::make_mut(day);
            d.region_names
                .eu
                .insert("night_sweep".into(), "Снятие PDH / PDL в премаркете".into());
        }
        app.set_snapshot(snap);
    }
    h.run();
    assert!(has(&h, "Снятие PDH / PDL в премаркете"));
    assert!(!has(&h, "Что снял премаркет"));
}

/// Put the hand-written `similar_<D>_eu.json` into the open day.
fn with_similar(h: &mut Harness<'static, DeskApp>) {
    let app = h.state_mut();
    let mut snap = app.snapshot().clone();
    if let Some(day) = snap.day.as_mut() {
        let d = Arc::make_mut(day);
        d.eu.similar = Some(sample_similar(&d.date.to_string()));
    }
    app.set_snapshot(snap);
}

#[test]
fn similar_days_card_from_the_sample() {
    let mut h = screen(
        Theme::Light,
        "2026-09-14T11:00",
        "2026-09-14",
        Some(WindowId::Eu),
    );
    with_similar(&mut h);
    h.run();
    for s in [
        "Похожие дни",
        "Вторник, 8 сентября",
        "совпало: боковик · ход ETH ≥ 0.8 ADR · перевес −41",
        "день: вниз 0.62 ADR · от IB: вниз до IB1",
        "итог дня: план дошёл до IB1",
        // 14.09 has scored rows: today's arguments on that day.
        "сегодняшние доводы в тот день:",
        "от IB: вверх пробой без IB1",
        "от IB: вниз до IB2",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
}

#[test]
fn past_day_has_no_question() {
    // Row 6: 18.09 Europe seen from 26.10.
    let mut h = screen(Theme::Light, TODAY, "2026-09-18", Some(WindowId::Eu));
    h.run();
    assert!(!has(&h, "Сначала твой взгляд"));
    assert!(has(&h, "Куда смотрит рынок"));
    assert!(has(&h, "Перевеса нет. По правилам день пропускаем."));
    assert!(has(&h, "до обсуждения было"));
    assert!(
        h.query_by_label("Сегодня").is_some(),
        "another day offers «Сегодня»"
    );
}

#[test]
fn evening_asks_your_day_first() {
    let mut h = screen(
        Theme::Light,
        "2026-10-26T20:30",
        "2026-10-26",
        Some(WindowId::Review),
    );
    h.run();
    for s in [
        "Твой день",
        "Брал ли сделку?",
        "Сохранить",
        "Как прошёл день",
        "Окно пошло:",
        "Идеи на проверке",
        "Что меняю",
        "Точность анализа",
        "Почему так: что отработало",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    // The evening still waits for the morning reads (row 10).
    assert!(!has(&h, "Неделя в пять строк"));
}

#[test]
fn friday_evening_has_the_week() {
    let mut h = screen(Theme::Light, TODAY, "2026-09-18", Some(WindowId::Review));
    h.run();
    for s in [
        "Неделя в пять строк",
        "14.09 – 18.09",
        "О ТЕБЕ",
        "после обсуждения пропуск",
        "Обзора не было, оценивать нечего",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    assert!(
        !has(&h, "Твой день"),
        "a past day without answers asks nothing"
    );
}

#[test]
fn past_day_without_review_says_it_did_not_happen() {
    // UI_CHECKLIST §5 (24.09 from 26.10) with QA's Q25: no «появится в 20:00».
    let mut h = screen(Theme::Light, TODAY, "2026-09-24", Some(WindowId::Review));
    h.run();
    assert!(has(&h, "Четверг, 24 сентября"));
    assert!(has(&h, "Итога дня не было"));
    assert!(!has(&h, "появится в 20:00"));
    assert!(!has(&h, "Твой день"));
    assert!(!has(&h, "Сначала твой взгляд"));
}

#[test]
fn shots_decode_once() {
    let mut h = screen_sized(
        Theme::Light,
        TODAY,
        "2026-09-14",
        Some(WindowId::Eu),
        4000.0,
    );
    h.run();
    // Since 0.5 the review's pictures live under «Подробнее» («Траектория
    // ОТТ» took the place of «Что делать»).
    h.query_all_by_label_contains("Подробнее")
        .next()
        .expect("«Подробнее»")
        .click();
    h.run();
    let n = h.state_mut().textures_mut().decoded;
    assert!(n >= 1, "the M15 picture was decoded");
    h.run();
    h.run();
    assert_eq!(
        h.state_mut().textures_mut().decoded,
        n,
        "a texture is decoded once"
    );
    // Another day: the old day's textures are freed.
    assert!(h.state_mut().textures_mut().live_textures() >= 1);
    h.state_mut().textures_mut().forget_requests();
    assert_eq!(h.state_mut().textures_mut().live_textures(), 0);
}

// ---------------------------------------------------------------- images

#[cfg(target_os = "linux")]
pub(crate) fn theme_name(t: Theme) -> &'static str {
    match t {
        Theme::Dark => "dark",
        Theme::Light => "light",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn snapshot_options() -> egui_kittest::SnapshotOptions {
    egui_kittest::SnapshotOptions::new()
        .output_path(concat!(env!("CARGO_MANIFEST_DIR"), "/snapshots"))
}

#[cfg(target_os = "linux")]
#[test]
fn gauge_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for v in [-80.0, 0.0, 30.0, 100.0] {
            let mut h = gauge_harness(theme, v);
            h.run();
            let name = format!("gauge_{}_{}", theme_name(theme), v as i32);
            results.add(h.try_snapshot_options(name, &snapshot_options()));
        }
    }
}

/// One picture per screen state: a strong long day, a neutral day, an
/// evening review, and «Сначала человек» on the demo vault's «today».
#[cfg(target_os = "linux")]
#[test]
fn screen_snapshots() {
    let states = [
        ("0914_eu_similar", "2026-09-14", Some(WindowId::Eu)),
        ("0915_eu_strong_long", "2026-09-15", Some(WindowId::Eu)),
        ("0916_eu_neutral", "2026-09-16", Some(WindowId::Eu)),
        ("0914_review", "2026-09-14", Some(WindowId::Review)),
        ("1026_eu_ask", "2026-10-26", Some(WindowId::Eu)),
    ];
    let mut results = egui_kittest::SnapshotResults::new();
    for theme in [Theme::Dark, Theme::Light] {
        for (name, date, win) in states {
            // The similar-days state is tall: the new cards sit below the factors.
            let height = if name.ends_with("similar") {
                2900.0
            } else {
                1900.0
            };
            let mut h = screen_sized(theme, TODAY, date, win, height);
            if name.ends_with("similar") {
                with_similar(&mut h);
            }
            h.run();
            let name = format!("screen_{}_{name}", theme_name(theme));
            results.add(h.try_snapshot_options(name, &snapshot_options()));
        }
    }
}

#[test]
#[ignore] // measurement, run by hand: cargo test -p desk-ui atlas_size -- --ignored --nocapture
fn atlas_size() {
    for (name, date, win) in [
        ("1026 ask", "2026-10-26", Some(WindowId::Eu)),
        ("0914 eu", "2026-09-14", Some(WindowId::Eu)),
        ("0914 review", "2026-09-14", Some(WindowId::Review)),
    ] {
        let mut h = screen(Theme::Light, TODAY, date, win);
        h.run();
        let s = h.ctx.fonts(|f| f.font_image_size());
        println!(
            "{name}: atlas {s:?} = {:.1} MB RGBA",
            (s[0] * s[1] * 4) as f64 / 1048576.0
        );
    }
}

#[test]
fn ott_card_shows_the_skill_plan() {
    // «Траектория ОТТ»: the skill's plan for the US window, with the
    // indicator and yesterday-style outcome lines.
    let date = "2026-10-26";
    let raw = serde_json::json!({
        "date": date, "symbol": "ES1!", "run_at": "2026-10-26T15:04:00+02:00",
        "bias": "Bearish", "summary": "IB Short до IB1",
        "ib": {"side": "short", "reach": "IB1", "window": "16:30–18:30", "in_adr": false,
               "poi": "POI-3", "why": "IB1 за остатком ADR"},
        "theses": [
            {"thesis": "POI-1 (ETH H)", "plan": "7273.25 · 17:00", "why": "снятие ETH H"},
            {"thesis": "Отмена", "plan": "выше 7293", "why": "FVG-"}
        ],
        "indicator": {"set": "Short", "day": "Пн", "by": "skill", "alerts": "pending"},
        "review": {"verdict": "по плану", "window": {"outcome": "skip_ok", "potential_r": 0.8}}
    });
    let plan = desk_core::ott::normalize_plan(&raw, date, "ES").unwrap();
    let mut snap = demo_snapshot(d(date));
    let mut day = (**snap.day.as_ref().unwrap()).clone();
    day.us.ott = desk_core::ott::build(vec![plan], date, Region::Us);
    snap.day = Some(Arc::new(day));

    let ctx = egui::Context::default();
    let clock = Clock::Fixed(parse_now(TODAY).unwrap());
    let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
    app.set_snapshot(snap);
    app.textures_mut().sync = true;
    let s = app.screen_mut();
    s.go(d(date));
    s.win = Some(WindowId::Us);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 2600.0))
        .with_theme(Theme::Light)
        .with_context_setup(setup)
        .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app);
    h.run();
    h.get_by_label("Показать обзор без ответа").click();
    h.run();
    for s in [
        "Траектория ОТТ",
        "Окно 16:30–18:30: Short до IB1, цель у POI-3",
        "цель за остатком ADR",
        "ПУТЬ ПО ТОЧКАМ",
        "POI-1 (ETH H)",
        "выше 7293",
        "ИНДИКАТОР IB SETUPS",
        "не созданы",
    ] {
        assert!(has(&h, s), "missing in the ОТТ card: {s}");
    }
    assert!(
        !has(&h, "Плана скилла на окно США нет"),
        "a plan replaces the empty state"
    );
    if std::env::var_os("DESK_OTT_PREVIEW").is_some() {
        h.snapshot_options(
            "ott_card_preview",
            &egui_kittest::SnapshotOptions::new()
                .output_path(concat!(env!("CARGO_MANIFEST_DIR"), "/snapshots")),
        );
    }
}

/// Owner's ask of 14.12.2026: alerts the plan run could not create are
/// created again from the card. Today only (the real clock, as `is_today`).
#[test]
fn alerts_that_were_not_created_are_created_again_from_the_card() {
    let today = chrono::Utc::now()
        .with_timezone(&desk_core::windows::KYIV)
        .date_naive();
    let date = today.format("%Y-%m-%d").to_string();
    let card = |alerts: &str, on: chrono::NaiveDate, task: Option<desk_app::tasks::TaskState>| {
        let raw = serde_json::json!({
            "date": date, "symbol": "ES1!", "run_at": format!("{date}T15:40:00+02:00"),
            "bias": "Bearish", "summary": "IB Short до IB1",
            "indicator": {"set": "Short", "day": "Пн", "by": "skill", "alerts": alerts}
        });
        let plan = desk_core::ott::normalize_plan(&raw, &date, "ES").unwrap();
        let mut snap = demo_snapshot(on);
        let mut day = (**snap.day.as_ref().unwrap()).clone();
        day.us.ott = desk_core::ott::build(vec![plan], &date, Region::Us);
        snap.day = Some(Arc::new(day));
        if let Some(t) = task {
            snap.tasks = Arc::new(desk_app::tasks::TasksView {
                tasks: [(desk_app::tasks::TaskId::AlertsUs, t)].into(),
            });
        }
        let ctx = egui::Context::default();
        let clock = Clock::Fixed(parse_now(TODAY).unwrap());
        let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
        app.set_snapshot(snap);
        app.textures_mut().sync = true;
        let s = app.screen_mut();
        s.go(on);
        s.win = Some(WindowId::Us);
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 2600.0))
            .with_theme(Theme::Dark)
            .with_context_setup(setup)
            .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app);
        h.run();
        if has(&h, "Показать обзор без ответа") {
            h.get_by_label("Показать обзор без ответа").click();
            h.run();
        }
        h
    };
    let sent = |h: &Harness<'_, DeskApp>| {
        h.state()
            .sent
            .iter()
            .filter(|c| matches!(c, Command::RunTask(desk_app::tasks::TaskId::AlertsUs)))
            .count()
    };

    // Not created: the button is there and names the US pair's task.
    let mut h = card("pending", today, None);
    assert!(has(&h, "не созданы") && has(&h, "Создать заново"));
    h.get_by_label("Создать заново").click();
    h.run();
    assert_eq!(sent(&h), 1);
    // The picture carries today's date: a preview by hand, not a snapshot.
    if std::env::var_os("DESK_OTT_PREVIEW").is_some() {
        h.snapshot_options(
            "alerts_rerun_preview",
            &egui_kittest::SnapshotOptions::new()
                .output_path(concat!(env!("CARGO_MANIFEST_DIR"), "/snapshots")),
        );
    }

    // Created, or another day: nothing to press.
    assert!(!has(&card("ok", today, None), "Создать заново"));
    assert!(!has(
        &card("pending", today - chrono::Duration::days(1), None),
        "Создать заново"
    ));

    // Running: the chip says so. Failed: the run's last line is shown.
    let running = desk_app::tasks::TaskState {
        running: true,
        ..Default::default()
    };
    assert!(has(&card("pending", today, Some(running)), "создаю…"));
    let failed = desk_app::tasks::TaskState {
        ok: Some(false),
        lines: [
            "Создаю алерты: ES1!, NQ1!\n",
            "Окно TradingView сейчас в фокусе.\n",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        ..Default::default()
    };
    let h = card("pending", today, Some(failed));
    assert!(has(&h, "Окно TradingView сейчас в фокусе."));
}

/// The window review in full (owner's request of 10.12.2026): the decision
/// card, the gauge, news and calendar, the arguments, the skill's trajectory
/// and similar days, on a wide and a narrow window.
fn full_review(width: f32, height: f32) -> Harness<'static, DeskApp> {
    full_review_with(
        width,
        height,
        serde_json::json!({"set": "Шорт", "day": "Пн", "by": "skill", "alerts": "ok"}),
    )
}

fn full_review_with(
    width: f32,
    height: f32,
    indicator: serde_json::Value,
) -> Harness<'static, DeskApp> {
    let date = "2026-09-14";
    let raw = serde_json::json!({
        "date": date, "symbol": "FDAX1!", "run_at": "2026-09-14T09:34:00+03:00",
        "bias": "Bearish", "summary": "IB Short до IB1",
        "ib": {"side": "short", "reach": "IB1", "window": "10:00–12:00", "in_adr": true,
               "poi": "POI-2", "why": "IB1 внутри ADR"},
        "theses": [
            {"thesis": "POI-1 (Asia H)", "plan": "23410 · 10:15", "why": "снятие Asia H"},
            {"thesis": "Отмена", "plan": "выше 23480", "why": "FVG-"}
        ],
        "indicator": indicator
    });
    let plan = desk_core::ott::normalize_plan(&raw, date, "FDAX").unwrap();
    let mut snap = demo_snapshot(d(date));
    let mut day = (**snap.day.as_ref().unwrap()).clone();
    day.eu.ott = desk_core::ott::build(vec![plan], date, Region::Eu);
    day.eu.similar = Some(sample_similar(date));
    if let Some(v) = day.eu.verdict.as_ref() {
        let mut raw = v.raw().clone();
        raw["card"] = serde_json::json!({
            "market_state": "Боковик, ETH снял PDH и вернулся ниже.",
            "where": "Short от IB к IB1.",
            "how": "Вход на возврате к POI-1 после снятия Asia H.",
            "plan_b": "Если IB вверх, жду Retest и не открываю Long против фона.",
            "cancel": "Закрепление выше 23480."
        });
        day.eu.verdict = Some(desk_core::vault::Raw::new(raw));
    }
    snap.day = Some(Arc::new(day));

    let ctx = egui::Context::default();
    let clock = Clock::Fixed(parse_now(TODAY).unwrap());
    let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
    app.set_snapshot(snap);
    app.textures_mut().sync = true;
    let s = app.screen_mut();
    s.go(d(date));
    s.win = Some(WindowId::Eu);
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, height))
        .with_theme(Theme::Light)
        .with_context_setup(setup)
        .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app);
    h.run();
    h
}

/// The rect of the first widget whose label is exactly `s`.
fn rect_of(h: &Harness<'_, DeskApp>, s: &str) -> egui::Rect {
    h.get_by_label(s).rect()
}

/// Owner's layout of 13.12.2026 on a wide window.
#[test]
fn wide_review_pairs_the_bars_and_stacks_the_blocks() {
    let h = full_review(1900.0, 2600.0);
    // «Твой взгляд» | «Обзор готов», «Сегодня помни» | «Решение на окно»,
    // then «Что изменилось» (owner, 13.12.2026 18:37).
    let (done, said) = (rect_of(&h, "Обзор готов"), rect_of(&h, "Твой взгляд:"));
    assert!((done.center().y - said.center().y).abs() < 12.0 && said.right() < done.left());
    let (rem, drift) = (rect_of(&h, "Сегодня помни"), rect_of(&h, "Что изменилось"));
    let card = rect_of(&h, "Решение на окно");
    assert!((rem.top() - card.top()).abs() < 2.0 && card.left() > rem.right());
    assert!(drift.top() > rem.bottom() && (drift.left() - rem.left()).abs() < 2.0);
    // One block: the gauge on the left, the arguments on the right.
    let gauge = rect_of(&h, "Куда смотрит рынок");
    let head = rect_of(&h, "Всё указывает вниз. Ищем Short.");
    let why = rect_of(&h, "Почему так");
    assert!(
        card.bottom() < gauge.top() && drift.bottom() < gauge.top(),
        "the decision card stays on top"
    );
    assert!(why.left() > head.right(), "arguments right of the gauge");
    assert!(
        why.top() > gauge.bottom() && why.top() < head.top(),
        "in the same block"
    );
    // Then news, the trajectory and similar days, each over the whole width.
    let news = rect_of(&h, "Новости и календарь");
    let ott = rect_of(&h, "Траектория ОТТ");
    let similar = rect_of(&h, "Похожие дни");
    assert!(head.bottom() < news.top() && news.top() < ott.top() && ott.top() < similar.top());
    for r in [news, ott, similar] {
        assert!((r.left() - gauge.left()).abs() < 2.0, "whole width");
    }
}

#[test]
fn narrow_window_stacks_the_review_in_one_column() {
    let h = full_review(800.0, 4600.0);
    let (done, said) = (rect_of(&h, "Обзор готов"), rect_of(&h, "Твой взгляд:"));
    assert!(done.top() > said.bottom());
    let (rem, drift) = (rect_of(&h, "Сегодня помни"), rect_of(&h, "Что изменилось"));
    assert!(drift.top() > rem.bottom());
    let gauge = rect_of(&h, "Куда смотрит рынок");
    let head = rect_of(&h, "Всё указывает вниз. Ищем Short.");
    let why = rect_of(&h, "Почему так");
    let news = rect_of(&h, "Новости и календарь");
    let ott = rect_of(&h, "Траектория ОТТ");
    let similar = rect_of(&h, "Похожие дни");
    assert!(why.top() > head.bottom(), "arguments under the gauge");
    assert!(why.top() < news.top() && news.top() < ott.top() && ott.top() < similar.top());
    for r in [news, ott, similar] {
        assert!((r.left() - gauge.left()).abs() < 2.0, "one column");
    }
}

/// A weekend asks nothing and promises no review.
#[test]
fn a_weekend_has_no_question() {
    let mut h = screen(
        Theme::Light,
        "2026-10-25T10:00",
        "2026-10-25",
        Some(WindowId::Eu),
    );
    h.run();
    assert!(has(&h, "Выходной: торгов нет."));
    assert!(has(&h, "Выходной: окон сегодня нет, обзор сам не придёт."));
    assert!(!has(&h, "куда пойдёт"));
}

/// BIAS «Нет» says why, and says when the desk's scale shows a side
/// (owner's decision of 10.12.2026).
#[test]
fn bias_none_says_why_and_that_the_scale_differs() {
    let h = full_review_with(
        1900.0,
        2600.0,
        serde_json::json!({"set": "Нет", "day": "Пн", "by": "skill", "alerts": "ok",
            "why": "ES и NQ смотрят в разные стороны, без пары окно не торгую."}),
    );
    assert!(has(&h, "Почему «Нет»: ES и NQ смотрят в разные стороны"));
    assert!(has(&h, "Шкала Desk показывает «вниз», в индикаторе «Нет»."));

    let h = full_review_with(
        1900.0,
        2600.0,
        serde_json::json!({"set": "Нет", "day": "Пн", "by": "skill", "alerts": "ok"}),
    );
    assert!(has(&h, "Почему «Нет», скилл не написал."));

    let h = full_review(1900.0, 2600.0);
    assert!(!has(&h, "Шкала Desk показывает"), "short and short agree");
}

/// The review on a wide and a narrow window, for the owner's eyes:
/// `DESK_LAYOUT_PREVIEW=1 UPDATE_SNAPSHOTS=1 cargo test -p desk-ui layout_preview`.
#[cfg(target_os = "linux")]
#[test]
fn layout_preview() {
    if std::env::var_os("DESK_LAYOUT_PREVIEW").is_none() {
        return;
    }
    let mut results = egui_kittest::SnapshotResults::new();
    for (name, w, hgt) in [("wide", 1900.0, 2600.0), ("narrow", 800.0, 4600.0)] {
        let mut h = full_review(w, hgt);
        results.add(h.try_snapshot_options(format!("layout_{name}"), &snapshot_options()));
    }
}

/// «Итог дня» as plan against fact (owner's request of 13.12.2026), with the
/// skill's review of two trajectory plans laid in.
fn day_result(width: f32, height: f32) -> Harness<'static, DeskApp> {
    let date = "2026-09-14";
    let plan = |key: &str, region: Region, ok_target: bool| {
        let raw = serde_json::json!({
            "date": date, "symbol": format!("{key}1!"), "run_at": "2026-09-14T09:34:00+03:00",
            "summary": "IB Short до IB1",
            "theses": [{"thesis": "POI-1 (Asia H)", "plan": "23410 к 10:15", "why": "снятие Asia H"}],
            "review": {
                "verdict": if ok_target { "по плану" } else { "частично по плану" },
                "summary": "Сторона и первая точка отработали, цель взята на час раньше.",
                "theses": [
                    {"thesis": "Окно от IB", "plan": "Short до IB1", "fact": "Short, IB1 взят в 11:05", "ok": true},
                    {"thesis": "POI-1 (Asia H)", "plan": "23410 к 10:15", "fact": "снят в 10:10, максимум 23404", "ok": true},
                    {"thesis": "Размах сессии", "plan": "0.6 ADR", "fact": "0.9 ADR, ход ушёл дальше цели",
                     "ok": ok_target,
                     "tech": "Цель стояла на среднем ходе, а день был трендовый.",
                     "action": "При тренде на D1 ставлю вторую цель на IB2."}
                ]
            }
        });
        (
            region,
            desk_core::ott::normalize_plan(&raw, date, key).unwrap(),
        )
    };
    let mut snap = demo_snapshot(d(date));
    let mut day = (**snap.day.as_ref().unwrap()).clone();
    for (region, pl) in [
        plan("FDAX", Region::Eu, false),
        plan("ES", Region::Us, true),
    ] {
        let ott = desk_core::ott::build(vec![pl], date, region);
        match region {
            Region::Eu => day.eu.ott = ott,
            Region::Us => day.us.ott = ott,
        }
    }
    // The demo vault starts on this day: give the chart a month to draw.
    let today = *day.accuracy.last().unwrap();
    let mut month: Vec<_> = (1..=20u64)
        .map(|i| desk_core::accuracy::AccuracyPoint {
            date: today.date - chrono::Days::new(i + 2 * (i / 5)),
            total: 62.0 + 22.0 * ((i * 7 % 11) as f64 / 10.0 - 0.5) - i as f64 * 0.6,
            ..today
        })
        .collect();
    month.reverse();
    month.push(today);
    day.accuracy = month;
    snap.day = Some(Arc::new(day));
    let ctx = egui::Context::default();
    let clock = Clock::Fixed(parse_now(TODAY).unwrap());
    let mut app = DeskApp::new(&ctx, clock, None, Some(demo_vault()));
    app.set_snapshot(snap);
    app.textures_mut().sync = true;
    let s = app.screen_mut();
    s.go(d(date));
    s.win = Some(WindowId::Review);
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, height))
        .with_theme(Theme::Dark)
        .with_context_setup(setup)
        .build_ui_state(|ui, app: &mut DeskApp| app.draw(ui), app);
    h.run();
    h
}

#[test]
fn day_result_lays_the_plan_over_the_fact() {
    let h = day_result(1900.0, 2600.0);
    for s in [
        "Точность анализа",
        "Почему так: что отработало",
        "Сплошной указатель показывает факт, пунктирный показывает план.",
        "Траектория ОТТ: план и факт",
        "FDAX1!",
        "ES1!",
        "Размах сессии",
        "Почему разошлись",
        "При тренде на D1 ставлю вторую цель на IB2.",
        "Отработало строк плана: 2 из 3.",
    ] {
        assert!(has(&h, s), "missing: {s}");
    }
    // The chart on top, the windows side by side, the trajectory under them.
    let chart = rect_of(&h, "Точность анализа");
    let args: Vec<egui::Rect> = h
        .query_all_by_label("Почему так: что отработало")
        .map(|n| n.rect())
        .collect();
    let ott = rect_of(&h, "Траектория ОТТ: план и факт");
    assert_eq!(args.len(), 2);
    assert!(chart.top() < args[0].top());
    assert!((args[0].top() - args[1].top()).abs() < 1.0 && args[0].left() < args[1].left());
    assert!(ott.top() > args[0].bottom());
}

/// `DESK_LAYOUT_PREVIEW=1 UPDATE_SNAPSHOTS=1 cargo test -p desk-ui day_result_preview`.
#[cfg(target_os = "linux")]
#[test]
fn day_result_preview() {
    if std::env::var_os("DESK_LAYOUT_PREVIEW").is_none() {
        return;
    }
    let mut results = egui_kittest::SnapshotResults::new();
    for (name, w, hgt) in [("wide", 1900.0, 3000.0), ("narrow", 800.0, 5200.0)] {
        let mut h = day_result(w, hgt);
        results.add(h.try_snapshot_options(format!("itog_{name}"), &snapshot_options()));
    }
}
