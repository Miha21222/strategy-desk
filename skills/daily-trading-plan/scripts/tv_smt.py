"""SMT facts for a pair of correlated instruments (skill daily-trading-plan, §3a).

Only ALREADY FORMED divergences are reported: the same set of liquidity levels is computed for both
instruments and for each level we say who has swept it and who has not. Live SMT at a POI on M5/M15 is
an entry confirmation and is NOT part of the plan.

usage (tradingview-mcp venv python; chart on M30 of the instrument):
  tv_smt.py levels --out a_levels.json          -> levels of the chart's symbol + sweep status + performance
                                                   (--sym FDAX | FESX | ES | NQ is required: the chart of that instrument in the agent's own tab)
  tv_smt.py compare a_levels.json b_levels.json -> SMT table for the pair, relative strength (no chart needed)

Levels (same definition for both instruments, from the chart's own bars):
  PDH / PDL            previous trading day high / low, swept by today
  PWH / PWL            previous week high / low, swept by the current week
  D-2 H / D-2 L        high / low of the day before yesterday, swept by yesterday (the D1 PO3 comparison)
  Europe (FDAX, FESX): PRE H / PRE L   ETH from the previous session close to the XETRA open (9:00 Berlin), swept by the session
  US (ES, NQ):         ASIA H / ASIA L (18:00-03:00 New York), LONDON H / LONDON L (03:00-09:30),
                       ETH H / ETH L (whole overnight), each swept by what trades after it
Trading day: Europe = calendar day in Berlin; US = starts 18:00 New York of the previous calendar day.
"""
import sys, json, datetime
from zoneinfo import ZoneInfo

HERE = __file__.replace("\\", "/").rsplit("/", 1)[0]
sys.path.insert(0, HERE)
import os
sys.path.insert(0, next((p for p in (os.environ.get("TVMCP_SRC", ""), os.path.expanduser(r"~\AppData\Local\tradingview-mcp\src"), os.path.expanduser(r"~\Projects\tradingview-mcp\src")) if p and os.path.isdir(p)), ""))  # tvmcp sources: TVMCP_SRC, then the usual install folders

READ_JS = """
(async () => {
  const ch = __CHART__;
  const ts = ch.getTimeScale();
  const bars = ch.getStudyById(ch.getAllStudies()[0].id)._study.series().bars();
  const need = __NEED__;
  const ro = ts.rightOffset();
  let tries = 0;
  const first = () => { const v = bars.valueAt(bars.firstIndex()); return v ? v[0] : null; };
  while (first() != null && first() > need && tries < 4) {      // pull older history like a manual scroll back
    const before = first();
    try { ts.scrollToFirstBar(); } catch (e) { break; }
    tries++;
    for (let k = 0; k < 16 && first() === before; k++) await new Promise(r => setTimeout(r, 250));   // wait for the chunk
  }
  if (tries) { try { ts.scrollToRealtime(); ts.setRightOffset(ro); } catch (e) {} }
  const out = {symbol: ch.symbol(), resolution: ch.resolution(), tries: tries, bars: []};
  for (let i = bars.firstIndex(); i <= bars.lastIndex(); i++) {
    const v = bars.valueAt(i); if (v && v[0] >= need - 86400) out.bars.push([v[0], v[1], v[2], v[3], v[4]]);
  }
  return JSON.stringify(out);
})()
"""


def group(symbol):
    from tv_adr_path import session_def
    tzname, (sh, sm), (eh, em), label = session_def(symbol)
    return {"tz": tzname, "open": sh * 60 + sm, "close": eh * 60 + em, "label": label, "us": label == "RTH"}


def compute_levels(symbol, bars, now_ts, tf):
    """bars: [[t, o, h, l, c], ...] ascending, t = bar open (unix UTC). Returns the levels dict."""
    g = group(symbol)
    tz = ZoneInfo(g["tz"])
    six = datetime.timedelta(hours=6)

    def local(t):
        return datetime.datetime.fromtimestamp(t, tz)

    def day_of(dt):                                   # trading day key
        return (dt + six).date() if g["us"] else dt.date()

    rows = [(t, o, h, l, c, local(t)) for t, o, h, l, c in bars]
    days = {}
    for r in rows:
        days.setdefault(day_of(r[5]), []).append(r)
    cur = day_of(local(now_ts))
    done = sorted(d for d in days if d < cur)
    today = days.get(cur, [])
    iso = lambda d: tuple(d.isocalendar()[:2])
    hi = lambda rs: max(r[2] for r in rs)
    lo = lambda rs: min(r[3] for r in rs)

    def swept(level, is_high, after):
        for r in after:
            if (r[2] > level) if is_high else (r[3] < level):
                return True, r[5].isoformat(timespec="minutes")
        return False, None

    levels = []

    def add(name, src, is_high, after, note=None):
        if not src:
            return
        price = hi(src) if is_high else lo(src)
        s, at = swept(price, is_high, after)
        lv = {"name": name, "price": price, "side": "high" if is_high else "low",
              "set_on": src[0][5].date().isoformat(), "swept": s, "swept_at": at, "checked": bool(after)}
        if note:
            lv["note"] = note
        levels.append(lv)

    if done:
        pd = days[done[-1]]
        add("PDH", pd, True, today); add("PDL", pd, False, today)
    if len(done) >= 2:
        pd2 = days[done[-2]]
        add("D-2 H", pd2, True, days[done[-1]]); add("D-2 L", pd2, False, days[done[-1]])
    cur_week = iso(cur)
    prev_weeks = sorted({iso(d) for d in done if iso(d) < cur_week})
    if prev_weeks:
        pw_days = [d for d in done if iso(d) == prev_weeks[-1]]
        pw = [r for d in pw_days for r in days[d]]
        this_week = [r for d in sorted(days) if iso(d) == cur_week for r in days[d]]
        note = None if len(pw_days) >= 4 else f"only {len(pw_days)} day(s) of the previous week loaded - level may be wrong"
        add("PWH", pw, True, this_week, note); add("PWL", pw, False, this_week, note)

    mins = lambda r: r[5].hour * 60 + r[5].minute
    if today:
        if g["us"]:
            # overnight of trading day `cur`: 18:00 (prev calendar day) .. 09:30
            def part(r):
                m = mins(r)
                if r[5].date() < cur or m < 180:
                    return "asia"
                return "london" if m < g["open"] else ("rth" if m < g["close"] else "post")
            asia = [r for r in today if part(r) == "asia"]
            london = [r for r in today if part(r) == "london"]
            rth_on = [r for r in today if part(r) in ("rth", "post")]
            add("ASIA H", asia, True, london + rth_on); add("ASIA L", asia, False, london + rth_on)
            add("LONDON H", london, True, rth_on); add("LONDON L", london, False, rth_on)
            add("ETH H", asia + london, True, rth_on); add("ETH L", asia + london, False, rth_on)
        else:
            # ETH before the session: from the close of the previous session to today's open, as the indicator draws it
            # (17.12.2026: the evening after the XETRA close made PRE L 24799, the calendar day alone gave 25016)
            eve = [r for r in days[done[-1]] if mins(r) >= g["close"]] if done else []
            pre = eve + [r for r in today if mins(r) < g["open"]]
            ses = [r for r in today if mins(r) >= g["open"]]
            add("PRE H", pre, True, ses); add("PRE L", pre, False, ses)

    last = rows[-1][4] if rows else None
    perf = {}
    if done and last:
        pc = days[done[-1]][-1][4]
        perf["prev_close"] = pc
        perf["from_prev_close_pct"] = round((last / pc - 1) * 100, 3)
    week_rows = [r for d in sorted(days) if iso(d) == cur_week for r in days[d]]
    if week_rows and last:
        perf["week_open"] = week_rows[0][1]
        perf["from_week_open_pct"] = round((last / week_rows[0][1] - 1) * 100, 3)
    out = {"symbol": symbol, "session": g["label"], "asof": local(now_ts).isoformat(timespec="minutes"),
           "trading_day": cur.isoformat(), "last": last, "today_high": hi(today) if today else None,
           "today_low": lo(today) if today else None, "levels": levels, "perf": perf,
           "first_bar": rows[0][5].isoformat(timespec="minutes") if rows else None, "bars": len(rows)}
    return out


def compare(a, b):
    """SMT table: one row per level present for both instruments."""
    sa, sb = a["symbol"].split(":")[-1], b["symbol"].split(":")[-1]
    bl = {lv["name"]: lv for lv in b["levels"]}
    rows, smt = [], []
    for la in a["levels"]:
        lb = bl.get(la["name"])
        if not lb:
            continue
        if not (la["checked"] and lb["checked"]):
            verdict = "ещё не проверялся (после уровня не было торгов)"
        elif la["swept"] == lb["swept"]:
            verdict = "оба сняли" if la["swept"] else "оба не сняли"
        else:
            who, other = (sa, sb) if la["swept"] else (sb, sa)
            verdict = f"SMT: {who} снял, {other} нет"
        row = {"level": la["name"], sa: {"price": la["price"], "swept": la["swept"], "at": la["swept_at"]},
               sb: {"price": lb["price"], "swept": lb["swept"], "at": lb["swept_at"]}, "verdict": verdict}
        notes = [n for n in (la.get("note"), lb.get("note")) if n]
        if notes:
            row["note"] = "; ".join(notes)
        rows.append(row)
        if verdict.startswith("SMT"):
            smt.append(f'{la["name"]}: {verdict[5:]}')
    out = {"pair": [sa, sb], "asof": [a["asof"], b["asof"]], "rows": rows, "smt": smt}
    pa, pb = a.get("perf", {}), b.get("perf", {})
    strength = {}
    for key, label in (("from_prev_close_pct", "от закрытия вчера"), ("from_week_open_pct", "от открытия недели")):
        if key in pa and key in pb:
            gap = pa[key] - pb[key]                   # under 0.1 p.p. the difference is noise, not strength
            strength[label] = {sa: pa[key], sb: pb[key],
                               "сильнее": "равны" if abs(gap) < 0.1 else (sa if gap > 0 else sb)}
    out["relative_strength"] = strength
    votes = [v["сильнее"] for v in strength.values() if v["сильнее"] != "равны"]
    if votes and all(v == votes[0] for v in votes):
        strong = votes[0]; weak = sb if strong == sa else sa
        out["priority"] = {"long": strong, "short": weak,
                           "why": "сильнее/слабее по обоим окнам" if len(votes) > 1 else "сильнее/слабее по одному окну"}
    else:
        out["priority"] = {"long": None, "short": None,
                           "why": "окна дают разный ответ или разница меньше 0.1 п.п. - приоритета нет"}
    if a["trading_day"] != b["trading_day"]:
        out["warning"] = "levels were taken for different trading days - retake both"
    return out


def main():
    args = sys.argv[1:]
    if not args or args[0] not in ("levels", "compare"):
        raise SystemExit(__doc__)
    if args[0] == "compare":
        a = json.load(open(args[1], encoding="utf-8")); b = json.load(open(args[2], encoding="utf-8"))
        print(json.dumps(compare(a, b), ensure_ascii=False, indent=1)); return
    import tv_tab
    import time
    now = int(time.time())
    need = now - 16 * 86400                           # enough for the whole previous week on any weekday
    with tv_tab.open_chart(tv_tab.sym_arg(args)) as (page, chart, info):   # the chart of the instrument in the agent's tab
        raw = json.loads(page.eval(READ_JS.replace("__NEED__", str(need)).replace("__CHART__", chart), await_promise=True))
    res = raw["resolution"]
    if not res.isdigit() or int(res) > 60:
        raise SystemExit(f"chart resolution is {res}; switch to M30 before running")
    out = compute_levels(raw["symbol"], raw["bars"], now, int(res) * 60)
    out["history_pulls"] = raw.get("tries", 0)
    if res != "30":
        out["warning"] = "chart is not on M30 - session boundaries at :30 are approximate"
    if "--out" in args:
        json.dump(out, open(args[args.index("--out") + 1], "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(json.dumps(out, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
