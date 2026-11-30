//! «Сообщить об ошибке»: what the dialog sends and what desk-app says back.
//!
//! A LOCAL MIRROR of CONTRACTS «Отчёт об ошибке» until desk-app's types land
//! (as `update/model.rs` was). The swap re-exports `BugContext`, `BugReport`,
//! `ReportState` and `draft_from` from desk-app and maps [`ReportCommand`]
//! onto `SendBugReport` / `SaveBugReport`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use desk_app::Snapshot;

/// At most this many screenshots go with a report.
pub const MAX_SHOTS: usize = 5;

/// The picture types a report takes.
pub const SHOT_EXT: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// What a report is about when it starts from a failure (a fix, a toast).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BugContext {
    /// `tvfix`, `error`, … (where the dialog was opened from).
    pub area: String,
    /// The subject line the dialog proposes.
    pub subject: String,
    /// The failure in the words the owner saw.
    pub summary: String,
    pub error_key: String,
    pub detail: String,
    /// The ladder's lines (`✓ Ищу TradingView Desktop`), if any.
    pub steps: Vec<String>,
}

/// The body the dialog proposes for a context (the owner edits it).
pub fn draft_from(ctx: &BugContext) -> String {
    let mut s = String::new();
    if !ctx.summary.is_empty() {
        s.push_str(&ctx.summary);
        s.push_str("\n\n");
    }
    for line in &ctx.steps {
        s.push_str(line);
        s.push('\n');
    }
    if !ctx.steps.is_empty() {
        s.push('\n');
    }
    s.push_str(crate::i18n::t("report.draftTail"));
    s
}

/// One report as the owner wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BugReport {
    pub subject: String,
    pub body: String,
    pub attach_journal: bool,
    pub screenshots: Vec<PathBuf>,
    /// For an answer; `None` = anonymous.
    pub email: Option<String>,
    pub context: Option<BugContext>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ReportState {
    #[default]
    Idle,
    Sending,
    Sent {
        id: String,
    },
    Failed {
        /// `report.error.*` (`report.error.not_configured`: this build has
        /// nowhere to send; the file is the way).
        error_key: String,
        detail: String,
    },
    /// Written by `SaveBugReport`.
    Saved {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportView {
    pub state: ReportState,
}

/// What the dialog asks desk-app for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportCommand {
    /// «Отправить» → `SendBugReport`.
    Send(Box<BugReport>),
    /// «Сохранить в файл…» → `SaveBugReport`.
    Save(Box<BugReport>, PathBuf),
}

/// The key of a build with nowhere to send.
pub const NOT_CONFIGURED: &str = "report.error.not_configured";

/// The report state of a snapshot (none until desk-app has the field).
pub fn report_of(_snap: &Snapshot) -> Arc<ReportView> {
    Arc::default()
}

/// Why a screenshot is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotRefused {
    /// [`MAX_SHOTS`] are there already.
    Full,
    /// Not png/jpg/webp.
    Type,
    /// The same file twice.
    Twice,
}

impl ShotRefused {
    pub fn key(self) -> &'static str {
        match self {
            ShotRefused::Full => "report.shots.full",
            ShotRefused::Type => "report.shots.type",
            ShotRefused::Twice => "report.shots.twice",
        }
    }
}

/// May `path` join `shots`?
pub fn may_add(shots: &[PathBuf], path: &Path) -> Result<(), ShotRefused> {
    if shots.len() >= MAX_SHOTS {
        return Err(ShotRefused::Full);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !SHOT_EXT.contains(&ext.as_str()) {
        return Err(ShotRefused::Type);
    }
    if shots.iter().any(|s| s == path) {
        return Err(ShotRefused::Twice);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_pictures_of_three_kinds_and_no_twins() {
        let mut shots: Vec<PathBuf> = Vec::new();
        for i in 0..MAX_SHOTS {
            let p = PathBuf::from(format!("shot{i}.PNG"));
            assert_eq!(may_add(&shots, &p), Ok(()));
            shots.push(p);
        }
        assert_eq!(
            may_add(&shots, Path::new("six.png")),
            Err(ShotRefused::Full)
        );
        shots.pop();
        assert_eq!(may_add(&shots, Path::new("a.webp")), Ok(()));
        assert_eq!(may_add(&shots, Path::new("a.jpeg")), Ok(()));
        assert_eq!(may_add(&shots, Path::new("a.gif")), Err(ShotRefused::Type));
        assert_eq!(may_add(&shots, Path::new("noext")), Err(ShotRefused::Type));
        assert_eq!(
            may_add(&shots, Path::new("shot0.PNG")),
            Err(ShotRefused::Twice)
        );
    }

    #[test]
    fn a_draft_carries_the_failure_and_the_steps() {
        let ctx = BugContext {
            summary: "Порт не открылся".into(),
            steps: vec!["✓ Ищу".into(), "✗ Жду порт".into()],
            ..Default::default()
        };
        let d = draft_from(&ctx);
        assert!(
            d.starts_with("Порт не открылся\n\n✓ Ищу\n✗ Жду порт\n\n"),
            "{d}"
        );
        assert!(!draft_from(&BugContext::default()).is_empty());
    }
}
