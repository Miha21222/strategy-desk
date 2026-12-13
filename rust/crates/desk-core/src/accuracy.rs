//! «Точность анализа» (owner's request of 13.12.2026): the day's plans laid
//! over what the window did, as one number per window and per day.
//!
//! Nothing here looks at the market: every input is a verdict the skills
//! already wrote into the vault (`review_<D>.json`, `ott_<D>_<SYM>.json`).
//! Four parts, each 0..1, weighted; a part without data is left out and the
//! rest keep their proportions.
//!
//! | Part | Weight | From |
//! | --- | --- | --- |
//! | side | 30 | `score.after_hit` / `score.needle_hit`: did the scale name the window's side |
//! | path | 30 | `ott.review.theses[].ok`: lines of the trajectory plan that held |
//! | arguments | 25 | `factors[].hit` weighted by `share` |
//! | scale | 15 | how close the plan's needle stood to the fact's needle |
//!
//! The weights are a starting point, to be calibrated on history.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ott::OttPlan;
use crate::vault::ReviewRegion;

pub const W_SIDE: f64 = 30.0;
pub const W_PATH: f64 = 30.0;
pub const W_ARGS: f64 = 25.0;
pub const W_SCALE: f64 = 15.0;

/// How many calendar days back the chart looks.
pub const HISTORY_DAYS: i64 = 30;

/// One window's accuracy: the parts (0..1) and their weighted total (0..100).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowAccuracy {
    pub side: Option<f64>,
    pub path: Option<f64>,
    pub args: Option<f64>,
    pub scale: Option<f64>,
    pub total: f64,
}

/// One day on the chart.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccuracyPoint {
    pub date: NaiveDate,
    pub eu: Option<WindowAccuracy>,
    pub us: Option<WindowAccuracy>,
    /// The mean of the day's windows, 0..100.
    pub total: f64,
}

/// Where the window ended on the scale's axis: the skill's `facts.needle`,
/// else the window's move in ADR (`facts.chg_adr`, one ADR = the end of the
/// dial). `None` when the review has neither.
pub fn fact_needle(rv: &ReviewRegion) -> Option<f64> {
    let f = rv.facts.as_ref()?;
    f.needle
        .or_else(|| f.chg_adr.map(|c| c * 100.0))
        .filter(|x| x.is_finite())
        .map(|x| x.clamp(-100.0, 100.0))
}

/// The needle the plan was made with: after the discussion when there was one.
pub fn plan_needle(rv: &ReviewRegion) -> Option<f64> {
    rv.after.or(rv.needle).filter(|x| x.is_finite())
}

fn side(rv: &ReviewRegion) -> Option<f64> {
    let sc = rv.score.as_ref()?;
    let hit = if rv.after.is_some() {
        sc.after_hit.as_deref()
    } else {
        sc.needle_hit.as_deref()
    };
    match hit {
        Some("1") => Some(1.0),
        Some("0") => Some(0.0),
        _ => None,
    }
}

/// Share of the arguments' weight that pointed where the window went.
fn args(rv: &ReviewRegion) -> Option<f64> {
    let (mut ok, mut all) = (0.0, 0.0);
    for x in &rv.factors {
        let hit = match x.hit.as_deref() {
            Some("1") => true,
            Some("0") => false,
            _ => continue,
        };
        let w = x
            .share
            .as_ref()
            .and_then(|s| s.as_f64())
            .filter(|w| w.is_finite() && *w > 0.0)
            .unwrap_or(1.0);
        all += w;
        if hit {
            ok += w;
        }
    }
    (all > 0.0).then(|| ok / all)
}

/// One plan's path: the scored lines that held; without them the verdict.
pub fn plan_path(plan: &OttPlan) -> Option<f64> {
    if let Some((ok, n)) = plan.review.as_ref().map(|r| r.held()).filter(|x| x.1 > 0) {
        return Some(ok as f64 / n as f64);
    }
    match plan.path_verdict.trim().to_lowercase().as_str() {
        "по плану" => Some(1.0),
        "частично по плану" | "частично" => Some(0.5),
        "не по плану" => Some(0.0),
        _ => None,
    }
}

fn path(plans: &[OttPlan]) -> Option<f64> {
    let v: Vec<f64> = plans
        .iter()
        .filter(|p| !p.skipped && !p.test)
        .filter_map(plan_path)
        .collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn scale(rv: &ReviewRegion) -> Option<f64> {
    let (p, f) = (plan_needle(rv)?, fact_needle(rv)?);
    Some((1.0 - (p - f).abs() / 200.0).clamp(0.0, 1.0))
}

/// One window. `None` when nothing about it was scored.
pub fn window(rv: Option<&ReviewRegion>, plans: &[OttPlan]) -> Option<WindowAccuracy> {
    let rv = rv.filter(|rv| rv.missing.as_deref().is_none_or(str::is_empty));
    let a = WindowAccuracy {
        side: rv.and_then(side),
        path: path(plans),
        args: rv.and_then(args),
        scale: rv.and_then(scale),
        total: 0.0,
    };
    let parts = [
        (a.side, W_SIDE),
        (a.path, W_PATH),
        (a.args, W_ARGS),
        (a.scale, W_SCALE),
    ];
    // The scale's distance alone says nothing about the analysis.
    if a.side.is_none() && a.path.is_none() && a.args.is_none() {
        return None;
    }
    let weight: f64 = parts.iter().filter(|p| p.0.is_some()).map(|p| p.1).sum();
    let sum: f64 = parts.iter().filter_map(|p| p.0.map(|v| v * p.1)).sum();
    Some(WindowAccuracy {
        total: 100.0 * sum / weight,
        ..a
    })
}

/// One day from its windows. `None` when neither was scored.
pub fn day(
    date: NaiveDate,
    eu: Option<WindowAccuracy>,
    us: Option<WindowAccuracy>,
) -> Option<AccuracyPoint> {
    let v: Vec<f64> = [eu, us].iter().flatten().map(|w| w.total).collect();
    (!v.is_empty()).then(|| AccuracyPoint {
        date,
        eu,
        us,
        total: v.iter().sum::<f64>() / v.len() as f64,
    })
}

/// The mean of the last `n` points up to and including index `i`.
pub fn trailing_mean(points: &[AccuracyPoint], i: usize, n: usize) -> f64 {
    let from = (i + 1).saturating_sub(n.max(1));
    let s = &points[from..=i];
    s.iter().map(|p| p.total).sum::<f64>() / s.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rv(v: serde_json::Value) -> ReviewRegion {
        serde_json::from_value(v).unwrap()
    }

    fn plan(oks: &[Option<bool>], verdict: &str) -> OttPlan {
        let theses: Vec<_> = oks
            .iter()
            .map(|ok| json!({"thesis": "POI", "ok": ok}))
            .collect();
        let raw = json!({"date": "2026-12-11", "review": {"verdict": verdict, "theses": theses}});
        crate::ott::normalize_plan(&raw, "2026-12-11", "FDAX").unwrap()
    }

    #[test]
    fn a_window_weighs_its_four_parts() {
        let r = rv(json!({
            "needle": -40, "facts": {"dir": "SHORT", "chg_adr": -0.6},
            "score": {"needle_hit": "1"},
            "factors": [
                {"factor": "a", "share": 30, "hit": "1"},
                {"factor": "b", "share": "10", "hit": "0"},
                {"factor": "c", "share": 5, "hit": ""},
            ],
        }));
        let p = plan(&[Some(true), Some(true), Some(false), None], "");
        let a = window(Some(&r), &[p]).unwrap();
        assert_eq!(a.side, Some(1.0));
        assert_eq!(a.args, Some(0.75));
        assert!((a.path.unwrap() - 2.0 / 3.0).abs() < 1e-9);
        assert!((a.scale.unwrap() - 0.9).abs() < 1e-9);
        let want = 30.0 + 30.0 * 2.0 / 3.0 + 25.0 * 0.75 + 15.0 * 0.9;
        assert!((a.total - want).abs() < 1e-9);
    }

    #[test]
    fn a_missing_part_leaves_the_rest_in_proportion() {
        let r = rv(json!({"needle": 20, "score": {"needle_hit": "0"},
            "factors": [{"share": 1, "hit": "1"}]}));
        let a = window(Some(&r), &[]).unwrap();
        assert_eq!((a.path, a.scale), (None, None));
        assert!((a.total - 100.0 * 25.0 / 55.0).abs() < 1e-9);
    }

    #[test]
    fn the_discussion_needle_and_hit_count_when_there_was_one() {
        let r = rv(json!({"needle": 30, "after": -10, "facts": {"needle": -10},
            "score": {"needle_hit": "0", "after_hit": "1"}}));
        let a = window(Some(&r), &[]).unwrap();
        assert_eq!(a.side, Some(1.0));
        assert_eq!(a.scale, Some(1.0));
    }

    #[test]
    fn the_path_verdict_stands_in_for_unscored_lines() {
        assert_eq!(plan_path(&plan(&[], "частично по плану")), Some(0.5));
        assert_eq!(plan_path(&plan(&[None], "не по плану")), Some(0.0));
        assert_eq!(plan_path(&plan(&[], "")), None);
        // A window with only a trajectory review is still a window.
        let a = window(None, &[plan(&[Some(true)], "")]).unwrap();
        assert_eq!(a.total, 100.0);
    }

    #[test]
    fn nothing_scored_is_no_window_and_no_day() {
        let r = rv(json!({"needle": 5, "facts": {"chg_adr": 0.1}}));
        assert_eq!(window(Some(&r), &[]), None);
        assert_eq!(window(Some(&rv(json!({"missing": "no data"}))), &[]), None);
        let d = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        assert_eq!(day(d, None, None), None);
    }

    #[test]
    fn the_fact_needle_is_clamped_to_the_dial() {
        let r = rv(json!({"facts": {"chg_adr": -1.7}}));
        assert_eq!(fact_needle(&r), Some(-100.0));
    }

    #[test]
    fn the_trailing_mean_takes_what_there_is() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let pts: Vec<_> = [40.0, 60.0, 80.0]
            .iter()
            .enumerate()
            .map(|(i, t)| AccuracyPoint {
                date: d + chrono::Days::new(i as u64),
                eu: None,
                us: None,
                total: *t,
            })
            .collect();
        assert_eq!(trailing_mean(&pts, 0, 5), 40.0);
        assert_eq!(trailing_mean(&pts, 2, 2), 70.0);
    }
}
