//! The update contract as the UI reads it (CONTRACTS, stage 7: Commands
//! `CheckUpdate` / `DownloadUpdate` / `InstallUpdate`, `Snapshot::update`,
//! `Settings::{update_check, tray_reminder}`).
//!
//! desk-app's half is being written next door, so the types are spelled out
//! here, and this module is the ONE place that changes when it lands: the
//! types become `pub use desk_app::…`, [`update_of`] / [`prefs_of`] read the
//! snapshot and [`to_commands`] maps one to one.

use std::sync::Arc;

use desk_app::{Command, Snapshot};

/// Why «Установить» waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    ChatRunning,
    TaskRunning,
    ReviewRunning,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        /// Markdown (the release notes).
        notes: String,
    },
    Downloading {
        version: String,
        done: u64,
        total: u64,
    },
    Ready {
        version: String,
    },
    Blocked {
        version: String,
        reason: BlockReason,
    },
    Failed {
        error_key: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct UpdateView {
    pub state: UpdateState,
    /// The running version.
    pub current: String,
    /// Unix ms of the last check; 0 = never.
    pub checked_at: i64,
}

impl UpdateView {
    /// A newer version is there (the sidebar's quiet badge).
    pub fn has_update(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Available { .. }
                | UpdateState::Downloading { .. }
                | UpdateState::Ready { .. }
                | UpdateState::Blocked { .. }
        )
    }
}

/// `Settings::update_check` (default on) and `Settings::tray_reminder`
/// (default OFF: the owner has not said yes to TZ item 24 yet).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdatePrefs {
    pub update_check: bool,
    pub tray_reminder: bool,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            update_check: true,
            tray_reminder: false,
        }
    }
}

/// What the update block asks desk-app for.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateCommand {
    CheckUpdate,
    DownloadUpdate,
    InstallUpdate,
    /// The two settings (→ `SaveSettings` with them set).
    SavePrefs(UpdatePrefs),
}

/// The update state of a snapshot. Not in desk-app yet: «ещё не проверяли»
/// with this build's version.
pub fn update_of(_snap: &Snapshot) -> Arc<UpdateView> {
    Arc::new(UpdateView {
        current: env!("CARGO_PKG_VERSION").to_owned(),
        ..UpdateView::default()
    })
}

/// The two settings of a snapshot (defaults until `Settings` has them).
pub fn prefs_of(_snap: &Snapshot) -> UpdatePrefs {
    UpdatePrefs::default()
}

/// The bridge: nothing in desk-app takes these yet; traced and dropped.
pub fn to_commands(c: &UpdateCommand) -> Vec<Command> {
    let what = format!("{c:?}");
    crate::perf::trace::event(
        "update_command_unwired",
        &format!(", \"command\": {what:?}"),
    );
    Vec::new()
}
