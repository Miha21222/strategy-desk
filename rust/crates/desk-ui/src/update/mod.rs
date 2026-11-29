//! Stage 7 updates: the block in «Настройки» and the sidebar's badge.

pub mod model;
pub mod view;

pub use model::{
    has_update, prefs_of, to_commands, update_of, BlockReason, UpdateCommand, UpdatePrefs,
    UpdateState, UpdateView,
};
