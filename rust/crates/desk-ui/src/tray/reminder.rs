//! Which reminder is due (TZ item 24): at the start of each window the
//! schedule plans for today (`desk_core::schedule::planned_runs`: weekdays,
//! the windows that are on, the exchanges' clocks), once per window and day,
//! within a grace period so a sleeping PC does not ring an hour late.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use desk_core::schedule::planned_runs;
use desk_core::settings::Settings;
use desk_core::windows::{kyiv_now, WindowId, KYIV};

/// How late a reminder may still come.
pub const GRACE_MIN: i64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reminder {
    pub date: NaiveDate,
    pub window: WindowId,
}

/// The i18n key of a reminder's text.
pub fn text_key(w: WindowId) -> &'static str {
    match w {
        WindowId::Eu => "tray.toast.eu",
        WindowId::Us => "tray.toast.us",
        WindowId::Review => "tray.toast.review",
    }
}

/// The reminder due at `now` that was not shown yet, if any.
pub fn due(
    now: DateTime<Utc>,
    settings: &Settings,
    shown: &BTreeSet<Reminder>,
) -> Option<Reminder> {
    let k = kyiv_now(now);
    let local = now.with_timezone(&KYIV).naive_local();
    planned_runs(k.date, settings).into_iter().find_map(|run| {
        let at = k.date.and_time(run.at_local);
        let r = Reminder {
            date: k.date,
            window: run.window,
        };
        (local >= at && local < at + Duration::minutes(GRACE_MIN) && !shown.contains(&r))
            .then_some(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Kyiv wall clock → UTC (late November: UTC+2).
    fn at(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        KYIV.with_ymd_and_hms(2026, 11, d, h, m, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn each_window_rings_once_at_its_start() {
        let s = Settings::default();
        let mut shown = BTreeSet::new();
        // Friday 27.11: nothing before 09:30.
        assert_eq!(due(at(27, 9, 29), &s, &shown), None);
        let r = due(at(27, 9, 30), &s, &shown).unwrap();
        assert_eq!(r.window, WindowId::Eu);
        shown.insert(r);
        assert_eq!(due(at(27, 9, 31), &s, &shown), None, "once");
        // The US window follows the exchanges' clocks (16:00 in late November).
        assert_eq!(
            due(at(27, 16, 0), &s, &shown).map(|r| r.window),
            Some(WindowId::Us)
        );
        assert_eq!(
            due(at(27, 20, 5), &s, &shown).map(|r| r.window),
            Some(WindowId::Review)
        );
    }

    #[test]
    fn late_weekend_and_switched_off_windows_stay_quiet() {
        let mut s = Settings::default();
        let none = BTreeSet::new();
        assert_eq!(due(at(27, 9, 46), &s, &none), None, "past the grace period");
        assert_eq!(due(at(28, 9, 30), &s, &none), None, "Saturday");
        s.schedule.eu = false;
        assert_eq!(due(at(27, 9, 30), &s, &none), None, "window off");
    }
}
