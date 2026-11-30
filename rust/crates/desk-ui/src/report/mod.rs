//! «Сообщить об ошибке»: desk-app's report types and the dialog.

pub mod model;
pub mod view;

pub use model::{
    draft_from, may_add, report_configured, report_of, BugContext, BugReport, ReportState,
    ReportView, ShotRefused, MAX_SHOTS, NOT_CONFIGURED,
};
pub use view::{dialog, ReportEvent, ReportUi};
