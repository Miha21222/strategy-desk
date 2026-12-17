"""Checks of tv_smt.py logic without a chart:  python -B test_smt.py <scripts folder>"""
import sys, datetime
from zoneinfo import ZoneInfo
sys.path.insert(0, sys.argv[1])
import tv_smt as m

def bar(tz, y, mo, d, hh, mm, h, l, c=None):
    t = int(datetime.datetime(y, mo, d, hh, mm, tzinfo=ZoneInfo(tz)).timestamp())
    mid = (h + l) / 2
    return [t, mid, h, l, mid if c is None else c]

def lv(out, name):
    return next(x for x in out["levels"] if x["name"] == name)

# ---------- Europe (FDAX / FESX), today = Wed 18.11.2026 ----------
B = "Europe/Berlin"
def europe(today_session_high, last_close):
    bars = []
    for d, h, l in ((9, 70, 50), (10, 80, 60), (11, 100, 70), (12, 90, 65), (13, 85, 60)):   # previous week: PWH 100, PWL 50
        bars.append(bar(B, 2026, 11, d, 10, 0, h, l))
    bars.append(bar(B, 2026, 11, 16, 10, 0, 90, 60))                     # Mon: D-2
    bars.append(bar(B, 2026, 11, 17, 10, 0, 95, 55, c=75))               # Tue: yesterday, sweeps both sides of Mon
    bars.append(bar(B, 2026, 11, 18, 7, 0, 80, 70))                      # today pre-XETRA
    bars.append(bar(B, 2026, 11, 18, 10, 0, today_session_high, 75, c=last_close))   # today session
    now = int(datetime.datetime(2026, 11, 18, 11, 0, tzinfo=ZoneInfo(B)).timestamp())
    return bars, now

bars, now = europe(96, 90)
a = m.compute_levels("EUREX:FDAX1!", bars, now, 1800)
assert a["trading_day"] == "2026-11-18"
assert (lv(a, "PDH")["price"], lv(a, "PDH")["swept"]) == (95, True)
assert (lv(a, "PDL")["price"], lv(a, "PDL")["swept"]) == (55, False)
assert lv(a, "D-2 H")["swept"] and lv(a, "D-2 L")["swept"]
assert (lv(a, "PWH")["price"], lv(a, "PWH")["swept"]) == (100, False)
assert (lv(a, "PWL")["price"], lv(a, "PWL")["swept"]) == (50, False)
assert (lv(a, "PRE H")["price"], lv(a, "PRE H")["swept"]) == (80, True)
assert (lv(a, "PRE L")["price"], lv(a, "PRE L")["swept"]) == (70, False)
assert a["perf"]["prev_close"] == 75 and a["perf"]["from_prev_close_pct"] == 20.0

bars, now = europe(94, 76)                                               # the pair instrument fails to take PDH
b = m.compute_levels("EUREX:FESX1!", bars, now, 1800)
assert lv(b, "PDH")["swept"] is False
c = m.compare(a, b)
assert c["pair"] == ["FDAX1!", "FESX1!"]
assert c["smt"] == ["PDH: FDAX1! снял, FESX1! нет"], c["smt"]
assert next(r for r in c["rows"] if r["level"] == "PWH")["verdict"] == "оба не сняли"
assert next(r for r in c["rows"] if r["level"] == "D-2 H")["verdict"] == "оба сняли"
assert c["priority"]["long"] == "FDAX1!" and c["priority"]["short"] == "FESX1!"

# before the session opens the PRE levels are not checked yet -> no verdict
bars, now = europe(96, 90); bars = bars[:-1]
now = int(datetime.datetime(2026, 11, 18, 8, 30, tzinfo=ZoneInfo(B)).timestamp())
p = m.compute_levels("EUREX:FDAX1!", bars, now, 1800)
assert lv(p, "PRE H")["checked"] is False and lv(p, "PDH")["swept"] is False

# PRE H / PRE L take the evening after the previous XETRA close too (the indicator's ETH), not only today's morning
bars, now = europe(96, 90)
bars.insert(-2, bar(B, 2026, 11, 17, 20, 0, 82, 62, c=75))               # Tue evening, after the close
e = m.compute_levels("EUREX:FDAX1!", sorted(bars), now, 1800)
assert (lv(e, "PRE H")["price"], lv(e, "PRE L")["price"]) == (82, 62), (lv(e, "PRE H"), lv(e, "PRE L"))
assert lv(e, "PRE H")["swept"] is True and lv(e, "PRE L")["swept"] is False
assert next(r for r in m.compare(p, p)["rows"] if r["level"] == "PRE H")["verdict"].startswith("ещё не проверялся")

# ---------- US (ES / NQ): trading day starts 18:00 New York of the previous calendar day ----------
N = "America/New_York"
bars = [bar(N, 2026, 11, 13, 10, 0, 105, 95),                             # Fri (previous week)
        bar(N, 2026, 11, 15, 20, 0, 101, 99), bar(N, 2026, 11, 16, 10, 0, 108, 98),   # Mon trading day (starts Sun 18:00)
        bar(N, 2026, 11, 16, 20, 0, 106, 102), bar(N, 2026, 11, 17, 10, 0, 109, 97, c=103),  # Tue trading day
        bar(N, 2026, 11, 17, 20, 0, 110, 100),                            # Wed trading day: Asia
        bar(N, 2026, 11, 18, 5, 0, 112, 104),                             # London
        bar(N, 2026, 11, 18, 10, 0, 111, 99, c=105)]                      # RTH
now = int(datetime.datetime(2026, 11, 18, 11, 0, tzinfo=ZoneInfo(N)).timestamp())
u = m.compute_levels("CME_MINI:ES1!", bars, now, 1800)
assert u["trading_day"] == "2026-11-18"
assert (lv(u, "PDH")["price"], lv(u, "PDL")["price"]) == (109, 97)        # Tue trading day incl. Mon evening
assert lv(u, "PDH")["swept"] is True and lv(u, "PDL")["swept"] is False
assert (lv(u, "ASIA H")["price"], lv(u, "ASIA H")["swept"]) == (110, True)   # taken by London
assert (lv(u, "ASIA L")["price"], lv(u, "ASIA L")["swept"]) == (100, True)   # taken by RTH
assert (lv(u, "LONDON H")["price"], lv(u, "LONDON H")["swept"]) == (112, False)
assert (lv(u, "LONDON L")["price"], lv(u, "LONDON L")["swept"]) == (104, True)
assert (lv(u, "ETH H")["swept"], lv(u, "ETH L")["swept"]) == (False, True)
assert lv(u, "PWH")["price"] == 105 and "note" in lv(u, "PWH")            # only one day of the previous week loaded
assert lv(u, "D-2 H")["price"] == 108 and lv(u, "D-2 H")["swept"] is True
print("all smt checks passed")
