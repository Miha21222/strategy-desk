//! «Исправить» on the TradingView row: desk-app walks the ladder of
//! CONTRACTS «Автоисправление TradingView» (`Fix::TvAuto` →
//! `Command::FixTradingView`) and publishes `Snapshot::tv_fix` after every
//! step; the UI shows it and answers its questions (`TvFixConfirm`).

use std::sync::Arc;

use desk_app::Snapshot;

pub use desk_app::tv_fix::TV_DESKTOP_URL;
pub use desk_app::{TvFixState, TvFixView};
pub use desk_core::tv_fix::StepOutcome;

/// The summary of a ladder that found no TradingView Desktop.
pub const NO_EXE: &str = "tvfix.fail.no_exe";

/// The ladder of a snapshot.
pub fn tvfix_of(snap: &Snapshot) -> Arc<TvFixView> {
    Arc::clone(&snap.tv_fix)
}

/// The ladder failed because there is no TradingView Desktop to start.
pub fn exe_missing(v: &TvFixView) -> bool {
    matches!(&v.state, TvFixState::Failed { summary_key, .. } if summary_key == NO_EXE)
}

/// The ladder is doing or showing something (the box under the row).
pub fn active(v: &TvFixView) -> bool {
    v.state != TvFixState::Idle || !v.steps.is_empty()
}

/// Running or waiting for an answer: «Исправить» waits.
pub fn busy(v: &TvFixView) -> bool {
    matches!(
        v.state,
        TvFixState::Running { .. } | TvFixState::NeedsConfirm { .. }
    )
}
