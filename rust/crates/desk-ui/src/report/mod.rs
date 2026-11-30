//! «Сообщить об ошибке»: the model (a mirror of the contract until it
//! lands) and the dialog.

pub mod model;
pub mod view;

pub use model::{
    draft_from, may_add, report_of, BugContext, BugReport, ReportCommand, ReportState, ReportView,
    ShotRefused, MAX_SHOTS, NOT_CONFIGURED,
};
pub use view::{dialog, ReportEvent, ReportUi};
