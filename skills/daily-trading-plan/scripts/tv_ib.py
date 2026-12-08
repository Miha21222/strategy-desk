"""Window from the IB (skill daily-trading-plan, section 3c for the plan and section 9 p. 4a for the review).

Pure logic, no TradingView: the input is M30 bars in JSON, the way tv_session_ohlcv returns them
([time_iso_utc, open, high, low, close, volume]; epoch seconds / milliseconds and {"time", "open", ...} dicts
work too, as does a dict {"bars": [...]}). The session comes from the symbol, as in tv_adr_path.py.

IB = the first M30 bar of the session (XETRA 09:00 Berlin = 10:00 Kyiv, RTH 09:30 New York = 16:30 Kyiv in most
weeks, 15:30 Kyiv in the weeks when the US and EU clocks change on different dates). Window = 2 hours from the open.
Inside, everything is UTC; every time printed is Kyiv time (Europe/Kyiv from tzdata).

usage (tradingview-mcp venv python, -B):
  tv_ib.py plan --sym X --bars m30.json [--adr N] [--date YYYY-MM-DD] [--open P] [--n 5]
      -> median IB width of the 5 sessions before the date, IB1 / IB2 levels from the open price (or from the real IB
         if it has already formed that day), ADR left after the IB and whether IB1 / IB2 fit into it.
         Default date: the date of the last bar. Without an open price only the distances are given.
  tv_ib.py fact --sym X --bars m30.json --date YYYY-MM-DD --side LONG|SHORT|NEUTRAL --reach IB1|IB2|IB
      -> review.ib of section 9 p. 4a: ib_high, ib_low, width, side_plan, side_fact, side_match, reach_plan,
         ib1_hit, ib2_hit, ib1_at, ib2_at; plus first_exit, false_exit (exit against side_fact with a return into
         the IB), reach_match, the levels and whether the window is complete.
JSON goes to stdout.

Rules (section 3c):
  * width = high - low of the IB bar.
  * IB1 / IB2 = the IB border +/- one / two widths, on the side of the plan (or of the fact when the plan is NEUTRAL).
  * ADR left = ADR - width (the session range the IB has already used); IB1 fits when one width fits into it,
    IB2 when two widths fit.
  * Before the IB exists, the expected IB is taken centred on the open: open +/- width / 2.
  * side_fact = the side of the last exit from the IB inside the window (an earlier exit to the other side that came
    back into the IB is the false exit); NEUTRAL when price never left the IB. ext_up / ext_dn show how far each side went.
  * A touch time is the start of the M30 bar that touched the level (M30 resolution).
"""
import sys, json, io, datetime, statistics
from zoneinfo import ZoneInfo

try:
    KYIV = ZoneInfo("Europe/Kyiv")
except Exception:                       # old tzdata
    KYIV = ZoneInfo("Europe/Kiev")
UTC = datetime.timezone.utc
BAR = 1800                              # M30
WINDOW = 7200                           # 2 hours from the open

# the same session table as tv_adr_path.py (session of the ADR indicator per symbol root)
SESSIONS = [
    (("FDAX", "FDXM", "FDXS", "FESX", "DAX", "GER"), ("Europe/Berlin", (9, 0), (17, 30), "XETRA")),
    (("ES", "MES", "NQ", "MNQ", "YM", "MYM", "RTY", "SPX", "US500"), ("America/New_York", (9, 30), (16, 0), "RTH")),
]


def session_def(symbol):
    root = symbol.split(":")[-1].upper()
    for roots, sdef in SESSIONS:
        if any(root.startswith(r) for r in roots):
            return sdef
    raise SystemExit(f"no session definition for {symbol}; add it to SESSIONS")


def to_epoch(t):
    if isinstance(t, (int, float)):
        return int(t / 1000) if t > 1e11 else int(t)
    s = str(t).strip().replace("Z", "+00:00")
    d = datetime.datetime.fromisoformat(s)
    if d.tzinfo is None:                # tv_session_ohlcv: UTC
        d = d.replace(tzinfo=UTC)
    return int(d.timestamp())


def parse_bars(raw):
    """-> sorted list of (t_utc, open, high, low, close), duplicates removed."""
    if isinstance(raw, dict):
        raw = raw.get("bars") or raw.get("data") or []
    out = {}
    for b in raw:
        if isinstance(b, dict):
            t, o, h, l, c = b["time"], b["open"], b["high"], b["low"], b["close"]
        else:
            t, o, h, l, c = b[:5]
        out[to_epoch(t)] = (to_epoch(t), float(o), float(h), float(l), float(c))
    return [out[k] for k in sorted(out)]


def kyiv(t):
    return datetime.datetime.fromtimestamp(t, KYIV).strftime("%H:%M")


def kyiv_dt(t):
    return datetime.datetime.fromtimestamp(t, KYIV).isoformat(timespec="minutes")


def session_open(symbol, day):
    tzname, (sh, sm), (eh, em), label = session_def(symbol)
    tz = ZoneInfo(tzname)
    o = datetime.datetime(day.year, day.month, day.day, sh, sm, tzinfo=tz)
    c = datetime.datetime(day.year, day.month, day.day, eh, em, tzinfo=tz)
    return int(o.timestamp()), int(c.timestamp()), label


def ib_bar(bars, t_open):
    """The first M30 bar of the session: it opens at the session open (a bar that opens inside the first 30 minutes
    is accepted too, for feeds with shifted bars)."""
    for b in bars:
        if t_open <= b[0] < t_open + BAR:
            return b
    return None


def session_days(symbol, bars):
    """Exchange-local dates that have an IB bar, ascending."""
    tz = ZoneInfo(session_def(symbol)[0])
    days = sorted({datetime.datetime.fromtimestamp(b[0], tz).date() for b in bars})
    return [d for d in days if ib_bar(bars, session_open(symbol, d)[0])]


def r2(x):
    return None if x is None else round(x, 2)


def window_text(t_open):
    return f"{kyiv(t_open)}–{kyiv(t_open + WINDOW)}"


def levels(hi, lo, w):
    return {"ib1_up": r2(hi + w), "ib2_up": r2(hi + 2 * w), "ib1_dn": r2(lo - w), "ib2_dn": r2(lo - 2 * w)}


def plan(symbol, bars, day=None, adr=None, open_price=None, n=5):
    tz = ZoneInfo(session_def(symbol)[0])
    if day is None:
        day = datetime.datetime.fromtimestamp(bars[-1][0], tz).date()
    t_open, t_close, label = session_open(symbol, day)
    past = [d for d in session_days(symbol, bars) if d < day][-n:]
    widths = []
    for d in past:
        b = ib_bar(bars, session_open(symbol, d)[0])
        widths.append({"date": d.isoformat(), "width": r2(b[2] - b[3])})
    out = {"mode": "plan", "sym": symbol, "date": day.isoformat(), "session": label,
           "ib": f"{kyiv(t_open)}–{kyiv(t_open + BAR)}", "window": window_text(t_open),
           "widths": widths, "width_med": r2(statistics.median([x["width"] for x in widths])) if widths else None,
           "warnings": []}
    if len(widths) < n:
        out["warnings"].append(f"only {len(widths)} past sessions with an IB in the bars, need {n}")
    today = ib_bar(bars, t_open)
    if today:                            # the IB of the day has formed: levels from the real IB
        hi, lo, w = today[2], today[3], today[2] - today[3]
        out.update(basis="fact", open=r2(today[1]), ib_high=r2(hi), ib_low=r2(lo), width=r2(w))
    else:
        w = out["width_med"]
        op = open_price
        out.update(basis="expected", open=r2(op), width=w)
        if w is not None and op is not None:
            hi, lo = op + w / 2, op - w / 2
            out.update(ib_high=r2(hi), ib_low=r2(lo))
        else:
            hi = lo = None
            if op is None:
                out["warnings"].append("no open price yet: only distances; pass --open P for prices")
    if w is None:
        raise SystemExit("no past sessions with an IB in the bars")
    out["distances"] = {"ib1": r2(w), "ib2": r2(2 * w)}
    out["levels"] = levels(hi, lo, w) if hi is not None else None
    if adr is not None:
        rest = adr - w
        out.update(adr=r2(adr), adr_rest=r2(rest), ib1_in_adr=w <= rest, ib2_in_adr=2 * w <= rest)
    return out


def fact(symbol, bars, day, side_plan, reach_plan):
    side_plan, reach_plan = side_plan.upper(), reach_plan.upper()
    if side_plan not in ("LONG", "SHORT", "NEUTRAL") or reach_plan not in ("IB1", "IB2", "IB"):
        raise SystemExit("--side LONG|SHORT|NEUTRAL, --reach IB1|IB2|IB")
    t_open, t_close, label = session_open(symbol, day)
    ib = ib_bar(bars, t_open)
    if not ib:
        raise SystemExit(f"no IB bar for {symbol} on {day} (holiday or bars missing)")
    hi, lo = ib[2], ib[3]
    w = hi - lo
    win = [b for b in bars if ib[0] + BAR <= b[0] < t_open + WINDOW]
    sess = [b for b in bars if ib[0] + BAR <= b[0] < t_close]
    ext_up = max([b[2] - hi for b in win] + [0])
    ext_dn = max([lo - b[3] for b in win] + [0])
    side_fact = "NEUTRAL"
    for b in win:                        # the side of the LAST exit in the window: an earlier exit that was reversed is false
        up, dn = b[2] > hi, b[3] < lo
        if up and dn:                    # one bar took both sides: by its close, else by the bigger poke
            side_fact = "LONG" if b[4] > hi else "SHORT" if b[4] < lo else ("LONG" if b[2] - hi >= lo - b[3] else "SHORT")
        elif up or dn:
            side_fact = "LONG" if up else "SHORT"

    first = None
    for b in win:
        up, dn = b[2] > hi, b[3] < lo
        if up or dn:
            first = {"side": "both" if up and dn else ("LONG" if up else "SHORT"), "at": kyiv(b[0])}
            break

    # false exit: price left the IB against side_fact and came back into it (a later bar trades inside the IB)
    false_exit = None
    if side_fact != "NEUTRAL":
        against = "SHORT" if side_fact == "LONG" else "LONG"
        out_bars = [b for b in win if (b[3] < lo if against == "SHORT" else b[2] > hi)]
        if out_bars:
            e = out_bars[0]
            # back = the exit bar itself closes inside the IB, or a later bar overlaps the IB
            back = e if lo <= e[4] <= hi else next((b for b in win if b[0] > e[0] and b[2] >= lo and b[3] <= hi), None)
            if back is not None:
                depth = (lo - min(b[3] for b in out_bars)) if against == "SHORT" else (max(b[2] for b in out_bars) - hi)
                false_exit = {"side": against, "at": kyiv(e[0]), "depth": r2(depth), "back_at": kyiv(back[0])}

    lv_side = side_plan if side_plan != "NEUTRAL" else side_fact
    out = {"mode": "fact", "sym": symbol, "date": day.isoformat(), "session": label,
           "ib": f"{kyiv(t_open)}–{kyiv(t_open + BAR)}", "window": window_text(t_open),
           "ib_high": r2(hi), "ib_low": r2(lo), "width": r2(w),
           "side_plan": side_plan, "side_fact": side_fact, "side_match": side_plan == side_fact,
           "reach_plan": reach_plan, "levels_side": lv_side,
           "ib1": None, "ib2": None, "ib1_hit": False, "ib2_hit": False, "ib1_at": None, "ib2_at": None,
           "ib1_day_at": None, "ib2_day_at": None,
           "first_exit": first, "false_exit": false_exit,
           "ext_up": r2(ext_up), "ext_dn": r2(ext_dn),
           "window_complete": bool(bars) and bars[-1][0] >= t_open + WINDOW - BAR,
           "close_in_ib": (lo <= win[-1][4] <= hi) if win else None}
    if lv_side in ("LONG", "SHORT"):
        sgn = 1 if lv_side == "LONG" else -1
        base = hi if sgn > 0 else lo
        for k, m in (("ib1", 1), ("ib2", 2)):
            lvl = base + sgn * m * w
            out[k] = r2(lvl)
            touched = lambda b: (b[2] >= lvl) if sgn > 0 else (b[3] <= lvl)
            hit = next((b for b in win if touched(b)), None)
            day_hit = next((b for b in sess if touched(b)), None)
            out[k + "_hit"] = hit is not None
            out[k + "_at"] = kyiv(hit[0]) if hit else None
            out[k + "_day_at"] = kyiv(day_hit[0]) if day_hit else None
    # IB (trade inside): nothing reached IB1 on either side in the window
    any_ib1 = ext_up >= w or ext_dn >= w
    out["reach_match"] = {"IB1": out["ib1_hit"], "IB2": out["ib2_hit"], "IB": not any_ib1}[reach_plan]
    if not out["window_complete"]:
        out["warning"] = "the window is not over in the bars yet"
    return out


def opt(a, n, d=None):
    return a[a.index(n) + 1] if n in a else d


def main(argv=None):
    a = sys.argv[1:] if argv is None else argv
    if not a or a[0] not in ("plan", "fact") or "--sym" not in a or "--bars" not in a:
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    sym = opt(a, "--sym")
    bars = parse_bars(json.load(io.open(opt(a, "--bars"), encoding="utf-8")))
    if not bars:
        raise SystemExit("no bars in the file")
    d = opt(a, "--date")
    day = datetime.date.fromisoformat(d) if d else None
    if a[0] == "plan":
        adr, op = opt(a, "--adr"), opt(a, "--open")
        out = plan(sym, bars, day, float(adr) if adr else None, float(op) if op else None, int(opt(a, "--n", 5)))
    else:
        if day is None:
            raise SystemExit("fact needs --date")
        out = fact(sym, bars, day, opt(a, "--side", "NEUTRAL"), opt(a, "--reach", "IB1"))
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
