"""Post-factum review of a daily plan (skill daily-trading-plan, §9): what price actually did vs the plan.

usage (tradingview-mcp venv python; works in the agent's own tab, on the chart of the plan's instrument, which must be on the
timeframe of the plan: M15 for a plan with "tf": "15", H1 for an older plan without that field):
  tv_review.py fact plan.json --out fact.json [--thr 0.25] [--until UNIX]
        -> the real price path of the planned window as a zigzag (pivots at bar highs/lows, a swing counts
           when it is >= thr x ADR) + plan-vs-fact metrics. Nothing is drawn.
  tv_review.py draw fact.json
        -> draws that path as ONE purple dashed line (the plan is dotted), 2 px, arrow at the end; prints its id.
  tv_review.py shot fact.json out.png [--past N]
        -> the plan-and-fact picture without the mess of candles under the lines (owner, 13.12.2026 19:38): Bar Replay
           rewinds the chart to the start of the plan window (the moment the plan was made), the frame is set so that the
           window fits to the right of the last candle, the pane is shot, then Replay is ALWAYS stopped (also on an
           error). Drawings stay visible in Replay, candles after the plan do not. When Replay is not available the
           shot is taken as before and the output says "replay": "unavailable". Run tv_frame.py restore afterwards.
plan.json (the `plan` field of the board document):
  {"symbol": "EUREX:FDAX1!", "adr": 256, "peak": 423,
   "points": [{"time": unix_utc, "price": 26150, "name": "start"},
              {"time": ..., "price": 26165, "name": "POI-1 (0.5 H1 FVG-)"}, ...]}
Metrics: every POI in order - reached or not (inside a bar, or within 5% ADR = "near"), when, how late/early,
closest approach if missed; direction of the day vs the plan; session range in % of ADR and its zone
(inside ADR / reserve up to the peak / beyond the peak).
`theses_draft` in the output is the numeric half of the review table "plan - fact": one row per thesis
(direction, every POI, session range) with plan, fact, delta and ok. delta "0" = the thesis worked
(price within 5% ADR, time within +-1 hour, no run of more than 25% ADR past the point, same ADR zone).
The agent adds the reasons (technical, macro) and the action to the rows where ok is false.
"""
import sys, json, datetime, math
from zoneinfo import ZoneInfo

HERE = __file__.replace("\\", "/").rsplit("/", 1)[0]
sys.path.insert(0, HERE)
import os
sys.path.insert(0, next((p for p in (os.environ.get("TVMCP_SRC", ""), os.path.expanduser(r"~\AppData\Local\tradingview-mcp\src"), os.path.expanduser(r"~\Projects\tradingview-mcp\src")) if p and os.path.isdir(p)), ""))  # tvmcp sources: TVMCP_SRC, then the usual install folders
# Purple and dashed since 13.12.2026 (owner): blue ran into the blue POI labels; dashes are larger than the plan's
# dots and keep the arrow at the end readable.
FACT = "rgba(156, 39, 176, 1)"

READ_JS = """
(() => {
  const ch = __CHART__;
  const bars = ch.getStudyById(ch.getAllStudies()[0].id)._study.series().bars();
  const out = {symbol: ch.symbol(), resolution: ch.resolution(), bars: []};
  for (let i = bars.firstIndex(); i <= bars.lastIndex(); i++) {
    const v = bars.valueAt(i); if (v && v[0] >= __FROM__) out.bars.push([v[0], v[1], v[2], v[3], v[4]]);
  }
  return JSON.stringify(out);
})()
"""

DRAW_JS = """
(new Promise(async (resolve) => {
  const ch = __CHART__;
  const before = new Set(ch.getAllShapes().map(s => s.id));
  try { ch.createMultipointShape(__POINTS__, {shape: 'path', lock: false, disableSelection: false, overrides: __OVR__}); }
  catch (e) { return resolve(JSON.stringify({error: String(e)})); }
  for (let i = 0; i < 20; i++) {
    const c = ch.getAllShapes().filter(s => !before.has(s.id));
    if (c.length) return resolve(JSON.stringify({ids: c.map(s => s.id)}));
    await new Promise(r => setTimeout(r, 100));
  }
  resolve(JSON.stringify({ids: []}));
}))
"""


REPLAY_JS = """
(new Promise(async (resolve) => {
  const p = __PAYLOAD__; const A = window.TradingViewApi;
  // Replay is loaded lazily: _replayApi is null until replayApi() was awaited once (laptop, 13.12.2026)
  let rp = A && A._replayApi;
  if (!rp && A && typeof A.replayApi === 'function') { try { rp = await A.replayApi(); } catch (e) {} rp = rp || A._replayApi; }
  if (!rp) return resolve(JSON.stringify({no_api: true}));
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const u = (v) => (v && typeof v === 'object' && typeof v.value === 'function') ? v.value() : v;
  const call = (name) => { try { return u(rp[name]()); } catch (e) { return null; } };
  try {
    if (p.action === 'stop') {
      const was = !!call('isReplayStarted');
      if (was) { await rp.stopReplay(); await sleep(600); }
      try { rp.hideReplayToolbar(); } catch (e) {}
      if (p.active != null) { try { A.setActiveChart(p.active); } catch (e) {} }
      return resolve(JSON.stringify({ok: true, stopped: was, started: !!call('isReplayStarted')}));
    }
    let active = null; try { active = A.activeChartIndex(); } catch (e) {}
    try { if (active !== p.chart) A.setActiveChart(p.chart); } catch (e) {}
    await sleep(300);
    if (!call('isReplayAvailable')) return resolve(JSON.stringify({unavailable: 'replay is not available for this symbol or timeframe', active}));
    await rp.selectDate(p.time_ms);
    let started = false, cd = null;
    for (let i = 0; i < 40; i++) { started = !!call('isReplayStarted'); cd = call('currentDate'); if (started && cd != null) break; await sleep(250); }
    if (!started || cd == null) { try { await rp.stopReplay(); } catch (e) {} return resolve(JSON.stringify({unavailable: 'replay did not start', active})); }
    await sleep(1200);
    resolve(JSON.stringify({ok: true, current_date: cd, active}));
  } catch (e) { resolve(JSON.stringify({unavailable: String(e)})); }
}))
"""


def replay_frame(pane_w, bars, prices, hours, pad=0.08, top=0.30, bar_s=3600):
    """Frame of the rewound chart: `bars` [[t, high, low]] are the candles left on screen, `prices` the plan and fact
    prices, `hours` the time from the last candle to the last point of the plan or the fact, bar_s the seconds in one chart bar. The room to the right
    of the last candle also holds the POI labels (8 hours of H1 bars, 3 hours of M15 bars), the room above the candles holds the plan text (`top`)."""
    per_h = 3600 / bar_s
    future = int(math.ceil(hours * per_h)) + (8 if per_h <= 1 else 12)
    bs = max(2.0, pane_w / (len(bars) + future + 2))
    lo = min([b[2] for b in bars] + list(prices)); hi = max([b[1] for b in bars] + list(prices))
    span = (hi - lo) or 1.0
    return {"bs": round(bs, 2), "ro": future, "lo": lo - pad * span, "hi": hi + top * span}


def session_close(symbol, t):
    """Unix time of the indicator session close on the local date of t."""
    from tv_adr_path import session_def
    tzname, _, (eh, em), _ = session_def(symbol)
    tz = ZoneInfo(tzname)
    d = datetime.datetime.fromtimestamp(t, tz)
    return int(datetime.datetime(d.year, d.month, d.day, eh, em, tzinfo=tz).timestamp())


def zigzag(bars, thr):
    """bars [[t,o,h,l,c]] ascending. Vertices: open of the first bar, confirmed swing highs/lows, last close."""
    if not bars:
        return []
    t0, o0 = bars[0][0], bars[0][1]
    pts = [(t0, o0)]
    direction = 0
    hi = (t0, bars[0][2]); lo = (t0, bars[0][3])
    for t, o, h, l, c in bars:
        if direction == 0:
            if h > hi[1]: hi = (t, h)
            if l < lo[1]: lo = (t, l)
            up, dn = hi[1] - pts[-1][1], pts[-1][1] - lo[1]
            if up >= thr or dn >= thr:
                if up >= thr and (dn < thr or hi[0] <= lo[0] and up >= dn or lo[0] > hi[0]):
                    # the high came first (or only the high qualifies): first leg is up
                    direction, ext = 1, hi
                    if dn >= thr and lo[0] > hi[0]:              # and the low after it already reverses the leg
                        pts.append(hi); direction, ext = -1, lo
                else:
                    direction, ext = -1, lo
                    if up >= thr and hi[0] > lo[0]:
                        pts.append(lo); direction, ext = 1, hi
            continue
        if direction == 1:
            bullish = c >= o
            if h > ext[1] and bullish:                           # low first, then a new high: extend only
                ext = (t, h); continue
            if h > ext[1]:
                ext = (t, h)                                     # bearish bar: high first, the low may reverse
            if ext[1] - l >= thr:
                pts.append(ext); direction, ext = -1, (t, l)
        else:
            bearish = c <= o
            if l < ext[1] and bearish:
                ext = (t, l); continue
            if l < ext[1]:
                ext = (t, l)
            if h - ext[1] >= thr:
                pts.append(ext); direction, ext = 1, (t, h)
    last_t, last_c = bars[-1][0], bars[-1][4]
    if direction != 0 and ext != pts[-1]:
        pts.append(ext)
    if last_t > pts[-1][0]:
        pts.append((last_t, last_c))
    elif len(pts) == 1:
        pts.append((last_t + 1, last_c))
    return pts


def build_fact(plan, bars, thr_frac=0.25, until=None):
    adr = float(plan["adr"]); peak = float(plan.get("peak") or adr)
    pp = plan["points"]
    t0 = int(pp[0]["time"])
    t1 = max(int(pp[-1]["time"]), session_close(plan["symbol"], int(pp[-1]["time"])))
    if until:
        t1 = min(t1, int(until))
    win = [b for b in bars if t0 <= b[0] < t1] or [b for b in bars if t0 <= b[0] <= t1]
    if not win:
        raise SystemExit("no chart bars inside the plan window - is the chart on the right symbol and are bars loaded?")
    thr = thr_frac * adr
    zz = zigzag(win, thr)
    tol = 0.05 * adr
    poi, search_from, first_miss = [], t0, None
    for p in pp[1:]:
        price, planned = float(p["price"]), int(p["time"])
        hit = None; best = None
        for t, o, h, l, c in win:
            if t < search_from:
                continue
            dist = 0.0 if l <= price <= h else min(abs(price - h), abs(price - l))
            if best is None or dist < best[0]:
                best = (dist, t)
            if dist <= tol:
                hit = (t, "да" if dist == 0 else "почти"); break
        row = {"name": p.get("name"), "price": price, "planned_time": planned}
        if hit:
            row.update(reached=hit[1], time=hit[0], late_hours=round((hit[0] - planned) / 3600, 1))
            search_from = hit[0]
        else:
            row.update(reached="нет", closest_distance=round(best[0], 2) if best else None,
                       closest_time=best[1] if best else None)
            search_from = max(search_from, planned)
            first_miss = first_miss or p.get("name")
        poi.append(row)
    hi = max(b[2] for b in win); lo = min(b[3] for b in win)
    rng = hi - lo
    start, end = win[0][1], win[-1][4]
    sign = lambda x: (x > 0) - (x < 0)
    pd, fd = sign(float(pp[-1]["price"]) - float(pp[0]["price"])), sign(end - start)
    word = {1: "вверх", -1: "вниз", 0: "флэт"}
    reached = sum(1 for r in poi if r["reached"] != "нет")

    # ---- draft of the "plan - fact" table: the numeric half of every thesis; the agent adds why and what next ----
    kyiv = ZoneInfo("Europe/Kiev")
    hhmm = lambda t: datetime.datetime.fromtimestamp(t, kyiv).strftime("%H:%M")
    num = lambda x: ("%.2f" % x).rstrip("0").rstrip(".")
    zone_of = lambda r: "в пределах ADR" if r <= adr else ("запас до пика" if r <= peak else "сверх пика 5 сессий")
    theses = [{"thesis": "Направление дня", "plan": word[pd],
               "fact": f"{word[fd]}, {end - start:+.0f} п. от открытия окна",
               "delta": "0" if pd == fd else f"план {word[pd]}, факт {word[fd]}", "ok": pd == fd}]
    hit_times = [r.get("time") for r in poi]
    for i, r in enumerate(poi):
        prev_price = float(pp[i]["price"])
        plan_txt = f"{num(r['price'])} к {hhmm(r['planned_time'])}"
        if r["reached"] == "нет":
            near = f"; ближайший подход {num(r['closest_distance'])} п. в {hhmm(r['closest_time'])}" if r.get("closest_time") else ""
            theses.append({"thesis": r["name"], "plan": plan_txt, "fact": "не достигнута" + near,
                           "delta": f"не дошла {num(r['closest_distance'])} п." if r.get("closest_distance") is not None else "не достигнута",
                           "ok": False})
            continue
        later = [t for t in hit_times[i + 1:] if t]
        stop = later[0] if later and later[0] > r["time"] else t1
        seg = [b for b in win if r["time"] <= b[0] < stop] or [b for b in win if b[0] == r["time"]]
        down = r["price"] < prev_price
        over = max(0.0, (r["price"] - min(b[3] for b in seg)) if down else (max(b[2] for b in seg) - r["price"])) if seg else 0.0
        extreme = (min(b[3] for b in seg) if down else max(b[2] for b in seg)) if seg else r["price"]
        fact_txt = ("достигнута" if r["reached"] == "да" else "почти достигнута") + f" в {hhmm(r['time'])}"
        if over > tol:
            fact_txt += f", цена прошла дальше на {num(over)} п. (до {num(extreme)})"
        parts = []
        if abs(r["late_hours"]) > 1:
            parts.append(f"время {r['late_hours']:+.0f} ч")
        if over > 0.25 * adr:
            parts.append(f"цена дальше на {num(over)} п.")
        theses.append({"thesis": r["name"], "plan": plan_txt, "fact": fact_txt,
                       "delta": "; ".join(parts) if parts else "0", "ok": not parts})
    plan_prices = [float(p["price"]) for p in pp]
    plan_rng = max(plan_prices) - min(plan_prices)
    plan_pct, fact_pct = round(plan_rng / adr * 100), round(rng / adr * 100)
    same = zone_of(plan_rng) == zone_of(rng) and abs(fact_pct - plan_pct) <= 25
    theses.append({"thesis": "Размах сессии", "plan": f"{num(plan_rng)} п. = {plan_pct}% ADR, {zone_of(plan_rng)}",
                   "fact": f"{num(rng)} п. = {fact_pct}% ADR, {zone_of(rng)}",
                   "delta": "0" if same else f"{fact_pct - plan_pct:+d} п.п. ADR", "ok": same})

    return {
        "theses_draft": theses,
        "symbol": plan["symbol"], "window": [t0, t1], "bars": len(win), "threshold": round(thr, 2),
        "fact_points": [{"time": int(t), "price": round(p, 2)} for t, p in zz],
        "poi": poi, "reached": f"{reached}/{len(poi)}", "first_miss": first_miss,
        "direction": {"plan": word[pd], "fact": word[fd], "match": pd == fd,
                      "open": start, "close": end, "move": round(end - start, 2)},
        "range": {"high": hi, "low": lo, "range": round(rng, 2), "pct_adr": round(rng / adr * 100),
                  "zone": "в пределах ADR" if rng <= adr else ("запас до пика" if rng <= peak else "сверх пика 5 сессий")},
    }


def main():
    args = sys.argv[1:]
    if not args or args[0] not in ("fact", "draw", "shot"):
        raise SystemExit(__doc__)
    import tv_tab
    if args[0] == "fact":
        plan = json.load(open(args[1], encoding="utf-8"))
        thr = float(args[args.index("--thr") + 1]) if "--thr" in args else 0.25
        until = int(args[args.index("--until") + 1]) if "--until" in args else None
        frm = int(plan["points"][0]["time"]) - 3600
        with tv_tab.open_chart(tv_tab.sym_arg(args, plan["symbol"])) as (page, ch, info):
            raw = json.loads(page.eval(READ_JS.replace("__FROM__", str(frm)).replace("__CHART__", ch)))
        if raw["symbol"] != plan["symbol"]:
            raise SystemExit(f"chart shows {raw['symbol']}, the plan is for {plan['symbol']}")
        if not raw["resolution"].isdigit() or int(raw["resolution"]) > 60:
            raise SystemExit(f"chart resolution is {raw['resolution']}; switch to M15 or H1")
        out = build_fact(plan, raw["bars"], thr, until)
        out["resolution"] = raw["resolution"]
        want = str(plan.get("tf") or "60")
        if raw["resolution"] != want:
            out["warning"] = f"chart is on {raw['resolution']}, the plan was drawn on {want}: switch the chart to {want} so the fact line sits on the bars of the plan"
        if "--out" in args:
            json.dump(out, open(args[args.index("--out") + 1], "w", encoding="utf-8"), ensure_ascii=False, indent=1)
        print(json.dumps(out, ensure_ascii=False, indent=1)); return
    fact = json.load(open(args[1], encoding="utf-8"))
    if args[0] == "shot":
        import tv_frame
        out_png = args[2]
        past = int(args[args.index("--past") + 1]) if "--past" in args else None
        t0, t1 = fact["window"]
        last = max([t1] + [p["time"] for p in fact["fact_points"]] + [r.get("planned_time") or t1 for r in fact.get("poi", [])])
        prices = [p["price"] for p in fact["fact_points"]] + [r["price"] for r in fact.get("poi", [])]
        run = lambda page, payload: json.loads(page.eval(REPLAY_JS.replace("__PAYLOAD__", json.dumps(payload)), await_promise=True))
        with tv_tab.open_chart(tv_tab.sym_arg(args, fact.get("symbol"))) as (page, ch, info):
            st = run(page, {"action": "start", "chart": info["chart"], "time_ms": int(t0) * 1000})
            res = {"replay": "on" if st.get("ok") else "unavailable", "why": st.get("unavailable") or ("no replay api" if st.get("no_api") else None)}
            try:
                res_now = json.loads(page.eval("JSON.stringify({res:%s.resolution()})" % ch))["res"]
                bar_s = int(res_now) * 60 if res_now.isdigit() else 3600
                g = json.loads(page.eval(tv_frame.BARS_JS % (ch, past or (96 if bar_s == 900 else 48)), await_promise=True))
                bars = [b for b in g["bars"] if b[0] <= t0] if st.get("ok") else g["bars"]
                if st.get("ok") and bars:
                    fr = replay_frame(g["w"], bars, prices, (last - t0) / 3600, bar_s=bar_s)
                    page.eval(tv_frame.APPLY_JS % (ch, fr["bs"], fr["ro"], fr["lo"], fr["hi"]), await_promise=True)
                    res["frame"] = fr
                res["shot"] = tv_tab.shot(page, out_png, chart=info["chart"])
            finally:
                if not st.get("no_api"):
                    res["stop"] = run(page, {"action": "stop", "active": st.get("active")})
        print(json.dumps(res, ensure_ascii=False)); return
    ovr = {"lineColor": FACT, "lineWidth": 2, "lineStyle": 2, "leftEnd": 0, "rightEnd": 1}
    with tv_tab.open_chart(tv_tab.sym_arg(args, fact.get("symbol"))) as (page, ch, info):
        print(page.eval(DRAW_JS.replace("__POINTS__", json.dumps(fact["fact_points"])).replace("__OVR__", json.dumps(ovr)).replace("__CHART__", ch),
                        await_promise=True))


if __name__ == "__main__":
    main()
