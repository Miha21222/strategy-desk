//! The TradingView ladder: desk-app's view of it and the box under the
//! TradingView row.

pub mod model;
pub mod view;

pub use model::{
    active, busy, exe_missing, tvfix_of, StepOutcome, TvFixState, TvFixView, NO_EXE, TV_DESKTOP_URL,
};
pub use view::{ladder, TvFixEvent};
