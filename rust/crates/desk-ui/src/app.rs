//! The window: the sidebar and «Обзор дня» drawn from desk-app's latest
//! `Snapshot`. The UI never waits: commands go out through `AppHandle::send`,
//! desk-app wakes the window with `request_repaint` when `rev` moves.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use desk_app::{AppHandle, Command, Snapshot};
use eframe::egui::{self, Frame, Margin, ThemePreference, Ui};

use crate::chat::{self, view as chat_view, AutoChat, ChatAction, ChatUi, ChatsView, Page};
use crate::cli::WindowOpts;
use crate::clock::{parse_now, Clock};
use crate::connect::{
    self, lights::LightsEvent, settings::SettingsEvent, wizard::WizardEvent, ConnUi, ConnView,
    SettingsTab,
};
use crate::fonts;
use crate::i18n::t;
use crate::opts::Opts;
use crate::perf::Perf;
use crate::screen::kit::{bold, txt};
use crate::screen::shots::ShotTextures;
use crate::screen::{self, ScreenEvent, ScreenState};
use crate::theme::{self, space, text, Palette, SIDEBAR_WIDTH};
use crate::update::{UpdateCommand, UpdatePrefs, UpdateView};

/// The demo vault of the golden fixtures, found next to the sources: `--demo`
/// is a developer's switch, the installed app has no fixtures.
pub fn demo_vault() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/vault")
}

/// The demo vault's «today» (rust/fixtures/golden/README.md), at the hour the
/// reference screenshots were taken.
pub const DEMO_NOW: &str = "2026-10-26T09:40";

/// The largest texture side the desk asks for (`DESK_OPT=atlas_full` lifts it).
pub const MAX_TEXTURE_SIDE: usize = 4096;

/// Reading column of «Настройки» and the wizard.
const SETTINGS_MAX_WIDTH: f32 = 860.0;

/// Content column of the main area; wider screens get equal side margins
/// (the column is centred). 1100 left a blank half on a maximized 27"
/// screen (owner, 09.12.2026); the two-column cards share the extra width.
const MAIN_MAX_WIDTH: f32 = 1680.0;

/// The sidebar gives room to the content on narrow windows (a 1366 px
/// laptop at 125–150 % leaves 910–1090 points).
fn sidebar_width(window: f32) -> f32 {
    if window < 1100.0 {
        230.0
    } else {
        SIDEBAR_WIDTH
    }
}

/// A column of at most `max` points, centred in the space left of the
/// scroll area (owner, 09.12.2026: no blank half on wide screens).
fn centred<R>(ui: &mut Ui, max: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    // A gutter before the scroll bar, as the old fixed column had.
    let full = ui.available_width() - space::S6;
    let w = full.min(max);
    let mut col = ui.available_rect_before_wrap();
    col.min.x += ((full - w) / 2.0).max(0.0);
    col.max.x = col.min.x + w;
    ui.scope_builder(egui::UiBuilder::new().max_rect(col), |ui| {
        ui.set_max_width(w);
        add(ui)
    })
    .inner
}

/// Time to the next wall-clock minute (+ a margin so the frame lands after it).
pub fn until_next_minute(now: chrono::DateTime<chrono::Utc>) -> Duration {
    use chrono::Timelike;
    let into = u64::from(now.second()) * 1000 + u64::from(now.timestamp_subsec_millis().min(999));
    Duration::from_millis(60_000 - into + 50)
}

pub struct DeskApp {
    handle: Option<AppHandle>,
    snap: Snapshot,
    screen: ScreenState,
    tex: ShotTextures,
    clock: Clock,
    vault: Option<PathBuf>,
    perf: Option<Perf>,
    bench: Option<SwitchBench>,
    chat: ChatUi,
    /// The chats on screen: desk-app's, or a test's ([`DeskApp::set_chats`]).
    chats: Arc<ChatsView>,
    chats_override: Option<Arc<ChatsView>>,
    theme: ThemePreference,
    /// UI zoom (1.0 = 100 %).
    scale: f32,
    /// Theme and zoom last handed to egui (only a change is applied, so a
    /// test harness keeps the theme it was built with).
    applied_look: (ThemePreference, f32),
    /// The connection screens: desk-app's view (or a test's) and the UI's memory.
    conn: ConnView,
    conn_override: Option<ConnView>,
    /// Theme and scale as the settings view last said them (a change there
    /// is applied; a local pick wins until the next change).
    seen_look: Option<(connect::Theme, f32)>,
    cui: ConnUi,
    help: crate::help::HelpImages,
    /// Stage 7: the update block and the tray reminder.
    update: Arc<UpdateView>,
    update_override: Option<Arc<UpdateView>>,
    /// The two update/tray settings as shown (a pick shows at once).
    prefs: UpdatePrefs,
    seen_prefs: Option<UpdatePrefs>,
    notes: crate::update::view::NotesCache,
    tray: crate::tray::Tray,
    /// Update commands as they went out (tests; desk-app has none yet).
    pub update_sent: Vec<UpdateCommand>,
    /// The work journal: what changed from frame to frame, and the card.
    journal: crate::journal::Observer,
    /// The TradingView ladder and the report: desk-app's (or a test's) state
    /// and the dialog.
    tvfix_override: Option<Arc<crate::tvfix::TvFixView>>,
    report: Arc<crate::report::ReportView>,
    report_override: Option<Arc<crate::report::ReportView>>,
    report_ui: crate::report::ReportUi,
    /// The journal's folder, for the card (`None` in tests).
    journal_dir: Option<PathBuf>,
    /// «Подробный журнал» as shown: a pick shows at once, the stored
    /// setting wins when it changes (like the update switches).
    journal_detailed: bool,
    seen_journal_detailed: Option<bool>,
    /// The wizard page last journaled: (index, checks pointer) → its id.
    wizard_seen: Option<(usize, usize, Option<desk_core::wizard::StepId>)>,
    /// Last «window focused» probe (s of egui time), to debounce.
    focus_probe: Option<f64>,
    /// See `raw_input_hook`; `None` = the driver's limit.
    max_texture_side: Option<usize>,
    /// desk-app starting on a helper thread (`DESK_OPT` default): the
    /// handle arrives here; commands wait in `sent` until it does.
    pending: Option<mpsc::Receiver<std::io::Result<AppHandle>>>,
    /// `DESK_OPT=app_late`: start desk-app once the first frame is out.
    late_start: Option<Option<PathBuf>>,
    frames: u64,
    day_seen: bool,
    /// A never-finished setup opens the wizard by itself. Off for `--demo`
    /// and the bench flags ([`wizard_on_first_run()`]).
    wizard_on_first_run: bool,
    /// Commands sent without a handle (tests read them; a starting app
    /// gets them when its handle arrives).
    pub sent: Vec<Command>,
}

/// Start desk-app on its own thread so the window's creator returns at once.
fn start_app_async(vault: Option<PathBuf>) -> mpsc::Receiver<std::io::Result<AppHandle>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("desk-app-start".into())
        .spawn(move || {
            let _ = tx.send(start_app(vault));
        });
    if let Err(e) = spawned {
        eprintln!("strategy-desk: could not start desk-app: {e}");
        tracing::error!(target: "desk_ui::session", error = %e, "desk-app did not start");
    }
    rx
}

fn start_app(vault: Option<PathBuf>) -> std::io::Result<AppHandle> {
    let h = match vault {
        Some(v) => AppHandle::new(v),
        None => AppHandle::start(desk_app::AppConfig::default()),
    };
    crate::perf::trace::mark("app_handle_started");
    h
}

impl DeskApp {
    /// Builds the app state. Only cheap work here: it runs before the first frame.
    pub fn new(
        ctx: &egui::Context,
        clock: Clock,
        handle: Option<AppHandle>,
        vault: Option<PathBuf>,
    ) -> Self {
        fonts::install(ctx);
        theme::apply(ctx, ThemePreference::System);
        if let Some(h) = &handle {
            let ctx = ctx.clone();
            h.set_repaint(Box::new(move || ctx.request_repaint()));
        }
        Self::with_parts(clock, handle, vault)
    }

    fn with_parts(clock: Clock, handle: Option<AppHandle>, vault: Option<PathBuf>) -> Self {
        Self {
            handle,
            snap: Snapshot::default(),
            screen: ScreenState::default(),
            tex: ShotTextures::default(),
            clock,
            vault,
            perf: None,
            bench: None,
            chat: ChatUi::default(),
            chats: Arc::default(),
            chats_override: None,
            theme: ThemePreference::System,
            scale: 1.0,
            applied_look: (ThemePreference::System, 1.0),
            conn: ConnView::default(),
            conn_override: None,
            seen_look: None,
            cui: ConnUi::default(),
            help: crate::help::HelpImages::default(),
            update: Arc::default(),
            update_override: None,
            prefs: UpdatePrefs::default(),
            seen_prefs: None,
            notes: crate::update::view::NotesCache::default(),
            tray: crate::tray::Tray::default(),
            update_sent: Vec::new(),
            journal: crate::journal::Observer::default(),
            tvfix_override: None,
            report: Arc::default(),
            report_override: None,
            report_ui: crate::report::ReportUi::new(crate::report::report_configured()),
            journal_dir: None,
            journal_detailed: true,
            seen_journal_detailed: None,
            wizard_seen: None,
            focus_probe: None,
            max_texture_side: Some(MAX_TEXTURE_SIDE),
            pending: None,
            late_start: None,
            frames: 0,
            day_seen: false,
            wizard_on_first_run: true,
            sent: Vec::new(),
        }
    }

    /// The handle arrived from the helper thread: wire the repaint and hand
    /// over the commands the first frames queued.
    fn adopt(&mut self, ctx: &egui::Context, h: AppHandle) {
        let c = ctx.clone();
        h.set_repaint(Box::new(move || c.request_repaint()));
        for cmd in self.sent.drain(..) {
            h.send(cmd);
        }
        self.handle = Some(h);
        ctx.request_repaint();
    }

    /// The snapshot on screen.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snap
    }

    /// For tests: draw this snapshot instead of a live one.
    pub fn set_snapshot(&mut self, snap: Snapshot) {
        self.snap = snap;
    }

    /// For tests: draw these chats instead of the snapshot's.
    pub fn set_chats(&mut self, chats: ChatsView) {
        let chats = Arc::new(chats);
        self.chats = chats.clone();
        self.chats_override = Some(chats);
    }

    /// For tests: draw this connection state instead of the snapshot's.
    pub fn set_conn(&mut self, conn: ConnView) {
        self.conn_override = Some(conn);
        self.refresh_conn();
    }

    /// For tests: draw this update state instead of the snapshot's.
    pub fn set_update(&mut self, up: UpdateView) {
        self.update_override = Some(Arc::new(up));
        self.refresh_update();
    }

    fn refresh_update(&mut self) {
        self.update = match &self.update_override {
            Some(u) => Arc::clone(u),
            None => crate::update::update_of(&self.snap),
        };
    }

    fn send_update(&mut self, cmds: Vec<UpdateCommand>) {
        for c in cmds {
            if let UpdateCommand::SavePrefs(p) = &c {
                self.prefs = *p;
                self.refresh_conn();
            }
            let out = crate::update::to_commands(&c, &self.conn.settings);
            self.send(out);
            self.update_sent.push(c);
        }
    }

    /// For tests: draw this TradingView ladder instead of the snapshot's.
    pub fn set_tvfix(&mut self, v: crate::tvfix::TvFixView) {
        self.tvfix_override = Some(Arc::new(v));
        self.refresh_conn();
    }

    /// For tests: this report state instead of the snapshot's.
    pub fn set_report(&mut self, v: crate::report::ReportView) {
        self.report_override = Some(Arc::new(v));
        self.refresh_report();
    }

    pub fn report_ui_mut(&mut self) -> &mut crate::report::ReportUi {
        &mut self.report_ui
    }

    fn refresh_report(&mut self) {
        self.report = match &self.report_override {
            Some(r) => Arc::clone(r),
            None => crate::report::report_of(&self.snap),
        };
    }

    fn on_report(&mut self, events: Vec<crate::report::ReportEvent>) {
        use crate::report::ReportEvent;
        for e in events {
            match e {
                ReportEvent::Send(r) => self.send(vec![Command::SendBugReport(Box::new(r))]),
                ReportEvent::Save(r, path) => {
                    self.send(vec![Command::SaveBugReport(Box::new(r), path)])
                }
                ReportEvent::OpenFolder(dir) => open_in_system(&dir),
                ReportEvent::Closed => {}
            }
        }
    }

    /// For tests: whether this build may send (`report_configured()`).
    pub fn set_report_configured(&mut self, on: bool) {
        self.report_ui.configured = on;
    }

    /// For tests: the folder the journal card names.
    pub fn set_journal_dir(&mut self, dir: Option<PathBuf>) {
        self.journal_dir = dir;
    }

    fn on_journal(&mut self, ev: crate::journal::card::JournalEvent) {
        use crate::journal::card::JournalEvent;
        match ev {
            JournalEvent::OpenFolder => {
                tracing::info!(target: "desk_ui::action", "journal: open folder");
                if let Some(d) = &self.journal_dir {
                    open_in_system(d);
                }
            }
            JournalEvent::SetDetailed(on) => {
                // Saved with the rest of the settings; desk-app switches the
                // journal's level when it stores them.
                self.journal_detailed = on;
                self.refresh_conn();
                let mut next = (*self.conn.settings).clone();
                next.journal_detailed = on;
                self.send(vec![Command::SaveSettings(Box::new(next))]);
            }
        }
    }

    /// What the journal compares from frame to frame.
    fn journal_seen(&mut self) -> crate::journal::Seen {
        use crate::journal::{Screen, Seen, ShotList};
        let screen = match &self.chat.page {
            Page::Day if self.screen.lightbox.is_some() => Screen::Shot,
            Page::Day => Screen::Day,
            Page::Chat(_) => Screen::Chat,
            Page::Settings if self.cui.tab == SettingsTab::Diagnostics => Screen::Diagnostics,
            Page::Settings => Screen::Settings,
            Page::Wizard => Screen::Wizard,
            Page::Help => Screen::Help,
        };
        let wizard_step = if screen == Screen::Wizard {
            // The visible pages are a Vec: worked out again only on a change.
            let key = (
                self.cui.wizard.step,
                Arc::as_ptr(&self.conn.checks) as usize,
            );
            match self.wizard_seen {
                Some((i, c, id)) if (i, c) == key => id,
                _ => {
                    let id = connect::wizard::steps(&self.conn).get(key.0).copied();
                    self.wizard_seen = Some((key.0, key.1, id));
                    id
                }
            }
        } else {
            None
        };
        Seen {
            screen,
            date: self.screen.date,
            win: self.screen.win,
            shot: self
                .screen
                .lightbox
                .as_ref()
                .map(|l| (ShotList::new(&l.key), l.index)),
            wizard_step,
        }
    }

    /// A tray event: bring the window up (on a day, for a reminder) or quit.
    fn on_tray(&mut self, ctx: &egui::Context, ev: crate::tray::TrayEvent) {
        use crate::tray::TrayEvent;
        match ev {
            TrayEvent::Quit => tracing::info!(target: "desk_ui::tray", "tray quit"),
            TrayEvent::Open => tracing::info!(target: "desk_ui::tray", "tray open"),
            TrayEvent::OpenDay(d, w) => tracing::info!(
                target: "desk_ui::tray",
                date = %d,
                window = w.as_str(),
                "reminder clicked"
            ),
        }
        match ev {
            TrayEvent::Quit => {
                crate::journal::set_end_reason(crate::journal::EndReason::TrayQuit);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            TrayEvent::Open | TrayEvent::OpenDay(..) => {
                if let TrayEvent::OpenDay(date, win) = ev {
                    self.chat.page = Page::Day;
                    self.screen.go(date);
                    self.screen.win = Some(win);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
    }

    pub fn help_mut(&mut self) -> &mut crate::help::HelpImages {
        &mut self.help
    }

    pub fn conn_ui_mut(&mut self) -> &mut ConnUi {
        &mut self.cui
    }

    pub fn chat_mut(&mut self) -> &mut ChatUi {
        &mut self.chat
    }

    pub fn screen_mut(&mut self) -> &mut ScreenState {
        &mut self.screen
    }

    pub fn textures_mut(&mut self) -> &mut ShotTextures {
        &mut self.tex
    }

    fn send_chat(&mut self, actions: Vec<ChatAction>) {
        let cmds = actions.into_iter().map(chat::to_command).collect();
        self.send(cmds);
    }

    fn refresh_conn(&mut self) {
        let today = desk_core::windows::kyiv_now(self.clock.now()).date;
        let mut c = match &self.conn_override {
            Some(c) => c.clone(),
            None => connect::conn_of(&self.snap, today),
        };
        if let Some(v) = &self.tvfix_override {
            c.tvfix = Arc::clone(v);
        }
        let look = (c.settings.theme, c.settings.scale);
        if self.seen_look != Some(look) {
            self.seen_look = Some(look);
            self.theme = theme_pref(look.0);
            self.scale = if look.1 > 0.0 { look.1 } else { 1.0 };
        }
        // What is applied is what the page shows (a pick shows before the
        // snapshot brings it back).
        let theme = match self.theme {
            ThemePreference::Light => connect::Theme::Light,
            ThemePreference::Dark => connect::Theme::Dark,
            ThemePreference::System => connect::Theme::System,
        };
        if c.settings.theme != theme || c.settings.scale != self.scale {
            let s = std::sync::Arc::make_mut(&mut c.settings);
            s.theme = theme;
            s.scale = self.scale;
        }
        // The update/tray switches: a change in the stored settings is
        // taken; a pick here shows (and is saved with anything else) at once.
        let stored = crate::update::prefs_of(&c.settings);
        if self.seen_prefs != Some(stored) {
            self.seen_prefs = Some(stored);
            self.prefs = stored;
        }
        if self.seen_journal_detailed != Some(c.settings.journal_detailed) {
            self.seen_journal_detailed = Some(c.settings.journal_detailed);
            self.journal_detailed = c.settings.journal_detailed;
        }
        if c.settings.journal_detailed != self.journal_detailed {
            std::sync::Arc::make_mut(&mut c.settings).journal_detailed = self.journal_detailed;
        }
        if crate::update::prefs_of(&c.settings) != self.prefs {
            let s = std::sync::Arc::make_mut(&mut c.settings);
            s.update_check = self.prefs.update_check;
            s.tray_reminder = self.prefs.tray_reminder;
        }
        self.conn = c;
    }

    /// Apply what is the UI's own (theme, scale), then hand the rest to desk-app.
    fn send_conn(&mut self, cmds: Vec<Command>) {
        // Theme and scale take effect here and now; desk-app stores them.
        for c in &cmds {
            if let Command::SaveSettings(next) = c {
                self.theme = theme_pref(next.theme);
                self.scale = next.scale;
            }
        }
        self.send(cmds);
        self.refresh_conn();
    }

    fn refresh_chats(&mut self) {
        self.chats = match &self.chats_override {
            Some(c) => c.clone(),
            None => chat::chats_of(&self.snap),
        };
    }

    fn send(&mut self, cmds: Vec<Command>) {
        for c in &cmds {
            crate::journal::on_command(c);
        }
        match &self.handle {
            Some(h) => cmds.into_iter().for_each(|c| h.send(c)),
            None => self.sent.extend(cmds),
        }
    }

    /// The whole window; public so the kittest harness can drive it.
    pub fn draw(&mut self, ui: &mut Ui) {
        if let Some(section) = screen::hints::take_jump(ui.ctx()) {
            // «Подробнее в справке» of a block's «?», pressed on the last frame.
            self.help.jump_to(section);
            self.chat.page = Page::Help;
            ui.ctx().request_repaint();
        }
        let p = Palette::of(ui);
        let mut actions = Vec::new();
        let mut conn_actions = Vec::new();
        let mut update_cmds = Vec::new();
        let mut journal_ev = None;
        self.chat.sync(&self.chats, &mut actions);
        let today = desk_core::windows::kyiv_now(self.clock.now()).date;
        if self.applied_look != (self.theme, self.scale) {
            self.applied_look = (self.theme, self.scale);
            ui.ctx().set_theme(self.theme);
            ui.ctx().set_zoom_factor(self.scale);
        }
        // The first run opens the wizard, once (not over a demo or a bench).
        if self.conn.first_run && self.wizard_on_first_run && !self.cui.wizard_shown {
            self.cui.wizard_shown = true;
            self.chat.page = Page::Wizard;
        }
        // A window brought to the front asks for fresh lights (at most every 30 s).
        let focused = ui.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::WindowFocused(true)))
        });
        let now_s = ui.input(|i| i.time);
        if focused && self.focus_probe.is_none_or(|t0| now_s - t0 > 30.0) {
            self.focus_probe = Some(now_s);
            conn_actions.push(Command::CheckStatus);
        }
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(sidebar_width(ui.ctx().content_rect().width()))
            .frame(
                Frame::new()
                    .fill(p.bg_sidebar)
                    .inner_margin(Margin::same(space::S4 as i8)),
            )
            .show(ui, |ui| {
                let ev = sidebar(
                    ui,
                    &p,
                    crate::update::has_update(&self.update),
                    &mut self.chat,
                    &self.chats,
                    &self.conn,
                    today,
                    &mut actions,
                    &mut conn_actions,
                );
                if ev == Some(LightsEvent::OpenDiagnostics) {
                    self.chat.page = Page::Settings;
                    self.cui.tab = SettingsTab::Diagnostics;
                    if self.conn.checks_at == 0 {
                        conn_actions.push(Command::RunPreflight);
                    }
                }
            });
        let mut out = Vec::new();
        let mut events = Vec::new();
        let page = self.chat.page.clone();
        if page != Page::Help {
            // Leaving «Справка» gives its pictures back (GPU and driver memory).
            self.help.release();
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg_chat).inner_margin(Margin {
                left: space::S12 as i8,
                right: space::S6 as i8,
                top: space::S6 as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                match page {
                    Page::Day => {}
                    Page::Chat(_) => {
                        actions.extend(chat_view::page(ui, &p, &mut self.chat, &self.chats));
                        return;
                    }
                    Page::Help => {
                        let ev = crate::help::page(ui, &p, &mut self.help);
                        match ev {
                            Some(crate::help::HelpEvent::OpenWizard) => {
                                self.cui.wizard.step = 0;
                                self.chat.page = Page::Wizard;
                            }
                            Some(crate::help::HelpEvent::Report) => {
                                self.report_ui.open("help", None)
                            }
                            None => {}
                        }
                        return;
                    }
                    Page::Settings | Page::Wizard => {
                        let scrolled = screen::kit::page_scroll(ui, "settings").show(ui, |ui| {
                            centred(ui, SETTINGS_MAX_WIDTH, |ui| {
                                ui.spacing_mut().item_spacing.y = space::S6;
                                if page == Page::Settings {
                                    let ev = connect::settings::page(
                                        ui,
                                        &p,
                                        &mut self.cui,
                                        &self.conn,
                                        &mut conn_actions,
                                    );
                                    if ev == Some(SettingsEvent::OpenWizard) {
                                        self.cui.wizard.step = 0;
                                        self.chat.page = Page::Wizard;
                                    }
                                    if self.cui.tab == SettingsTab::Settings {
                                        crate::update::view::card(
                                            ui,
                                            &p,
                                            &self.update,
                                            self.prefs,
                                            &mut self.notes,
                                            &mut update_cmds,
                                        );
                                        crate::update::view::tray_card(
                                            ui,
                                            &p,
                                            self.prefs,
                                            &mut update_cmds,
                                        );
                                        let v = crate::journal::card::JournalView {
                                            dir: self.journal_dir.clone(),
                                            detailed: self.conn.settings.journal_detailed,
                                        };
                                        journal_ev = crate::journal::card::card(ui, &p, &v);
                                        if report_card(ui, &p) {
                                            self.report_ui.open("settings", None);
                                        }
                                    }
                                } else {
                                    let ev = connect::wizard::page(
                                        ui,
                                        &p,
                                        &mut self.cui,
                                        &self.conn,
                                        &mut conn_actions,
                                    );
                                    if ev == Some(WizardEvent::Close) {
                                        self.chat.page = Page::Day;
                                    }
                                }
                                ui.add_space(40.0);
                            })
                        });
                        screen::kit::to_top(ui, &p, "settings", &scrolled);
                        return;
                    }
                }
                let scrolled = screen::kit::page_scroll(ui, "day").show(ui, |ui| {
                    centred(ui, MAIN_MAX_WIDTH, |ui| {
                        ui.spacing_mut().item_spacing.y = space::S6;
                        events = screen::show(
                            ui,
                            &mut self.screen,
                            &self.snap,
                            self.clock.now(),
                            &mut self.tex,
                            screen::ChatCtx {
                                view: &self.chats,
                                md: &mut self.chat.md,
                            },
                            &mut out,
                        );
                        ui.add_space(40.0);
                    });
                });
                screen::kit::to_top(ui, &p, "day", &scrolled);
            });
        self.send(out);
        for e in events {
            match e {
                ScreenEvent::OpenNote(rel) => {
                    if let Some(v) = &self.vault {
                        open_in_system(&desk_app::day::full_path(v, &rel));
                    }
                }
                ScreenEvent::Chat(a) => actions.push(a),
                ScreenEvent::OpenChat(id) => self.chat.open(&id, &mut actions),
            }
        }
        if let Some(ctx) = self.cui.report.take() {
            self.report_ui.open("tvfix", Some(ctx));
        }
        if let Some((text, key)) = self.screen.report.take() {
            // An error on the day: its words, its key, and room for the rest.
            let subject = text.chars().take(80).collect();
            let body = format!("{text}\n({key})\n\n{}", t("report.draftTail"));
            self.report_ui.open_text("toast", subject, body, None);
        }
        let report = Arc::clone(&self.report);
        let ev = crate::report::dialog(ui, &p, &mut self.report_ui, &report);
        self.on_report(ev);
        self.send_chat(actions);
        self.send_conn(conn_actions);
        self.send_update(update_cmds);
        if let Some(ev) = journal_ev {
            self.on_journal(ev);
        }
        if self.applied_look != (self.theme, self.scale) {
            ui.ctx().request_repaint();
        }
        if self.clock == Clock::Real {
            // Window states and «сегодня» move with the minute; nothing else
            // on screen depends on the clock.
            ui.ctx()
                .request_repaint_after(until_next_minute(self.clock.now()));
        }
        if self.screen.drew_day && !self.day_seen {
            self.day_seen = true;
            crate::perf::trace::mark("day_drawn");
            if let Some(perf) = &mut self.perf {
                perf.day_drawn(ui.ctx());
            }
        }
        if let Some(b) = &mut self.bench {
            b.after_draw(self.screen.shown_date(), &self.snap);
        }
    }
}

/// The title-bar and taskbar icon: the 64 px frame of rust/packaging/icon.ico
/// (the exe's own resource covers Explorer and the shortcuts). Decoded once at
/// start, ~16 KB of pixels.
fn window_icon() -> std::sync::Arc<egui::IconData> {
    const PNG: &[u8] = include_bytes!("../../../packaging/icon-64.png");
    let decoded = (|| {
        let mut reader = png::Decoder::new(std::io::Cursor::new(PNG))
            .read_info()
            .ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight).then(
            || egui::IconData {
                rgba: buf[..info.buffer_size()].to_vec(),
                width: info.width,
                height: info.height,
            },
        )
    })();
    std::sync::Arc::new(decoded.unwrap_or_default())
}

/// Title bar + borders (x) and title bar + taskbar (y) the inner size must leave
/// room for on a monitor of `monitor_size` points.
const WINDOW_CHROME: egui::Vec2 = egui::vec2(16.0, 88.0);

/// The inner size to switch to when `inner` does not fit `monitor`, else `None`.
/// Never below the minimum the viewport allows (820×560).
fn fit_to_monitor(inner: egui::Vec2, monitor: egui::Vec2) -> Option<egui::Vec2> {
    let room = monitor - WINDOW_CHROME;
    if inner.x <= room.x && inner.y <= room.y {
        return None;
    }
    Some(inner.min(room).max(egui::vec2(820.0, 560.0)))
}

impl eframe::App for DeskApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frames += 1;
        // `cpu_usage` is the previous frame (ui + tessellation + paint).
        self.journal
            .on_frame(ctx, frame.info().cpu_usage.map(|s| s * 1000.0));
        if self.frames == 1 {
            self.journal.env(ctx, crate::journal::gl_strings(frame));
        }
        if self.frames == 1 {
            // 1280×860 does not fit a 1024×768 screen (seen on the e2e VM, and
            // small laptops exist): shrink and re-centre once, on the first frame.
            let (inner, monitor) = ctx.input(|i| {
                let v = i.viewport();
                (v.inner_rect.map(|r| r.size()), v.monitor_size)
            });
            if let (Some(inner), Some(monitor)) = (inner, monitor) {
                if let Some(size) = fit_to_monitor(inner, monitor) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                    let at = ((monitor - size - egui::vec2(0.0, WINDOW_CHROME.y)) * 0.5)
                        .max(egui::Vec2::ZERO);
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at.to_pos2()));
                }
            }
        }
        if self.frames == 2 {
            if let Some(v) = self.late_start.take() {
                self.pending = Some(start_app_async(v));
            }
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(h)) => {
                    self.pending = None;
                    self.adopt(ctx, h);
                }
                Ok(Err(e)) => {
                    self.pending = None;
                    eprintln!("strategy-desk: background thread: {e}");
                    tracing::error!(target: "desk_ui::session", error = %e, "desk-app did not start");
                }
                Err(mpsc::TryRecvError::Empty) => {
                    // Not there yet: look again soon (the helper thread
                    // cannot wake us before the handle exists).
                    ctx.request_repaint_after(Duration::from_millis(5));
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
        if let Some(h) = &self.handle {
            self.snap = h.snapshot();
        }
        self.refresh_chats();
        self.refresh_conn();
        self.refresh_update();
        self.refresh_report();
        let seen = self.journal_seen();
        self.journal.after(seen, &self.snap, &self.chats);
        self.journal.fixes(&self.conn.tvfix, &self.report);
        // The tray follows its setting; its events come back here.
        let settings = Arc::clone(&self.snap.settings);
        self.tray.sync(ctx, self.prefs.tray_reminder, &settings);
        for ev in self.tray.poll() {
            self.on_tray(ctx, ev);
        }
        if let Some(perf) = &mut self.perf {
            perf.on_frame(ctx, frame);
        }
        if self.frames >= 2 && self.chat.autochat.is_some() {
            // CONTRACTS «Хуки»: one chat message once the first frame is out.
            let mut actions = Vec::new();
            let waiting = self.chat.autochat_step(&mut actions);
            self.send_chat(actions);
            if waiting {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if let Some(b) = &mut self.bench {
            if let Some(go) = b.before_frame(&self.snap, self.screen.shown_date()) {
                self.screen.go(go);
            }
            ctx.request_repaint_after(Duration::from_millis(20));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let first = self.frames == 1;
        if first {
            crate::perf::trace::mark("first_update_begin");
        }
        self.draw(ui);
        pointing_hand(ui.ctx());
        if first {
            crate::perf::trace::mark("first_update_end");
        }
    }

    /// Textures, and with them egui's font atlas (as wide as the largest
    /// texture allowed), are kept to [`MAX_TEXTURE_SIDE`]: the driver allows
    /// 16384, i.e. a 16384-px-wide atlas that grows 64 KB a row on the CPU
    /// and again in the driver.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(cap) = self.max_texture_side {
            raw.max_texture_side = Some(raw.max_texture_side.map_or(cap, |m| m.min(cap)));
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

/// Opens a vault note with the system's default app. Fire and forget: the
/// spawned opener returns at once, the UI does not wait for it.
fn open_in_system(path: &Path) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = r {
        eprintln!("strategy-desk: could not open {}: {e}", path.display());
        tracing::warn!(target: "desk_ui::action", error = %e, "could not open a file or folder");
    }
}

/// Whether a never-finished setup opens the wizard by itself. Not for
/// `--demo` (the demo vault's day is the point, and the wizard is about the
/// user's own setup) nor for the bench flags, which measure the DAY screen:
/// on a fresh user (a clean CI VM, a new trader) the wizard covered the day
/// and `--bench-data-ready` could only print `data_ready_ms: null`
/// (rust-e2e-windows.yml, 29.11). «Настройки → Мастер настройки» still opens it.
pub fn wizard_on_first_run(opts: &WindowOpts) -> bool {
    !(opts.demo || opts.bench_first_frame || opts.bench_data_ready || opts.bench_switch.is_some())
}

impl DeskApp {
    /// Turn the first-run wizard off for this window (see [`wizard_on_first_run()`]).
    pub fn set_wizard_on_first_run(&mut self, on: bool) {
        self.wizard_on_first_run = on;
    }
}

/// Where the vault comes from, in order: `--vault`, `DESK_VAULT`, `--demo`.
pub fn resolve_vault(opts: &WindowOpts) -> Option<PathBuf> {
    opts.vault
        .clone()
        .or_else(|| {
            std::env::var_os("DESK_VAULT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| opts.demo.then(demo_vault))
}

/// The clock: `--now`, `DESK_NOW`, the demo's «today», else the real one.
pub fn resolve_clock(opts: &WindowOpts) -> anyhow::Result<Clock> {
    let raw = opts
        .now
        .clone()
        .or_else(|| std::env::var("DESK_NOW").ok().filter(|v| !v.is_empty()))
        .or_else(|| opts.demo.then(|| DEMO_NOW.to_owned()));
    match raw {
        None => Ok(Clock::Real),
        Some(s) => parse_now(&s)
            .map(Clock::Fixed)
            .ok_or_else(|| anyhow::anyhow!("--now: cannot read {s:?} (try 2026-10-26T09:40)")),
    }
}

/// Where the journal's files are: this run's file's folder, else
/// `<data>/logs` (the data dir the window's journal is opened in).
fn journal_dir() -> Option<PathBuf> {
    desk_app::journal::current_file()
        .and_then(|f| f.parent().map(Path::to_path_buf))
        .or_else(|| desk_app::paths::data_dir(None).map(|d| desk_app::journal::logs_dir(&d)))
}

/// Opens the window and blocks until it closes.
pub fn run(started: Instant, opts: WindowOpts) -> anyhow::Result<()> {
    let frame_stats = std::env::var_os("DESK_FRAME_STATS").is_some_and(|v| v == "1");
    let autochat = std::env::var_os("DESK_BENCH_AUTOCHAT").is_some_and(|v| v == "1");
    let o = Opts::from_env();
    let clock = resolve_clock(&opts)?;
    let vault = resolve_vault(&opts);
    let benching = opts.bench_first_frame || opts.bench_data_ready;
    let wizard_first = wizard_on_first_run(&opts);
    let perf = (benching || frame_stats || crate::perf::trace::enabled()).then(|| {
        Perf::new(
            started,
            opts.bench_first_frame,
            opts.bench_data_ready,
            frame_stats,
        )
    });
    let bench = opts.bench_switch.map(SwitchBench::new);
    #[allow(unused_mut)] // only the glow build has a vsync switch here
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(t("app.title"))
            .with_app_id("strategy-desk")
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([820.0, 560.0])
            .with_icon(window_icon()),
        // Defaults kept on purpose (checked 26.11): no MSAA, no depth or
        // stencil buffer, the window created hidden and shown after the
        // first painted frame (eframe/glow), no persistence feature.
        ..Default::default()
    };
    #[cfg(feature = "glow")]
    {
        options.glow_options.vsync = o.vsync;
    }
    crate::perf::trace::mark_with(
        "before_run_native",
        &format!(", \"opts\": \"{}\"", o.label()),
    );
    eframe::run_native(
        t("app.title"),
        options,
        Box::new(move |cc| {
            crate::perf::trace::mark("creator_entered");
            if o.inter {
                fonts::install(&cc.egui_ctx);
            }
            theme::apply(&cc.egui_ctx, ThemePreference::System);
            crate::perf::trace::mark("fonts_installed");
            let mut app = DeskApp::with_parts(clock, None, vault.clone());
            app.wizard_on_first_run = wizard_first;
            // desk-app (tokio runtime, watcher, the first index read) never
            // starts on this thread by default: the creator returns at once.
            if o.app_late {
                app.late_start = Some(vault);
            } else if o.app_async {
                app.pending = Some(start_app_async(vault));
            } else {
                let h = start_app(vault).map_err(|e| anyhow::anyhow!("background thread: {e}"))?;
                app.adopt(&cc.egui_ctx, h);
            }
            if o.atlas_full {
                app.max_texture_side = None;
            }
            app.tex.full_everywhere = o.shots_full;
            app.tex.preview_mips = o.shot_mips;
            app.tex.disabled = !o.shots;
            if o.shot_small {
                app.tex.preview_max_w = 640;
            }
            app.perf = perf;
            app.bench = bench;
            app.journal_dir = journal_dir();
            app.report_ui.dir = desk_app::paths::data_dir(None).map(|d| d.join("reports"));
            if autochat {
                let text = std::env::var("DESK_BENCH_AUTOCHAT_TEXT")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| t("home.askToday").to_owned());
                app.chat.autochat = Some(AutoChat::new(text));
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("could not open the window: {e}"))
}

/// «Настройки → Сообщить об ошибке»; `true` = open the dialog.
fn report_card(ui: &mut Ui, p: &Palette) -> bool {
    let mut open = false;
    crate::screen::kit::card(
        ui,
        p,
        Some(t("report.open")),
        crate::screen::kit::CardKind::Plain,
        |ui| {
            crate::screen::kit::para(ui, txt(t("report.cardHint"), text::MD, p.fg_muted));
            if crate::screen::kit::button(ui, p, t("report.open"), false, true).clicked() {
                open = true;
            }
        },
    );
    open
}

// ---------------------------------------------------------------- sidebar

/// The tabs, the lights, the chats.
#[allow(clippy::too_many_arguments)]
fn sidebar(
    ui: &mut Ui,
    p: &Palette,
    update_badge: bool,
    chat: &mut ChatUi,
    chats: &ChatsView,
    conn: &ConnView,
    today: NaiveDate,
    actions: &mut Vec<ChatAction>,
    conn_actions: &mut Vec<Command>,
) -> Option<LightsEvent> {
    ui.spacing_mut().item_spacing.y = space::S3;
    ui.add_space(space::S2);
    ui.label(bold(t("app.title"), text::HEADING, p.fg));
    ui.add_space(space::S4);
    for (key, target) in [
        ("tabs.macro", Some(Page::Day)),
        ("tabs.settings", Some(Page::Settings)),
        ("desk.tab.help", Some(Page::Help)),
    ] {
        let on = target.as_ref() == Some(&chat.page);
        let fill = if on {
            p.accent_soft
        } else {
            egui::Color32::TRANSPARENT
        };
        let color = if on {
            p.accent
        } else if target.is_some() {
            p.fg
        } else {
            p.fg_muted
        };
        let r = Frame::new()
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(crate::theme::radius::SM))
            .inner_margin(Margin::symmetric(space::S5 as i8, space::S3 as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let label = if on {
                    bold(t(key), text::BASE, color)
                } else {
                    txt(t(key), text::BASE, color)
                };
                if update_badge && key == "tabs.settings" {
                    // A quiet badge: a newer version is there (no popups).
                    ui.horizontal(|ui| {
                        ui.label(label);
                        crate::screen::kit::chip(
                            ui,
                            p,
                            t("upd.badge"),
                            crate::screen::kit::Tone::Neutral,
                            text::XS,
                        );
                    });
                } else {
                    ui.label(label);
                }
            })
            .response;
        match target {
            Some(page) => {
                let r = ui
                    .interact(r.rect, ui.scope_id().with(key), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let label = t(key);
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
                if r.clicked() {
                    chat.page = page;
                }
            }
            None => {
                r.on_hover_text(t("desk.soon"));
            }
        }
    }
    ui.add_space(space::S6);
    let ev = connect::lights::show(ui, p, conn, conn_actions);
    ui.add_space(space::S6);
    let list_h = (ui.available_height() - space::S4).max(80.0);
    actions.extend(chat_view::sidebar_list(ui, p, chat, chats, today, list_h));
    ev
}

fn theme_pref(th: connect::Theme) -> ThemePreference {
    match th {
        connect::Theme::System => ThemePreference::System,
        connect::Theme::Light => ThemePreference::Light,
        connect::Theme::Dark => ThemePreference::Dark,
    }
}

// ---------------------------------------------------------------- --bench-switch

/// `--bench-switch N`: switch the day N times; each time is measured from
/// the command to the start of the frame after the one that drew the new
/// day (that frame has then been painted and swapped).
struct SwitchBench {
    n: u32,
    days: Vec<NaiveDate>,
    next: usize,
    pending: Option<(NaiveDate, Instant)>,
    drawn: bool,
    results: Vec<f64>,
    started: Instant,
}

const SWITCH_TIMEOUT: Duration = Duration::from_secs(10);

impl SwitchBench {
    fn new(n: u32) -> Self {
        Self {
            n,
            days: Vec::new(),
            next: 0,
            pending: None,
            drawn: false,
            results: Vec::new(),
            started: Instant::now(),
        }
    }

    fn finish(&self, timeout: bool) -> ! {
        let list: Vec<String> = self.results.iter().map(|ms| format!("{ms:.1}")).collect();
        let extra = if timeout { ", \"timeout\": true" } else { "" };
        println!("{{\"switch_ms\": [{}]{extra}}}", list.join(", "));
        // As with --bench-first-frame: the numbers are out, leave at once.
        std::process::exit(if timeout { 1 } else { 0 });
    }

    /// Called at the top of a frame; returns a day to open.
    fn before_frame(&mut self, snap: &Snapshot, shown: Option<NaiveDate>) -> Option<NaiveDate> {
        if let Some((_, t0)) = self.pending {
            if self.drawn {
                self.results.push(t0.elapsed().as_secs_f64() * 1000.0);
                self.pending = None;
                self.drawn = false;
            } else if t0.elapsed() > SWITCH_TIMEOUT {
                self.finish(true);
            } else {
                return None;
            }
        }
        if self.results.len() as u32 >= self.n {
            self.finish(false);
        }
        if self.days.is_empty() {
            // Wait for the index and the first day.
            let ready = snap.day.as_ref().is_some_and(|d| Some(d.date) == shown)
                && snap.days_index.len() >= 2;
            if !ready {
                if self.started.elapsed() > SWITCH_TIMEOUT {
                    eprintln!("strategy-desk: --bench-switch needs a vault with at least two days");
                    self.finish(true);
                }
                return None;
            }
            self.days = snap.days_index.iter().map(|m| m.date).collect();
        }
        let mut target = self.days[self.next % self.days.len()];
        if Some(target) == shown {
            self.next += 1;
            target = self.days[self.next % self.days.len()];
        }
        self.next += 1;
        self.pending = Some((target, Instant::now()));
        Some(target)
    }

    fn after_draw(&mut self, shown: Option<NaiveDate>, snap: &Snapshot) {
        if let Some((target, _)) = self.pending {
            if shown == Some(target) && snap.day.as_ref().is_some_and(|d| d.date == target) {
                self.drawn = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn repaint_lands_just_after_the_minute() {
        let t = chrono::Utc
            .with_ymd_and_hms(2026, 11, 26, 9, 15, 42)
            .unwrap();
        assert_eq!(until_next_minute(t), Duration::from_millis(18_050));
        let t = chrono::Utc
            .with_ymd_and_hms(2026, 11, 26, 9, 15, 0)
            .unwrap();
        assert_eq!(until_next_minute(t), Duration::from_millis(60_050));
    }
}

#[cfg(test)]
mod fit_tests {
    use super::fit_to_monitor;
    use eframe::egui::vec2;

    #[test]
    fn the_default_window_shrinks_on_a_small_screen_only() {
        assert_eq!(
            fit_to_monitor(vec2(1280.0, 860.0), vec2(1920.0, 1080.0)),
            None
        );
        assert_eq!(
            fit_to_monitor(vec2(1280.0, 860.0), vec2(1024.0, 768.0)),
            Some(vec2(1008.0, 680.0))
        );
        assert_eq!(
            fit_to_monitor(vec2(1280.0, 860.0), vec2(1366.0, 768.0)),
            Some(vec2(1280.0, 680.0))
        );
        // Never under the viewport's minimum.
        assert_eq!(
            fit_to_monitor(vec2(1280.0, 860.0), vec2(800.0, 600.0)),
            Some(vec2(820.0, 560.0))
        );
    }
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn the_window_icon_decodes() {
        let icon = super::window_icon();
        assert_eq!((icon.width, icon.height), (64, 64));
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
    }
}

/// Everything that takes a click shows the hand (owner, 13.12.2026): egui's
/// own `interact_cursor` covers buttons only, the desk also has clickable
/// rows, pills and pictures. A widget that also drags (a text field, a
/// slider, a window's title) keeps its own cursor.
fn pointing_hand(ctx: &egui::Context) {
    let over = ctx.viewport(|vp| {
        vp.interact_widgets.hovered.iter().any(|id| {
            vp.this_pass
                .widgets
                .get(*id)
                .is_some_and(|w| w.enabled && w.sense.senses_click() && !w.sense.senses_drag())
        })
    });
    // A clickable label still lets its text be selected, so egui shows the
    // text cursor over it (owner, 13.12.2026 19:38: «курсор становится чертой»).
    let icon = ctx.output(|o| o.cursor_icon);
    if over && matches!(icon, egui::CursorIcon::Default | egui::CursorIcon::Text) {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}
