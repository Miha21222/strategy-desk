"""Checks of tv_ib.py on synthetic M30 bars (no TradingView).
usage: <venv python> -B test_ib.py"""
import sys, os, datetime, json, io, subprocess, tempfile
from zoneinfo import ZoneInfo
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import tv_ib as m

UTC = datetime.timezone.utc


def day_bars(sym, day, hl, iso=True, pre=True):
    """M30 bars from the session open: hl = [(high, low, close?), ...]; open = previous close.
    pre=True adds a wide pre-session bar that must not be taken for the IB."""
    t0 = m.session_open(sym, day)[0]
    out = []
    if pre:
        out.append([t0 - 1800, 1, 99999, 1, 50])
    prev = None
    for i, x in enumerate(hl):
        h, l = x[0], x[1]
        c = x[2] if len(x) > 2 else (h + l) / 2
        o = prev if prev is not None else (h + l) / 2
        out.append([t0 + i * 1800, o, h, l, c])
        prev = c
    if iso:
        for b in out:
            b[0] = datetime.datetime.fromtimestamp(b[0], UTC).strftime("%Y-%m-%dT%H:%M:%S")
            b.append(100)
    return out


def past(sym, days, widths, base=25000):
    bars = []
    for d, w in zip(days, widths):
        bars += day_bars(sym, d, [(base + w, base), (base + w, base), (base + w, base)])
    return bars


D = datetime.date
FDAX, FESX, ES = "EUREX:FDAX1!", "EUREX:FESX1!", "CME_MINI:ES1!"
PAST = [D(2026, 11, 18), D(2026, 11, 19), D(2026, 11, 20), D(2026, 11, 23), D(2026, 11, 24)]

# 0) the session table is the one of tv_adr_path.py; tzdata knows Kyiv
src = io.open(os.path.join(HERE, "tv_adr_path.py"), encoding="utf-8").read()
for roots, sdef in m.SESSIONS:
    assert repr(sdef) in src.replace('"', "'"), sdef
assert m.kyiv(int(datetime.datetime(2026, 11, 25, 8, 0, tzinfo=UTC).timestamp())) == "10:00"
assert m.parse_bars({"bars": [{"time": 1764057600000, "open": 1, "high": 2, "low": 0, "close": 1}]})[0][0] == 1764057600
print(0, "ok")

# 1) normal day: plan before the open, then the fact
bars = past(FDAX, PAST, [40, 50, 60, 70, 80])
p = m.plan(FDAX, m.parse_bars(bars), D(2026, 11, 25), adr=300, open_price=25000)
print(1, "plan", json.dumps(p, ensure_ascii=False))
assert p["width_med"] == 60 and p["basis"] == "expected" and p["ib"] == "10:00–10:30" and p["window"] == "10:00–12:00"
assert p["ib_high"] == 25030 and p["levels"] == {"ib1_up": 25090, "ib2_up": 25150, "ib1_dn": 24910, "ib2_dn": 24850}
assert p["adr_rest"] == 240 and p["ib1_in_adr"] and p["ib2_in_adr"] and not p["warnings"]
p2 = m.plan(FDAX, m.parse_bars(bars), D(2026, 11, 25), adr=150)
assert p2["adr_rest"] == 90 and p2["ib1_in_adr"] and not p2["ib2_in_adr"] and p2["levels"] is None and p2["warnings"]
day = bars + day_bars(FDAX, D(2026, 11, 25), [(25050, 25000), (25070, 25040), (25105, 25060), (25120, 25090), (25200, 25100)])
f = m.fact(FDAX, m.parse_bars(day), D(2026, 11, 25), "LONG", "IB1")
print(1, "fact", json.dumps(f, ensure_ascii=False))
assert (f["ib_high"], f["ib_low"], f["width"]) == (25050, 25000, 50)
assert f["side_fact"] == "LONG" and f["side_match"] and f["first_exit"] == {"side": "LONG", "at": "10:30"}
assert f["ib1"] == 25100 and f["ib1_hit"] and f["ib1_at"] == "11:00" and not f["ib2_hit"] and f["ib2_at"] is None
assert f["ib2_day_at"] == "12:00" and f["false_exit"] is None and f["reach_match"] and f["window_complete"]
for k in ("ib_high", "ib_low", "width", "side_plan", "side_fact", "side_match", "reach_plan", "ib1_hit", "ib2_hit", "ib1_at", "ib2_at"):
    assert k in f, k
# the plan after the IB has formed uses the real IB
p3 = m.plan(FDAX, m.parse_bars(day), D(2026, 11, 25), adr=300)
assert p3["basis"] == "fact" and p3["width"] == 50 and p3["levels"]["ib1_up"] == 25100 and p3["width_med"] == 60

# 2) false exit: down first, back into the IB in the same bar, then up to IB1
day = bars + day_bars(FDAX, D(2026, 11, 25), [(25050, 25000), (25040, 24980, 25010), (25110, 25020), (25120, 25080)])
f = m.fact(FDAX, m.parse_bars(day), D(2026, 11, 25), "SHORT", "IB1")
print(2, json.dumps(f, ensure_ascii=False))
assert f["first_exit"]["side"] == "SHORT" and f["side_fact"] == "LONG" and not f["side_match"]
assert f["false_exit"] == {"side": "SHORT", "at": "10:30", "depth": 20, "back_at": "10:30"}
assert f["levels_side"] == "SHORT" and f["ib1"] == 24950 and not f["ib1_hit"] and not f["reach_match"]
# a false exit that comes back one bar later
day = bars + day_bars(FDAX, D(2026, 11, 25), [(25050, 25000), (25010, 24970, 24975), (25070, 24990), (25120, 25060)])
f = m.fact(FDAX, m.parse_bars(day), D(2026, 11, 25), "LONG", "IB1")
assert f["side_match"] and f["false_exit"] == {"side": "SHORT", "at": "10:30", "depth": 30, "back_at": "11:00"} and f["ib1_at"] == "11:30"
# the bigger poke is not the side: up 57 first and back, then down 49 (FDAX 25.11.2026 shape) -> SHORT with a false exit up
day = bars + day_bars(FDAX, D(2026, 11, 25), [(25147, 25049), (25204, 25123, 25140), (25160, 25028, 25029), (25076, 25000, 25075), (25101, 24942)])
f = m.fact(FDAX, m.parse_bars(day), D(2026, 11, 25), "SHORT", "IB1")
assert f["ext_up"] == 57 and f["ext_dn"] == 49 and f["side_fact"] == "SHORT" and f["side_match"]
assert f["false_exit"] == {"side": "LONG", "at": "10:30", "depth": 57, "back_at": "10:30"} and f["ib1"] == 24951 and not f["ib1_hit"]
assert f["ib1_day_at"] == "12:00" and f["close_in_ib"]

# 3) IB2 reached, short (FESX)
fb = past(FESX, PAST, [20] * 5, 6000) + day_bars(FESX, D(2026, 11, 25), [(6020, 6000), (6010, 5990), (5995, 5975), (5980, 5958)])
f = m.fact(FESX, m.parse_bars(fb), D(2026, 11, 25), "SHORT", "IB2")
print(3, json.dumps(f, ensure_ascii=False))
assert f["side_match"] and (f["ib1"], f["ib2"]) == (5980, 5960) and f["ib1_at"] == "11:00" and f["ib2_at"] == "11:30"
assert f["ib2_hit"] and f["reach_match"] and f["false_exit"] is None

# 4) no exit from the IB in the window
fb = past(FESX, PAST, [20] * 5, 6000) + day_bars(FESX, D(2026, 11, 25), [(6020, 6000), (6018, 6004), (6015, 6002), (6019, 6001), (6060, 6010)])
f = m.fact(FESX, m.parse_bars(fb), D(2026, 11, 25), "NEUTRAL", "IB")
print(4, json.dumps(f, ensure_ascii=False))
assert f["side_fact"] == "NEUTRAL" and f["side_match"] and f["first_exit"] is None and f["false_exit"] is None
assert f["ib1"] is None and not f["ib1_hit"] and f["reach_match"] and f["close_in_ib"]
f = m.fact(FESX, m.parse_bars(fb), D(2026, 11, 25), "LONG", "IB1")
assert not f["side_match"] and f["ib1"] == 6040 and not f["ib1_hit"] and f["ib1_day_at"] == "12:00"

# 5) daylight saving time: the IB follows the exchange clock, Kyiv time stays correct
#    EU switch 29.03.2026: FDAX IB 08:00 UTC on 27.03, 07:00 UTC on 30.03, both 10:00 Kyiv
eu = past(FDAX, [D(2026, 3, 23), D(2026, 3, 24), D(2026, 3, 25), D(2026, 3, 26), D(2026, 3, 27)], [10, 20, 30, 40, 50])
eu += day_bars(FDAX, D(2026, 3, 30), [(25030, 25000), (25040, 25010), (25070, 25035)])
t30 = m.session_open(FDAX, D(2026, 3, 30))[0]
t27 = m.session_open(FDAX, D(2026, 3, 27))[0]
assert datetime.datetime.fromtimestamp(t27, UTC).hour == 8 and datetime.datetime.fromtimestamp(t30, UTC).hour == 7
f = m.fact(FDAX, m.parse_bars(eu), D(2026, 3, 30), "LONG", "IB1")
print(5, "eu", json.dumps(f, ensure_ascii=False))
assert f["ib"] == "10:00–10:30" and f["width"] == 30 and f["ib1_at"] == "11:00"
p = m.plan(FDAX, m.parse_bars(eu), D(2026, 3, 30))
assert [x["date"] for x in p["widths"]] == ["2026-03-23", "2026-03-24", "2026-03-25", "2026-03-26", "2026-03-27"] and p["width_med"] == 30
#    US switch 08.03.2026, EU three weeks later: ES IB 14:30 UTC (16:30 Kyiv) on 06.03, 13:30 UTC (15:30 Kyiv) on 09.03
us = past(ES, [D(2026, 3, 2), D(2026, 3, 3), D(2026, 3, 4), D(2026, 3, 5), D(2026, 3, 6)], [8, 10, 12, 14, 16], 6800)
us += day_bars(ES, D(2026, 3, 9), [(6810, 6800), (6809, 6790), (6795, 6788)])
f = m.fact(ES, m.parse_bars(us), D(2026, 3, 9), "SHORT", "IB1")
print(5, "us", json.dumps(f, ensure_ascii=False))
assert f["ib"] == "15:30–16:00" and f["window"] == "15:30–17:30" and f["ib1"] == 6790 and f["ib1_at"] == "16:00"
p = m.plan(ES, m.parse_bars(us), D(2026, 3, 10))
assert len(p["widths"]) == 5 and p["widths"][-1] == {"date": "2026-03-09", "width": 10} and p["ib"] == "15:30–16:00"
p = m.plan(ES, m.parse_bars(us), D(2026, 3, 6))
assert p["ib"] == "16:30–17:00" and p["basis"] == "fact"

# 6) CLI: JSON to stdout
with tempfile.TemporaryDirectory() as tmp:
    fn = os.path.join(tmp, "m30.json")
    json.dump({"bars": us}, open(fn, "w"))
    r = subprocess.run([sys.executable, "-B", os.path.join(HERE, "tv_ib.py"), "fact", "--sym", ES, "--bars", fn,
                        "--date", "2026-03-09", "--side", "SHORT", "--reach", "IB1"], capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    assert json.loads(r.stdout)["ib1_hit"] is True
print("all tv_ib tests passed")
