"""Checks of tv_review.py logic without a chart:  python -B test_review.py <scripts folder>"""
import sys, datetime
from zoneinfo import ZoneInfo
sys.path.insert(0, sys.argv[1])
import tv_review as m

H = 3600
def bars_from(start, rows):
    """rows: (open, high, low, close) per hour."""
    return [[start + i * H, o, h, l, c] for i, (o, h, l, c) in enumerate(rows)]

# ---- zigzag: down 100, up 60, down 120; threshold 40 ----
b = bars_from(0, [(1000, 1005, 960, 965), (965, 970, 900, 905), (905, 950, 902, 945), (945, 962, 940, 958),
                  (958, 960, 880, 885), (885, 890, 840, 850)])
z = m.zigzag(b, 40)
print("zigzag", z)
assert z[0] == (0, 1000)
assert (1 * H, 900) in z and (3 * H, 962) in z            # swing low, then swing high
assert z[-1] == (5 * H, 840) or z[-1] == (5 * H, 850)      # ends at the last extreme / last close
assert [p for _, p in z][1:3] == [900, 962]
# small noise below the threshold makes no vertices
flat = bars_from(0, [(100, 105, 98, 102), (102, 106, 99, 101), (101, 104, 97, 103)])
assert m.zigzag(flat, 40) == [(0, 100), (2 * H, 103)]

# ---- plan vs fact: FDAX-like day, session close 17:30 Berlin ----
B = ZoneInfo("Europe/Berlin")
t0 = int(datetime.datetime(2026, 11, 17, 9, 0, tzinfo=B).timestamp())
plan = {"symbol": "EUREX:FDAX1!", "adr": 200, "peak": 300, "points": [
    {"time": t0, "price": 1000, "name": "start"},
    {"time": t0 + 1 * H, "price": 960, "name": "POI-1"},
    {"time": t0 + 4 * H, "price": 1010, "name": "POI-2"},
    {"time": t0 + 7 * H, "price": 900, "name": "POI-3"}]}
rows = [(1000, 1004, 985, 990), (990, 992, 958, 962),      # POI-1 960 hit in hour 2 (1 h late vs plan t0+1h? planned bar is hour index 1)
        (962, 980, 955, 978), (978, 1001, 975, 999),       # POI-2 1010: closest high 1001 -> 9 away, tol = 10 -> "почти"
        (999, 1003, 970, 972), (972, 975, 940, 945),
        (945, 950, 925, 930), (930, 935, 915, 920), (920, 925, 912, 918)]   # POI-3 900 never reached (low 912 -> 12 away)
f = m.build_fact(plan, bars_from(t0, rows))
print([(r["name"], r["reached"], r.get("late_hours"), r.get("closest_distance")) for r in f["poi"]])
assert f["poi"][0]["reached"] == "да" and f["poi"][0]["late_hours"] == 0.0
assert f["poi"][1]["reached"] == "почти"
assert f["poi"][2]["reached"] == "нет" and f["poi"][2]["closest_distance"] == 12
assert f["reached"] == "2/3" and f["first_miss"] == "POI-3"
assert f["direction"] == {"plan": "вниз", "fact": "вниз", "match": True, "open": 1000, "close": 918, "move": -82}
assert f["range"]["high"] == 1004 and f["range"]["low"] == 912 and f["range"]["pct_adr"] == 46 and f["range"]["zone"] == "в пределах ADR"
assert f["window"][1] == int(datetime.datetime(2026, 11, 17, 17, 30, tzinfo=B).timestamp())
assert f["fact_points"][0] == {"time": t0, "price": 1000} and all(p["time"] % H == t0 % H for p in f["fact_points"])

# the "plan - fact" table draft: delta "0" where the thesis worked, a concrete difference where it did not
th = {t["thesis"]: t for t in f["theses_draft"]}
print([(t["thesis"], t["delta"], t["ok"]) for t in f["theses_draft"]])
assert th["Направление дня"]["delta"] == "0" and th["Направление дня"]["ok"]
assert th["POI-1"]["delta"] == "0" and th["POI-1"]["plan"].startswith("960 к ")
assert th["POI-2"]["delta"] == "0" and "почти" in th["POI-2"]["fact"]          # 1 hour early and 9 pts short: inside tolerance
assert th["POI-3"]["ok"] is False and th["POI-3"]["delta"] == "не дошла 12 п."
assert th["Размах сессии"]["delta"] == "0" and "55% ADR" in th["Размах сессии"]["plan"] and "46% ADR" in th["Размах сессии"]["fact"]
# a target hit 3 hours early with a long run past it is a difference
rows2 = [(1000, 1004, 985, 990), (990, 992, 940, 945), (945, 950, 925, 930), (930, 935, 880, 885)]
plan3 = dict(plan, points=[plan["points"][0], {"time": t0 + 4 * H, "price": 950, "name": "POI-1"}])
t3 = {t["thesis"]: t for t in m.build_fact(plan3, bars_from(t0, rows2))["theses_draft"]}
assert t3["POI-1"]["ok"] is False and "время -3 ч" in t3["POI-1"]["delta"] and "цена дальше на 70 п." in t3["POI-1"]["delta"], t3["POI-1"]

# order matters: a POI can only be reached after the previous one was
plan2 = dict(plan, points=[plan["points"][0], {"time": t0 + 2 * H, "price": 1003, "name": "POI-1"},
                           {"time": t0 + 5 * H, "price": 985, "name": "POI-2"}])
g = m.build_fact(plan2, bars_from(t0, rows))
assert g["poi"][0]["reached"] == "да" and g["poi"][0]["time"] == t0            # 1003 trades in the very first bar
assert g["poi"][1]["time"] == t0                                              # 985 is the low of that same bar

# range zones
big = dict(plan, adr=50, peak=80)
assert m.build_fact(big, bars_from(t0, rows))["range"]["zone"] == "сверх пика 5 сессий"
mid = dict(plan, adr=80, peak=100)
assert m.build_fact(mid, bars_from(t0, rows))["range"]["zone"] == "запас до пика"
# the rewound frame: the window fits to the right of the last candle, every plan and fact price is inside
fr = m.replay_frame(800, [[t0 - i * H, 1010, 990] for i in range(30)], [950, 1040], 7.5)
assert fr["ro"] == 16 and abs(fr["bs"] - 800 / (30 + 18)) < 0.01 and fr["lo"] < 950 and fr["hi"] > 1040 + 0.25 * 90, fr
# on M15 the same 7.5 hours are 30 bars, plus 12 bars for the POI labels
fr = m.replay_frame(800, [[t0 - i * 900, 1010, 990] for i in range(96)], [950, 1040], 7.5, bar_s=900)
assert fr["ro"] == 42 and abs(fr["bs"] - 800 / (96 + 44)) < 0.01, fr
print("all review checks passed")
