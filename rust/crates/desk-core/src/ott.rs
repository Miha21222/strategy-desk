//! «Траектория ОТТ»: the daily-trading-plan skill's plan of a window, one file
//! per instrument (`state/ott_<D>_<SYM>.json`). The file is the skill's board
//! document (§6 of the skill) plus `image_path`, the vault-relative PNG of the
//! chart with the path from POI (H1, refined on M15 since skill 1.19-sd14).
//! The desk only shows it: every word and number here was written by the
//! skill; nothing is computed about the market.
//!
//! Parsing is lenient like the rest of `normalize`: an unknown field is
//! ignored, a missing one is empty, a file that is not an object is «no plan».

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::vault::{MacroShot, Region, Shots};

/// The instruments of a window, in the order the skill plans them (§1).
pub fn symbols(region: Region) -> [&'static str; 2] {
    match region {
        Region::Eu => ["FDAX", "FESX"],
        Region::Us => ["ES", "NQ"],
    }
}

/// `ott_<D>_<SYM>.json` (inside `indices-kb/state/`).
pub fn ott_file(date: NaiveDate, sym: &str) -> String {
    format!("ott_{}_{sym}.json", date.format("%Y-%m-%d"))
}

/// The window's trade scenario (`ib.trade`, §3c).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttTrade {
    pub setup: String,
    pub entry: String,
    pub stop: String,
    pub target: String,
    pub rr_exp: Option<f64>,
    pub killers: Vec<String>,
}

/// The move of the window from IB (`ib`, §3c).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttIb {
    /// LONG | SHORT | NEUTRAL, as the skill wrote it.
    pub side: String,
    /// IB1 | IB2 | IB.
    pub reach: String,
    pub window: String,
    pub in_adr: Option<bool>,
    pub poi: String,
    pub why: String,
    pub trade: Option<OttTrade>,
}

/// What the skill wrote into «IB Setups Checklist [GT]» (`indicator`, §3d).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttIndicator {
    /// Лонг | Шорт | Нет.
    pub set: String,
    pub day: String,
    /// skill | human.
    pub by: String,
    pub confidence: String,
    pub confidence_why: String,
    /// Why this BIAS: always with «Нет», and when it differs from the desk's
    /// scale (owner's decision of 10.12.2026). Empty in older plans.
    pub why: String,
    pub ban: String,
    /// ok | pending | fail.
    pub alerts: String,
}

/// One cause of the window's outcome (`review.window.causes`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttCause {
    pub kind: String,
    pub text: String,
}

/// How the window ended (`review.window`, §9 п. 4b), written the next morning.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttOutcome {
    /// win | be | loss | missed | skip_ok.
    pub outcome: String,
    pub setup: String,
    pub status: String,
    pub r: Option<f64>,
    pub potential_r: Option<f64>,
    pub dead_rule: String,
    pub causes: Vec<OttCause>,
    pub lesson: String,
}

/// One line of the plan table (`theses`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttThesis {
    pub thesis: String,
    pub plan: String,
    pub why: String,
}

/// One line of the evening's «план − факт» table (`review.theses`, §9 п. 9).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttReviewThesis {
    pub thesis: String,
    pub plan: String,
    pub fact: String,
    pub delta: String,
    /// Whether the line of the plan held; `None` when the skill did not say.
    pub ok: Option<bool>,
    /// Why they parted: the technical and the macro cause.
    pub tech: String,
    pub macro_why: String,
    /// What changes in the next plan.
    pub action: String,
}

/// The skill's review of its own plan (`review`, §9): plan against fact.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttReview {
    pub summary: String,
    pub theses: Vec<OttReviewThesis>,
    pub lessons: Vec<String>,
    /// Vault-relative PNG: the plan with the fact drawn over it (purple dashes since 13.12.2026).
    pub image: Option<String>,
}

impl OttReview {
    /// Lines of the plan the skill scored, and how many of them held.
    pub fn held(&self) -> (usize, usize) {
        let scored = self.theses.iter().filter(|t| t.ok.is_some()).count();
        let ok = self.theses.iter().filter(|t| t.ok == Some(true)).count();
        (ok, scored)
    }
}

/// One instrument's plan of the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OttPlan {
    /// The file's instrument key: FDAX | FESX | ES | NQ.
    pub key: String,
    /// As TradingView names it: «ES1!».
    pub symbol: String,
    pub run_at: String,
    /// `status: "skipped"`: no plan, `reason` says why.
    pub skipped: bool,
    pub reason: String,
    pub next: String,
    pub bias: String,
    pub summary: String,
    /// The text block of the chart, lines as the skill wrote them.
    pub text: String,
    /// Vault-relative PNG of the plan (M15 since skill 1.19-sd14, H1 before).
    pub image: Option<String>,
    pub ib: Option<OttIb>,
    pub theses: Vec<OttThesis>,
    pub indicator: Option<OttIndicator>,
    pub outcome: Option<OttOutcome>,
    /// The path verdict of the review (`review.verdict`): по плану / частично / не по плану.
    pub path_verdict: String,
    /// The evening's plan-against-fact table, when the skill has reviewed the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<OttReview>,
    /// A test run (`test: true`): shown, marked as a test.
    pub test: bool,
}

impl OttPlan {
    /// The POI lines of the plan table, in order: the trajectory in words.
    pub fn poi(&self) -> impl Iterator<Item = &OttThesis> {
        self.theses.iter().filter(|t| t.thesis.starts_with("POI"))
    }

    /// A plan table line by its name («Сделка в окне», «Отмена», …).
    pub fn thesis(&self, name: &str) -> Option<&OttThesis> {
        self.theses
            .iter()
            .find(|t| t.thesis.trim().to_lowercase() == name.trim().to_lowercase())
    }
}

/// The plans of a window and their pictures as a screenshot list (for the
/// magnifier, which already knows `Shots`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ott {
    pub plans: Vec<OttPlan>,
    pub shots: Option<Shots>,
}

impl Ott {
    pub fn is_empty(&self) -> bool {
        self.plans.is_empty()
    }

    /// Index of `key`'s picture in `shots`.
    pub fn shot_index(&self, key: &str) -> Option<usize> {
        self.shots
            .as_ref()?
            .shots
            .iter()
            .position(|s| s.name == key)
    }
}

fn s(m: &Map<String, Value>, k: &str) -> String {
    match m.get(k) {
        Some(Value::String(v)) => v.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn f(m: &Map<String, Value>, k: &str) -> Option<f64> {
    match m.get(k)? {
        Value::Number(n) => n.as_f64(),
        Value::String(v) => v.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn obj<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a Map<String, Value>> {
    m.get(k).and_then(Value::as_object)
}

fn strings(m: &Map<String, Value>, k: &str) -> Vec<String> {
    m.get(k)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

fn trade(m: &Map<String, Value>) -> OttTrade {
    OttTrade {
        setup: s(m, "setup"),
        entry: s(m, "entry"),
        stop: s(m, "stop"),
        target: s(m, "target"),
        rr_exp: f(m, "rr_exp"),
        killers: strings(m, "killers"),
    }
}

fn ib(m: &Map<String, Value>) -> OttIb {
    OttIb {
        side: s(m, "side").to_uppercase(),
        reach: s(m, "reach"),
        window: s(m, "window"),
        in_adr: m.get("in_adr").and_then(Value::as_bool),
        poi: s(m, "poi"),
        why: s(m, "why"),
        trade: obj(m, "trade").map(trade),
    }
}

fn indicator(m: &Map<String, Value>) -> OttIndicator {
    OttIndicator {
        set: s(m, "set"),
        day: s(m, "day"),
        by: s(m, "by"),
        confidence: s(m, "confidence"),
        confidence_why: s(m, "confidence_why"),
        why: s(m, "why"),
        ban: s(m, "ban"),
        alerts: s(m, "alerts"),
    }
}

fn outcome(m: &Map<String, Value>) -> Option<OttOutcome> {
    let o = OttOutcome {
        outcome: s(m, "outcome"),
        setup: s(m, "setup"),
        status: s(m, "status"),
        r: f(m, "r"),
        potential_r: f(m, "potential_r"),
        dead_rule: s(m, "dead_rule"),
        causes: m
            .get("causes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .map(|c| OttCause {
                kind: s(c, "kind"),
                text: s(c, "text"),
            })
            .filter(|c| !c.text.is_empty())
            .collect(),
        lesson: s(m, "lesson"),
    };
    (!o.outcome.is_empty()).then_some(o)
}

/// The vault-relative image of a plan: `image_path` with `/` (a board asset
/// id in `image` is not a file and is ignored).
fn image(m: &Map<String, Value>) -> Option<String> {
    let p = s(m, "image_path").replace('\\', "/");
    crate::names::is_shot_path(&p).then_some(p)
}

/// `review.image_path`, else the place §9 п. 4 puts the picture of the fact.
fn review_image(m: &Map<String, Value>, ds: &str, key: &str) -> Option<String> {
    image(m).or_else(|| {
        let p = format!("indices-kb/shots/{ds}/ott/{key}_H1_review.png");
        crate::names::is_shot_path(&p).then_some(p)
    })
}

fn review(m: &Map<String, Value>, ds: &str, key: &str) -> Option<OttReview> {
    let r = OttReview {
        summary: s(m, "summary"),
        theses: m
            .get("theses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .map(|t| OttReviewThesis {
                thesis: s(t, "thesis"),
                plan: s(t, "plan"),
                fact: s(t, "fact"),
                delta: s(t, "delta"),
                ok: t.get("ok").and_then(Value::as_bool),
                tech: s(t, "tech"),
                macro_why: s(t, "macro"),
                action: s(t, "action"),
            })
            .filter(|t| !t.thesis.is_empty())
            .collect(),
        lessons: strings(m, "lessons"),
        image: review_image(m, ds, key),
    };
    (!r.summary.is_empty() || !r.theses.is_empty()).then_some(r)
}

/// The name of an instrument's picture of the fact in [`Ott::shots`].
pub fn review_shot_name(key: &str) -> String {
    format!("{key}:review")
}

/// One `ott_<D>_<key>.json`. `None` when it is not an object or is another day's.
pub fn normalize_plan(raw: &Value, ds: &str, key: &str) -> Option<OttPlan> {
    let m = raw.as_object()?;
    let date = s(m, "date");
    if !date.is_empty() && date != ds {
        return None;
    }
    let review = obj(m, "review");
    Some(OttPlan {
        key: key.to_owned(),
        symbol: {
            let v = s(m, "symbol");
            if v.is_empty() {
                format!("{key}1!")
            } else {
                v
            }
        },
        run_at: s(m, "run_at"),
        skipped: s(m, "status") == "skipped",
        reason: s(m, "reason"),
        next: s(m, "next"),
        bias: s(m, "bias"),
        summary: s(m, "summary"),
        text: s(m, "text"),
        image: image(m),
        ib: obj(m, "ib").map(ib),
        theses: m
            .get("theses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .map(|t| OttThesis {
                thesis: s(t, "thesis"),
                plan: s(t, "plan"),
                why: s(t, "why"),
            })
            .filter(|t| !t.thesis.is_empty())
            .collect(),
        indicator: obj(m, "indicator").map(indicator),
        outcome: review.and_then(|r| obj(r, "window")).and_then(outcome),
        path_verdict: review.map(|r| s(r, "verdict")).unwrap_or_default(),
        review: review.and_then(|r| self::review(r, ds, key)),
        test: m.get("test").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The timeframe of a plan picture, from its file name: the skill shoots the
/// plan on M15 since 1.19-sd14 (`ES_M15_plan.png`), on H1 before that.
fn shot_tf(path: &str) -> &'static str {
    let file = path.rsplit('/').next().unwrap_or(path);
    if file.contains("_M15_") {
        "M15"
    } else {
        "H1"
    }
}

/// The window's plans (in the skill's order) and their pictures.
pub fn build(plans: Vec<OttPlan>, ds: &str, region: Region) -> Ott {
    let shot = |name: String, title: String, path: &String| MacroShot {
        name,
        tf: shot_tf(path).into(),
        title,
        path: path.clone(),
        verify_ok: None,
        legend: Vec::new(),
    };
    // Plans first, in the skill's order; the pictures of the fact after them.
    let list: Vec<MacroShot> = plans
        .iter()
        .filter_map(|p| {
            let path = p.image.as_ref()?;
            Some(shot(p.key.clone(), format!("{} · план", p.symbol), path))
        })
        .chain(plans.iter().filter_map(|p| {
            let path = p.review.as_ref()?.image.as_ref()?;
            Some(shot(
                review_shot_name(&p.key),
                format!("{} · план и факт", p.symbol),
                path,
            ))
        }))
        .collect();
    let shots = (!list.is_empty()).then(|| Shots {
        date: ds.to_owned(),
        region,
        asof: plans
            .iter()
            .map(|p| p.run_at.as_str())
            .max()
            .unwrap_or("")
            .to_owned(),
        ok: true,
        error: None,
        shots: list,
    });
    Ott { plans, shots }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn es() -> Value {
        json!({
            "date": "2026-12-08", "symbol": "ES1!", "run_at": "2026-12-08T15:04:00+02:00",
            "bias": "Bearish", "image": "fd2f929b649609d1dfc080d679f0eea6",
            "image_path": "indices-kb/shots/2026-12-08/ott/ES_H1_plan.png",
            "summary": "IB short → IB1", "text": "IB · SHORT до IB1\nPOI-1 7273",
            "ib": {"side": "short", "reach": "IB1", "window": "16:30–18:30", "in_adr": false,
                   "poi": "POI-3", "why": "IB1 за остатком ADR", "trade": null},
            "theses": [
                {"thesis": "Сделка в окне", "plan": "нет", "why": "ночь прошла ADR"},
                {"thesis": "POI-1 (ETH H)", "plan": "7273.25 · 17:00", "why": "снятие ETH H"},
                {"thesis": "Отмена", "plan": "выше 7293", "why": "FVG-"},
                {"plan": "без имени"}
            ],
            "indicator": {"set": "Нет", "day": "Вт", "by": "skill", "alerts": "fail",
                          "why": "ночь прошла ADR"},
            "review": {"verdict": "по плану", "window": {"outcome": "skip_ok", "r": null,
                       "potential_r": "0,8", "causes": [{"kind": "макро", "text": "ФРС"}, {"kind": "x"}]}},
            "unknown": 1
        })
    }

    #[test]
    fn a_board_document_reads() {
        let p = normalize_plan(&es(), "2026-12-08", "ES").unwrap();
        assert_eq!(p.symbol, "ES1!");
        assert_eq!(
            p.image.as_deref(),
            Some("indices-kb/shots/2026-12-08/ott/ES_H1_plan.png")
        );
        let ib = p.ib.as_ref().unwrap();
        assert_eq!(
            (ib.side.as_str(), ib.in_adr, ib.trade.is_none()),
            ("SHORT", Some(false), true)
        );
        assert_eq!(p.theses.len(), 3, "a line without a name is dropped");
        assert_eq!(p.poi().count(), 1);
        assert_eq!(p.thesis("отмена").unwrap().plan, "выше 7293");
        let ind = p.indicator.as_ref().unwrap();
        assert_eq!(
            (ind.alerts.as_str(), ind.why.as_str()),
            ("fail", "ночь прошла ADR")
        );
        let o = p.outcome.as_ref().unwrap();
        assert_eq!(
            (o.outcome.as_str(), o.r, o.potential_r),
            ("skip_ok", None, Some(0.8))
        );
        assert_eq!(o.causes.len(), 1);
        assert_eq!(p.path_verdict, "по плану");
        assert!(!p.skipped && !p.test);
    }

    #[test]
    fn another_day_or_not_an_object_is_no_plan() {
        assert!(normalize_plan(&es(), "2026-12-09", "ES").is_none());
        assert!(normalize_plan(&json!([1]), "2026-12-08", "ES").is_none());
        let p = normalize_plan(&json!({}), "2026-12-08", "NQ").unwrap();
        assert_eq!(p.symbol, "NQ1!");
    }

    #[test]
    fn a_path_outside_the_shots_or_absolute_is_no_picture() {
        for bad in ["C:/x.png", "../x.png", "indices-kb/state/x.json", ""] {
            let p = normalize_plan(&json!({"image_path": bad}), "2026-12-08", "ES").unwrap();
            assert_eq!(p.image, None, "{bad}");
        }
    }

    #[test]
    fn skipped_plan() {
        let p = normalize_plan(
            &json!({"status": "skipped", "reason": "праздник", "summary": "План пропущен"}),
            "2026-12-08",
            "FDAX",
        )
        .unwrap();
        assert!(p.skipped);
        assert_eq!(p.reason, "праздник");
    }

    #[test]
    fn pictures_follow_the_plans() {
        let a = normalize_plan(&es(), "2026-12-08", "ES").unwrap();
        let b = normalize_plan(&json!({"symbol": "NQ1!"}), "2026-12-08", "NQ").unwrap();
        let o = build(vec![a, b], "2026-12-08", Region::Us);
        let sh = o.shots.as_ref().unwrap();
        assert_eq!(sh.shots.len(), 1);
        assert_eq!(o.shot_index("ES"), Some(0));
        assert_eq!(o.shot_index("NQ"), None);
        assert!(build(Vec::new(), "2026-12-08", Region::Us).shots.is_none());
        assert_eq!(sh.shots[0].tf, "H1");
    }

    #[test]
    fn the_picture_names_its_timeframe() {
        let plan = json!({
            "symbol": "ES1!",
            "image_path": "indices-kb/shots/2026-12-17/ott/ES_M15_plan.png",
        });
        let p = normalize_plan(&plan, "2026-12-17", "ES").unwrap();
        let o = build(vec![p], "2026-12-17", Region::Us);
        assert_eq!(o.shots.unwrap().shots[0].tf, "M15");
        assert_eq!(shot_tf("indices-kb/shots/M15_x/ott/ES_H1_plan.png"), "H1");
    }
}
