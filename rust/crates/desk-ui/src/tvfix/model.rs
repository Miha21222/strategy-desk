//! «Исправить» on the TradingView row: desk-app walks a ladder of steps
//! (find the exe, close a flagless TradingView after asking, start it with
//! the debugging port, wait for the port, find the chart tab) and the UI
//! shows each step as it goes.
//!
//! A LOCAL MIRROR of CONTRACTS «Автоисправление TradingView» until desk-app's
//! types land (as `update/model.rs` was): the shapes here are what the UI
//! needs; the swap replaces them with re-exports and `to_command` with the
//! real `Command`s.

use std::sync::Arc;

use desk_app::Snapshot;

use crate::report::BugContext;

/// Where «Установить TradingView» leads.
pub const TV_DOWNLOAD_URL: &str = "https://www.tradingview.com/desktop/";

/// The error key of a ladder that found no TradingView Desktop.
pub const NOT_INSTALLED: &str = "tvfix.error.not_installed";

/// How one step of the ladder went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Running,
    Ok,
    Failed,
    /// Not needed this time (TradingView was not running, nothing to close).
    Skipped,
}

/// One line of the ladder: the step's id (`tvfix.step.<id>` names it), how
/// it went, and a short detail (a port, an exit code; never a secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepLine {
    pub step: String,
    pub state: StepState,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TvFixState {
    #[default]
    Idle,
    Running {
        step: String,
    },
    /// A step that closes something waits for the owner (`TvFixConfirm`).
    NeedsConfirm {
        /// `tvfix.confirm.*`.
        question_key: String,
        vars: Vec<(String, String)>,
    },
    Fixed,
    Failed {
        /// `tvfix.error.*` (or any key the UI can say).
        error_key: String,
        detail: String,
    },
}

/// The ladder as the snapshot carries it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TvFixView {
    pub state: TvFixState,
    /// Every step so far, in order.
    pub steps: Vec<StepLine>,
}

/// What the TradingView row asks desk-app for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvFixCommand {
    /// «Исправить» → `FixTradingView`.
    Fix,
    /// «Да» / «Нет» → `TvFixConfirm(bool)`.
    Confirm(bool),
    /// «Установить TradingView» → `OpenUrl`.
    OpenUrl(String),
}

/// The ladder of a snapshot (none until desk-app has the field).
pub fn tvfix_of(_snap: &Snapshot) -> Arc<TvFixView> {
    Arc::default()
}

/// The ladder failed because there is no TradingView Desktop to start.
pub fn exe_missing(v: &TvFixView) -> bool {
    matches!(&v.state, TvFixState::Failed { error_key, .. } if error_key == NOT_INSTALLED)
}

/// The ladder is doing or showing something (the box under the row).
pub fn active(v: &TvFixView) -> bool {
    v.state != TvFixState::Idle || !v.steps.is_empty()
}

/// What a report about a failed ladder starts from.
pub fn context(v: &TvFixView) -> BugContext {
    let (error_key, detail) = match &v.state {
        TvFixState::Failed { error_key, detail } => (error_key.clone(), detail.clone()),
        _ => (String::new(), String::new()),
    };
    BugContext {
        area: "tvfix".into(),
        subject: crate::i18n::t("tvfix.report.subject").to_owned(),
        summary: super::view::failure_text(&error_key, &detail),
        error_key,
        detail,
        steps: v
            .steps
            .iter()
            .map(|s| {
                let mark = super::view::step_mark(s.state);
                let name = super::view::step_name(&s.step);
                if s.detail.is_empty() {
                    format!("{mark} {name}")
                } else {
                    format!("{mark} {name}: {}", s.detail)
                }
            })
            .collect(),
    }
}
