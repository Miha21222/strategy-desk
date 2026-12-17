"""M15 check of the H1 path (skill daily-trading-plan, section 3e; owner, 17.12.2026).

The path is first built on H1 from H1 POI, as before. H1 is too coarse for a trade on M5, so this script looks at
M15 and tells which M15 POI lie on that path and may change it. The agent then corrects the points (section 3e).

Pure logic, no TradingView: M15 bars in JSON the way tv_session_ohlcv returns them (the formats of tv_ib.py).

usage (tradingview-mcp venv python, -B):
  tv_m15.py scan --bars m15.json --points points.json --adr N [--now UNIX] [--out m15.json]
      -> zones: every M15 FVG that is not filled yet (the part that is left), and M15 swing highs / lows not taken yet;
         sections: for every section of the path, the zones and swings it meets, each with a role and a ready point;
         points_m15: the same points with times snapped to M15 bars.
  tv_m15.py snap points.json [--out points.json]
      -> times of the points rounded to M15 bars (TradingView snaps drawing points to bars).

Roles of a zone on a section (dir = where the section goes; a zone "against" the section is a FVG- on the way up and
a FVG+ on the way down):
  through - the section passes the whole zone, the H1 path expects no reaction there
  end     - the section ends inside the zone or within NEAR of one of its marks (Open / 0.5 / FF)
  beyond  - the zone starts right after the end of the section (within NEAR)
Roles of a swing: on_path - liquidity the section takes on the way; beyond - an untaken swing right after the end.

Weight of a zone (the part that is left, in % of ADR) comes from the reaction statistics of 17.12.2026 on MT5 minutes,
03.2024-12.2026, DAX / Euro Stoxx / ES / NQ, zones touched in the first 2 hours of the session, 5809 M15 touches:
a zone under 3% of ADR gave a bounce of 10% ADR before it was filled in under 18% of the touches, a zone of 5-8% in
36%, 8-12% in 47%, over 12% in 66%. Hence: under WEAK - dropped, WEAK..STRONG - "weak", from STRONG - "strong".
An untaken M15 swing by itself is not a turn: after a take, price reversed by 5% ADR before it went on by 5% ADR in
44% of 7334 cases. A swing is a turn only together with a zone (IDM of the glossary).
"""
import sys, json, io, os

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tv_ib import parse_bars

BAR = 900                # M15
WEAK = 0.03              # share of ADR: smaller zones are not reported
STRONG = 0.05            # share of ADR: from here a zone may change the path
NEAR = 0.03              # share of ADR: "the point is at the mark", "the zone is right after the point"
SWING_K = 2              # bars on each side of a swing high / low


def find_fvgs(bars, now=None):
    """Unfilled M15 FVG: [{side, top, bottom, open, mid, ff, t1, t3, left, tested}].
    side +1 = FVG+ (support, price comes from above), -1 = FVG- (resistance, price comes from below).
    open / mid / ff = the marks of the part that is left, as section 4 names them."""
    b = [x for x in bars if now is None or x[0] + BAR <= now]
    out = []
    for i in range(2, len(b)):
        t1, t3 = b[i - 2][0], b[i][0]
        after = b[i + 1:]
        if b[i][3] > b[i - 2][2]:                              # low of bar 3 above high of bar 1
            bottom, top = b[i - 2][2], b[i][3]
            mn = min((x[3] for x in after), default=top + 1)
            if mn > bottom:
                near = min(top, mn)
                out.append({"side": 1, "code": "M15 FVG+", "top": top, "bottom": bottom, "open": near,
                            "mid": (top + bottom) / 2, "ff": bottom, "left": near - bottom, "tested": mn < top,
                            "t1": t1, "t3": t3})
        if b[i][2] < b[i - 2][3]:                              # high of bar 3 below low of bar 1
            bottom, top = b[i][2], b[i - 2][3]
            mx = max((x[2] for x in after), default=bottom - 1)
            if mx < top:
                near = max(bottom, mx)
                out.append({"side": -1, "code": "M15 FVG-", "top": top, "bottom": bottom, "open": near,
                            "mid": (top + bottom) / 2, "ff": top, "left": top - near, "tested": mx > bottom,
                            "t1": t1, "t3": t3})
    return out


def find_swings(bars, now=None, k=SWING_K):
    """Untaken M15 swings: [{side, price, time}]; side -1 = a high (BSL above), +1 = a low (SSL below)."""
    b = [x for x in bars if now is None or x[0] + BAR <= now]
    out = []
    for i in range(k, len(b) - k):
        hs = [x[2] for x in b[i - k:i + k + 1]]
        ls = [x[3] for x in b[i - k:i + k + 1]]
        if b[i][2] == max(hs) and all(x[2] < b[i][2] for x in b[i + 1:]):
            out.append({"side": -1, "code": "IDM M15", "kind": "high", "price": b[i][2], "time": b[i][0]})
        if b[i][3] == min(ls) and all(x[3] > b[i][3] for x in b[i + 1:]):
            out.append({"side": 1, "code": "IDM M15", "kind": "low", "price": b[i][3], "time": b[i][0]})
    return out


def snap(t):
    return int(round(t / BAR)) * BAR


def time_at(a, b, price):
    """Time on the straight section a -> b at `price`, snapped to an M15 bar, never outside the section."""
    if b["price"] == a["price"]:
        return snap(a["time"])
    f = (price - a["price"]) / (b["price"] - a["price"])
    return snap(a["time"] + max(0.0, min(1.0, f)) * (b["time"] - a["time"]))


def weight(left, adr):
    s = left / adr
    return "strong" if s >= STRONG else "weak" if s >= WEAK else None


def scan(bars, points, adr, now=None):
    """-> {"zones", "swings", "sections", "points_m15", ...}. A zone the path has passed through is filled for the
    sections after it; a swing the path has taken is gone as well."""
    if now is None:
        now = points[0]["time"]                                # the plan starts at the first point
    zones = [dict(z, weight=weight(z["left"], adr), left_pct=round(100 * z["left"] / adr, 1)) for z in find_fvgs(bars, now)]
    dropped = sum(1 for z in zones if not z["weight"])
    zones = [z for z in zones if z["weight"]]
    swings = find_swings(bars, now)
    tol = NEAR * adr
    filled, taken, sections = set(), set(), []
    for n in range(len(points) - 1):
        a, b = points[n], points[n + 1]
        d = 1 if b["price"] > a["price"] else -1 if b["price"] < a["price"] else 0
        lo, hi = min(a["price"], b["price"]), max(a["price"], b["price"])
        items = []
        for zi, z in enumerate(zones):
            if zi in filled or d == 0 or z["side"] != -d:      # only zones against the section stand in its way
                continue
            near, far = z["open"], z["ff"]
            ahead = (near - a["price"]) * d                    # > 0: the zone is in front of the start
            if ahead < -tol or (far - a["price"]) * d <= 0:
                continue                                       # behind the start
            past_far = (b["price"] - far) * d                  # > 0: the section ends beyond the zone
            to_near = (near - b["price"]) * d                  # > 0: the section ends before the zone
            marks = {"Open": near, "0.5": z["mid"], "FF": far}
            if z["tested"] and (z["mid"] - near) * d <= 0:
                marks.pop("0.5")                               # the middle is already behind the part that is left
            if past_far > tol:
                role = "through"; filled.add(zi)
            elif to_near > tol:
                continue                                       # the section stops well before the zone
            elif to_near > 0:
                role = "beyond"
            else:
                role = "end"
            part, mark = min(marks.items(), key=lambda kv: abs(kv[1] - b["price"]))
            if role != "end":
                part, mark = "Open", near
            it = {"role": role, "code": z["code"], "weight": z["weight"], "left_pct": z["left_pct"], "tested": z["tested"],
                  "open": near, "mid": z["mid"], "ff": far, "t1": z["t1"], "t3": z["t3"],
                  "label": f"{part} {z['code']}", "point": {"time": time_at(a, b, mark) if role == "through" else snap(b["time"]), "price": mark}}
            items.append(it)
        for si, s in enumerate(swings):
            if si in taken or d == 0 or s["side"] != -d:       # highs on the way up, lows on the way down
                continue
            p = s["price"]
            if (p - a["price"]) * d <= 0:
                continue
            over = (b["price"] - p) * d                        # > 0: the section takes the swing
            if over > 0:
                taken.add(si)
                items.append({"role": "on_path", "code": s["code"], "kind": s["kind"], "price": p, "time": s["time"]})
            elif -over <= tol:
                items.append({"role": "beyond", "code": s["code"], "kind": s["kind"], "price": p, "time": s["time"],
                              "point": {"time": snap(b["time"]), "price": p}})
        items.sort(key=lambda it: ((it.get("open", it.get("price")) - a["price"]) * d))
        sections.append({"n": n + 1, "from": a.get("name") or f"point {n}", "to": b.get("name") or f"point {n + 1}",
                         "dir": "up" if d > 0 else "down" if d < 0 else "flat", "from_price": a["price"], "to_price": b["price"],
                         "from_time": a["time"], "to_time": b["time"], "items": items,
                         "change": any(it.get("weight") == "strong" or (it["code"] == "IDM M15" and it["role"] == "beyond") for it in items)})
    return {"tf": "15", "adr": adr, "now": now, "thresholds": {"weak_pct": WEAK * 100, "strong_pct": STRONG * 100, "near_pct": NEAR * 100},
            "zones": zones, "zones_dropped_small": dropped, "swings": swings, "sections": sections,
            "sections_to_change": [s["n"] for s in sections if s["change"]],
            "points_m15": [dict(p, time=snap(p["time"])) for p in points]}


def opt(a, n, d=None):
    return a[a.index(n) + 1] if n in a else d


def main():
    a = sys.argv[1:]
    if not a or a[0] not in ("scan", "snap"):
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    if a[0] == "snap":
        pts = json.load(io.open(a[1], encoding="utf-8"))
        out = [dict(p, time=snap(p["time"])) for p in pts]
        if "--out" in a:
            json.dump(out, io.open(opt(a, "--out"), "w", encoding="utf-8"), ensure_ascii=False)
        print(json.dumps(out, ensure_ascii=False)); return
    if not opt(a, "--adr"):
        raise SystemExit("--adr is required: the ADR of the stats file (tv_adr_path.py stats)")
    bars = parse_bars(json.load(io.open(opt(a, "--bars"), encoding="utf-8")))
    if len(bars) > 2 and min(bars[i + 1][0] - bars[i][0] for i in range(len(bars) - 1)) != BAR:
        raise SystemExit("the bars are not M15: take tv_session_ohlcv with timeframe 15")
    points = json.load(io.open(opt(a, "--points"), encoding="utf-8"))
    now = int(opt(a, "--now")) if opt(a, "--now") else None
    out = scan(bars, points, float(opt(a, "--adr")), now)
    if "--out" in a:
        json.dump(out, io.open(opt(a, "--out"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(json.dumps(out, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
