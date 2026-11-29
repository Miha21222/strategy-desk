//! The update contract (CONTRACTS «Обновления (этап 7)»): desk-app's
//! `UpdateView` in the snapshot, the three commands, and the two settings
//! (`update_check`, `tray_reminder`) that go out with `SaveSettings`.

use std::sync::Arc;

use desk_app::{Command, Snapshot};
use desk_core::settings::Settings;

pub use desk_app::update::{UpdateBlock as BlockReason, UpdateState, UpdateView};

/// A newer version is there (the sidebar's quiet badge).
pub fn has_update(up: &UpdateView) -> bool {
    matches!(
        up.state,
        UpdateState::Available { .. }
            | UpdateState::Downloading { .. }
            | UpdateState::Ready { .. }
            | UpdateState::Blocked { .. }
    )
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
        prefs_of(&Settings::default())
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

/// The update state of a snapshot.
pub fn update_of(snap: &Snapshot) -> Arc<UpdateView> {
    Arc::clone(&snap.update)
}

/// The two settings as stored.
pub fn prefs_of(s: &Settings) -> UpdatePrefs {
    UpdatePrefs {
        update_check: s.update_check,
        tray_reminder: s.tray_reminder,
    }
}

/// Into desk-app's commands; the switches save the settings shown (`current`).
pub fn to_commands(c: &UpdateCommand, current: &Settings) -> Vec<Command> {
    vec![match c {
        UpdateCommand::CheckUpdate => Command::CheckUpdate,
        UpdateCommand::DownloadUpdate => Command::DownloadUpdate,
        UpdateCommand::InstallUpdate => Command::InstallUpdate,
        UpdateCommand::SavePrefs(p) => {
            let mut s = current.clone();
            s.update_check = p.update_check;
            s.tray_reminder = p.tray_reminder;
            Command::SaveSettings(Box::new(s))
        }
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switches_save_the_whole_settings() {
        let s = Settings {
            vault: Some("C:\\v".into()),
            ..Settings::default()
        };
        let out = to_commands(
            &UpdateCommand::SavePrefs(UpdatePrefs {
                update_check: false,
                tray_reminder: true,
            }),
            &s,
        );
        let [Command::SaveSettings(n)] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert!(!n.update_check && n.tray_reminder);
        assert_eq!(n.vault, s.vault);
        assert_eq!(
            to_commands(&UpdateCommand::InstallUpdate, &s),
            vec![Command::InstallUpdate]
        );
        assert_eq!(
            UpdatePrefs::default(),
            UpdatePrefs {
                update_check: true,
                tray_reminder: false
            }
        );
    }
}
