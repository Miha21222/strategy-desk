//! desk-app: everything that waits on something (disk, processes, network).
//!
//! The UI never calls into this crate synchronously on the frame path: it sends
//! a `Command` and renders the latest `Snapshot`. See docs/rust/CONTRACTS.md.

pub mod alerts_run;
pub mod app;
pub mod awake;
pub mod chat;
pub mod claude;
pub mod day;
pub mod diagnose;
pub mod fetch;
pub mod journal;
pub mod macro_env;
pub mod open_url;
pub mod ops;
pub mod paths;
pub mod pins;
pub mod plan_run;
pub mod report;
pub mod run;
pub mod runtime;
pub mod scheduler;
pub mod secrets;
pub mod session_env;
pub mod settings_store;
pub mod shots;
pub mod status;
pub mod tasks;
pub mod tv_fix;
pub mod tv_launch;
pub mod update;
pub mod uv_fetch;
pub mod vault_template;
pub mod vault_write;
pub mod watch;

pub use app::{AppConfig, AppHandle, Command, ShotState, Snapshot, UpdateDeps, UserError};
pub use chat::{ChatCommand, ChatItem, ChatKind, ChatMeta, ChatsView, Transcript};
pub use day::DayMark;
pub use report::{BugContext, BugReport, ReportState, ReportView};
pub use tv_fix::{TvFixState, TvFixView};
pub use update::{UpdateBlock, UpdateState, UpdateView};
