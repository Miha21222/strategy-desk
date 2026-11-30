//! desk-ui: the egui window of Strategy Desk. It draws the last snapshot and
//! sends commands; it never waits on disk, network or another process.

pub mod app;
pub mod chat;
pub mod cli;
pub mod clock;
pub mod connect;
pub mod fonts;
pub mod gauge;
pub mod help;
pub mod i18n;
mod i18n_connect;
mod i18n_ru;
pub mod journal;
pub mod opts;
pub mod perf;
pub mod report;
pub mod screen;
pub mod settings;
pub mod theme;
pub mod tray;
pub mod tvfix;
pub mod update;

// The pixel snapshots run on Linux only (the font rasteriser differs elsewhere), so
// helpers that only they call are dead code on Windows CI, where clippy runs with
// -D warnings. Three red Windows runs came from that; this closes the class.
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod snapshots;
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod snapshots_chat;
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod snapshots_connect;
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod snapshots_fixes;
#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod snapshots_help;
