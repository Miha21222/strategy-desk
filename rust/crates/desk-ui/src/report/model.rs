//! «Сообщить об ошибке» (CONTRACTS «Отчёт об ошибке»): desk-app's types and
//! the UI's own check of the pictures before they are added (desk-app checks
//! the whole report again before it goes).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use desk_app::Snapshot;

pub use desk_app::report::{draft_from, report_configured};
pub use desk_app::{BugContext, BugReport, ReportState, ReportView};

/// At most this many screenshots go with a report.
pub const MAX_SHOTS: usize = 5;

/// The picture types a report takes.
pub const SHOT_EXT: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// The key of a build with nowhere to send (`report_url` empty).
pub const NOT_CONFIGURED: &str = "report.error.not_configured";

/// The report state of a snapshot.
pub fn report_of(snap: &Snapshot) -> Arc<ReportView> {
    Arc::clone(&snap.report)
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
}
