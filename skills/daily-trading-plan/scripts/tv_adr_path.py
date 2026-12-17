"""Hypothesis path coloured by ADR budget (skill daily-trading-plan, §4a).

The path geometry is NOT changed - it is only cut into pieces and each piece is coloured:
  green  - the move stays inside 100% ADR of the session (or inside the range already made)
  orange - the move stretches the session range beyond ADR, up to the peak session range
           of the last N sessions (budget = peak - ADR)
  red    - the move stretches the range beyond that peak (low probability)
Line style: dotted (lineStyle 1), width 2, arrow on the last piece.

usage (run with the tradingview-mcp venv python; --sym FDAX | FESX | ES | NQ is required: the scripts work only in
the agent's own tabs and find the chart by instrument; that chart must be on H1 or lower; the plan is drawn on M15 since 17.12.2026):
  tv_adr_path.py stats [--out stats.json]     -> ADR from the indicator table, session ranges, peak, the session of today (chart on M30)
  tv_adr_path.py plan  points.json [opts]     -> dry run: prints the coloured pieces and a per-section report
  tv_adr_path.py draw  points.json [opts]     -> same + creates the shapes, prints their ids
opts: --stats stats.json    ADR and peak from the file saved by `stats` on M30 (on H1 the indicator inflates ADR)
      --adr N --peak N      override the numbers (default: the stats file, else indicator table / chart bars)
      --hi P --lo P         session high/low already made before the path starts (default: from chart bars)
      --no-realized         ignore the session range already made (pure hypothesis from the first point)
points.json: [{"time": unix_utc, "price": float}, ...]  - the same points the single red path used to get
"""
import sys, json, re, datetime
from zoneinfo import ZoneInfo
import os
sys.path.insert(0, next((p for p in (os.environ.get("TVMCP_SRC", ""), os.path.expanduser(r"~\AppData\Local\tradingview-mcp\src"), os.path.expanduser(r"~\Projects\tradingview-mcp\src")) if p and os.path.isdir(p)), ""))  # tvmcp sources: TVMCP_SRC, then the usual install folders
sys.path.insert(0, __file__.replace("\\", "/").rsplit("/", 1)[0])
import tv_tab

CDP = "http://127.0.0.1:9223"


_CHART = None


def use_chart(expr):
    """Remember the JS expression of the chart the script works with (it comes from tv_tab.open_chart)."""
    global _CHART
    _CHART = expr


def chart_expr(argv=None):
    """JS expression of the chart: the chart of the instrument inside the agent's own tab, never 'the active chart'."""
    if _CHART is None:
        raise SystemExit("no chart selected: open it with tv_tab.open_chart(<instrument>) first")
    return _CHART


GREEN, ORANGE, RED = "rgba(0, 140, 60, 1)", "rgba(255, 152, 0, 1)", "rgba(242, 54, 69, 1)"
NAMES = {GREEN: "green", ORANGE: "orange", RED: "red"}
# session of the ADR indicator ("ETH / RTH Sessions by Asset [GT]") per symbol root
SESSIONS = [
    (("FDAX", "FDXM", "FDXS", "FESX", "DAX", "GER"), ("Europe/Berlin", (9, 0), (17, 30), "XETRA")),
    (("ES", "MES", "NQ", "MNQ", "YM", "MYM", "RTY", "SPX", "US500"), ("America/New_York", (9, 30), (16, 0), "RTH")),
]

READ_JS = """
(() => {
  const ch = __CHART__;
  const out = {symbol: ch.symbol(), resolution: ch.resolution(), cells: [], bars: []};
  const studies = ch.getAllStudies();
  const walk = (v, d, acc) => {
    if (!v || d > 4) return;
    if (v._primitivesDataById instanceof Map) { for (const x of v._primitivesDataById.values()) acc.push(x); }
    else if (v instanceof Map) { for (const x of v.values()) walk(x, d + 1, acc); }
  };
  for (const s of studies) {
    if (!/Sessions by Asset/i.test(s.name || '')) continue;
    try {
      const pc = ch.getStudyById(s.id)._study.graphics()._primitivesCollection;
      const acc = []; if (pc.dwgtablecells) walk(pc.dwgtablecells, 0, acc);
      out.cells = acc.map(c => String(c.t == null ? '' : c.t));
    } catch (e) { out.cells_err = String(e).slice(0, 200); }
  }
  try {
    const bars = ch.getStudyById(studies[0].id)._study.series().bars();
    for (let i = bars.firstIndex(); i <= bars.lastIndex(); i++) {
      const v = bars.valueAt(i); if (v) out.bars.push([v[0], v[2], v[3]]);
    }
  } catch (e) { out.bars_err = String(e).slice(0, 200); }
  return JSON.stringify(out);
})()
"""

CREATE_JS = """
(new Promise(async (resolve) => {
  const specs = __SPECS__;
  const ch = __CHART__;
  const out = [];
  for (const p of specs) {
    const before = new Set(ch.getAllShapes().map(s => s.id));
    try { ch.createMultipointShape(p.points, {shape: 'path', lock: false, disableSelection: false, overrides: p.overrides}); }
    catch (e) { out.push({error: String(e)}); continue; }
    let created = [];
    for (let i = 0; i < 20; i++) {
      created = ch.getAllShapes().filter(s => !before.has(s.id));
      if (created.length) break;
      await new Promise(r => setTimeout(r, 100));
    }
    out.push({color: p.color, ids: created.map(s => s.id)});
  }
  resolve(JSON.stringify(out));
}))
"""


def session_def(symbol):
    root = symbol.split(":")[-1].upper()
    for roots, sdef in SESSIONS:
        if any(root.startswith(r) for r in roots):
            return sdef
    raise SystemExit(f"no session definition for {symbol}; add it to SESSIONS")


def read_chart(page):
    raw = json.loads(page.eval(READ_JS.replace("__CHART__", chart_expr())))
    res = raw["resolution"]
    tf = {"1D": 86400}.get(res) or (int(res) * 60 if res.isdigit() else None)
    if not tf or tf > 3600:
        raise SystemExit(f"chart resolution is {res}; switch to H1 (60) or lower before running")
    return raw, tf


def indicator_adr(cells):
    """'Средний ход' value and N from the header 'ADR 5 · XETRA' of the sessions indicator table."""
    adr, n = None, 5
    for i, c in enumerate(cells):
        m = re.match(r"\s*ADR\s+(\d+)", c)
        if m:
            n = int(m.group(1))
        if "Средний ход" in c and i + 1 < len(cells):
            m = re.match(r"\s*([\d.,\s]+?)\s*·", cells[i + 1] + " ·")
            if m:
                adr = float(m.group(1).replace(" ", "").replace("\u00a0", "").replace(",", "."))
    return adr, n


def session_stats(raw, tf):
    """Per-session high/low from chart bars. A bar belongs to the session if it OPENS inside it (Pine session rule)."""
    tzname, (sh, sm), (eh, em), label = session_def(raw["symbol"])
    tz = ZoneInfo(tzname)
    days = {}
    for t, hi, lo in raw["bars"]:
        d = datetime.datetime.fromtimestamp(t, tz)
        mins = d.hour * 60 + d.minute
        if sh * 60 + sm <= mins < eh * 60 + em:
            k = d.date()
            a = days.setdefault(k, [hi, lo, t, t + tf])
            a[0], a[1], a[3] = max(a[0], hi), min(a[1], lo), t + tf
    now = datetime.datetime.now(tz)
    today = now.date()
    def bounds(day):
        o = datetime.datetime(day.year, day.month, day.day, sh, sm, tzinfo=tz)
        c = datetime.datetime(day.year, day.month, day.day, eh, em, tzinfo=tz)
        return int(o.timestamp()), int(c.timestamp())
    done = sorted(k for k in days if k < today)
    return {"label": label, "tz": tzname, "days": days, "done": done, "today": today,
            "today_bounds": bounds(today), "bounds": bounds}


def stats(page):
    raw, tf = read_chart(page)
    adr_ind, n = indicator_adr(raw.get("cells", []))
    ss = session_stats(raw, tf)
    last = ss["done"][-n:]
    ranges = [(str(k), round(ss["days"][k][0] - ss["days"][k][1], 2)) for k in last]
    vals = [r for _, r in ranges]
    adr_calc = round(sum(vals) / len(vals), 2) if vals else None
    peak = max(vals) if vals else None
    adr = adr_ind if adr_ind else adr_calc
    t0, t1 = ss["today_bounds"]
    td = ss["days"].get(ss["today"])
    out = {
        "symbol": raw["symbol"], "resolution": raw["resolution"], "session": ss["label"], "n": n,
        "adr": adr, "adr_indicator": adr_ind, "adr_calc": adr_calc,
        "session_ranges": ranges, "peak": peak,
        "extra": round(peak - adr, 2) if (peak is not None and adr) else None,
        "today_session_open": t0, "today_session_close": t1,
        "today_hi": td[0] if td else None, "today_lo": td[1] if td else None,
        "today_range": round(td[0] - td[1], 2) if td else None,
    }
    if peak is not None and adr and peak < adr:
        out["note"] = "peak of the last sessions is below the indicator ADR; orange budget is 0"
        out["peak"], out["extra"] = adr, 0.0
    if len(vals) < n:
        out["warning_history"] = f"only {len(vals)} finished sessions loaded on the chart, need {n}"
    if adr_ind and adr_calc and abs(adr_ind - adr_calc) / adr_ind > 0.02:
        out["warning_mismatch"] = ("own average of the session ranges differs from the indicator by more than 2% - "
                                   "the session hours in SESSIONS may not match the indicator; tell Michael, "
                                   "the indicator value is used for ADR, the peak may be slightly off")
    return out, ss, raw


def colour_path(points, adr, peak, t_open, hi0=None, lo0=None, tf=None, eps=1e-6):
    """Cut the polyline into coloured pieces. tf = chart bar length in seconds (colour boundaries are snapped
    to bars); None = exact boundaries. Returns (shape specs, per-section report with the exact threshold prices)."""
    pts = [(float(p["time"]), float(p["price"])) for p in points]
    # 1) time split at the session open: the session range starts there from zero
    expanded = [pts[0]]
    for (ta, pa), (tb, pb) in zip(pts, pts[1:]):
        if ta < t_open < tb:
            expanded.append((float(t_open), pa + (pb - pa) * (t_open - ta) / (tb - ta)))
        expanded.append((tb, pb))
    sec_of = []  # index of the original section for each expanded leg
    j = 0
    for k in range(len(expanded) - 1):
        while j < len(pts) - 2 and expanded[k][0] >= pts[j + 1][0]:
            j += 1
        sec_of.append(j)

    hi = lo = expanded[0][1]
    in_session = expanded[0][0] >= t_open
    if in_session and hi0 is not None and lo0 is not None:
        hi, lo = max(hi, hi0), min(lo, lo0)
    pieces, report = [], {}

    def cls(price):
        if lo - eps <= price <= hi + eps:
            return GREEN
        r = max(hi, price) - min(lo, price)
        return GREEN if r <= adr + eps else (ORANGE if r <= peak + eps else RED)

    for k, ((ta, pa), (tb, pb)) in enumerate(zip(expanded, expanded[1:])):
        if not in_session and ta >= t_open:      # session opens here: new range from this price
            in_session, hi, lo = True, pa, pa
        up = pb >= pa
        cuts = [hi, lo + adr, lo + peak] if up else [lo, hi - adr, hi - peak]
        cuts = sorted({c for c in cuts if min(pa, pb) + eps < c < max(pa, pb) - eps}, reverse=not up)
        stops = [pa] + cuts + [pb]
        for a, b in zip(stops, stops[1:]):
            col = cls((a + b) / 2 if abs(b - a) > eps else b)
            f = lambda p: ta + (tb - ta) * ((p - pa) / (pb - pa) if abs(pb - pa) > eps else 1.0)
            pieces.append({"color": col, "a": (f(a), a), "b": (f(b), b), "k": k})
            rep = report.setdefault(sec_of[k], {"from": pts[sec_of[k]][1], "to": pts[sec_of[k] + 1][1], "colors": []})
            if not rep["colors"] or rep["colors"][-1][0] != NAMES[col]:
                rep["colors"].append([NAMES[col], round(a, 2), round(b, 2)])
            else:
                rep["colors"][-1][2] = round(b, 2)
        hi, lo = max(hi, pb), min(lo, pb)
        rep = report[sec_of[k]]
        rep["range_after"] = round(hi - lo, 2)
        rep["range_pct_adr"] = round((hi - lo) / adr * 100)
    for i, rep in report.items():
        rep["move"] = round(rep["to"] - rep["from"], 2)
        rep["move_pct_adr"] = round(abs(rep["move"]) / adr * 100)

    # 2) per original section: merge same-colour neighbours, then snap the colour boundaries to the bar grid.
    #    TradingView snaps drawing points to bars, so a boundary between two bars would bend the line; a snapped
    #    boundary stays ON the original straight section (price recomputed), only the colour change moves <= tf/2.
    by_sec = {}
    for pc in pieces:
        by_sec.setdefault(sec_of[pc["k"]], []).append(pc)
    lines = []
    for i in sorted(by_sec):
        (ta, pa), (tb, pb) = pts[i], pts[i + 1]
        runs = []
        for pc in by_sec[i]:
            if runs and runs[-1][0] == pc["color"]:
                runs[-1][2] = pc["b"][0]
            else:
                runs.append([pc["color"], pc["a"][0], pc["b"][0]])
        if tf and len(runs) > 1:
            if round((tb - ta) / tf) < 2:        # no bar inside the section: it takes the colour of where it ends
                runs = [[runs[-1][0], ta, tb]]
            else:
                snapped, prev = [], ta
                for col, _, t2 in runs:
                    e = tb if t2 >= tb - eps else min(max(ta + round((t2 - ta) / tf) * tf, ta + tf), tb - tf)
                    e = max(e, prev)
                    if e > prev:
                        snapped.append([col, prev, e])
                    prev = e
                runs = snapped
        price = lambda t: pb if tb == ta else pa + (pb - pa) * (t - ta) / (tb - ta)
        for col, t1, t2 in runs:
            a, b = (t1, price(t1)), (t2, price(t2))
            if lines and lines[-1]["color"] == col:
                if lines[-1]["sec"] == i:        # same straight section: extend, no extra collinear vertex
                    lines[-1]["points"][-1] = b
                else:
                    lines[-1]["points"].append(b)
            else:
                lines.append({"color": col, "points": [a, b]})
            lines[-1]["sec"] = i
    specs = []
    for i, ln in enumerate(lines):
        specs.append({
            "color": NAMES[ln["color"]],
            "points": [{"time": int(round(t)), "price": round(p, 2)} for t, p in ln["points"]],
            "overrides": {"lineColor": ln["color"], "lineWidth": 2, "lineStyle": 1,
                          "leftEnd": 0, "rightEnd": 1 if i == len(lines) - 1 else 0},
        })
    return specs, [dict(section=i + 1, **report[i]) for i in sorted(report)]


def main():
    args = sys.argv[1:]
    if not args or args[0] not in ("stats", "plan", "draw"):
        raise SystemExit(__doc__)
    cmd = args[0]
    opt = {}
    rest = []
    it = iter(args[1:])
    for a in it:
        if a in ("--adr", "--peak", "--hi", "--lo"):
            opt[a[2:]] = float(next(it))
        elif a == "--no-realized":
            opt["no_realized"] = True
        elif a == "--sym":                        # the instrument: picks the agent tab and the chart in it
            opt["sym"] = next(it)
        elif a in ("--stats", "--out"):           # --out f: save the stats; --stats f: ADR and peak from a saved stats file
            opt[a[2:]] = next(it)
        else:
            rest.append(a)
    with tv_tab.open_chart(tv_tab.sym_arg(args)) as (page, ch, info):
        use_chart(ch)
        st, ss, raw = stats(page)
        if cmd == "stats":
            if opt.get("out"):
                json.dump(st, open(opt["out"], "w", encoding="utf-8"), ensure_ascii=False, indent=1)
            print(json.dumps(st, ensure_ascii=False, indent=1)); return
        saved = json.load(open(opt["stats"], encoding="utf-8")) if opt.get("stats") else {}
        points = json.load(open(rest[0], encoding="utf-8"))
        adr = opt.get("adr", saved.get("adr") or st["adr"]); peak = opt.get("peak", saved.get("peak") or st["peak"])
        if not adr or not peak:
            raise SystemExit("ADR / peak unknown: pass --adr and --peak")
        peak = max(peak, adr)
        # the session the path belongs to = the first session open at or after (path start - 1 trading day ...)
        tz = ZoneInfo(ss["tz"])
        first_t, last_t = points[0]["time"], points[-1]["time"]
        day = datetime.datetime.fromtimestamp(last_t, tz).date()
        t_open, t_close = ss["bounds"](day)
        if last_t < t_open:                      # whole path before that day's session: use the previous one
            t_open = t_close = float("inf")
        hi0, lo0 = opt.get("hi"), opt.get("lo")
        if hi0 is None and not opt.get("no_realized") and first_t > t_open:
            made = [(h, l) for t, h, l in raw["bars"] if t_open <= t < first_t]
            if made:
                hi0, lo0 = max(h for h, _ in made), min(l for _, l in made)
        res = raw["resolution"]
        specs, report = colour_path(points, adr, peak, t_open, hi0, lo0, tf=int(res) * 60 if res.isdigit() else None)
        out = {"adr": adr, "peak": peak, "extra": round(peak - adr, 2), "session": st["session"],
               "session_open": t_open, "realized_hi": hi0, "realized_lo": lo0,
               "sections": report, "pieces": [{"color": s["color"], "points": s["points"]} for s in specs]}
        if cmd == "draw":
            out["created"] = json.loads(page.eval(CREATE_JS.replace("__SPECS__", json.dumps(specs)).replace("__CHART__", chart_expr()), await_promise=True))
        print(json.dumps(out, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
