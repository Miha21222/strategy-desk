"""Checks of tv_m15.py on synthetic M15 bars (no TradingView).   usage: <venv python> -B test_m15.py"""
import sys, os, json, io, subprocess, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import tv_m15 as m

T0 = 1_797_000_000 // 900 * 900
B = 900


def bars(hl):
    """[(high, low), ...] -> (t, open, high, low, close) on the M15 grid."""
    return [(T0 + i * B, (h + l) / 2, h, l, (h + l) / 2) for i, (h, l) in enumerate(hl)]


# 1) a FVG- (bar 1 low 100, bar 3 high 90) that nothing has touched, then price falls away
down = bars([(110, 100), (101, 89), (90, 80), (89, 78), (88, 77), (88, 76), (87, 75)])
z = m.find_fvgs(down)
assert len(z) == 1 and z[0]["code"] == "M15 FVG-" and (z[0]["bottom"], z[0]["top"]) == (90, 100), z
assert z[0]["open"] == 90 and z[0]["ff"] == 100 and z[0]["mid"] == 95 and z[0]["left"] == 10 and not z[0]["tested"]
assert z[0]["t1"] == T0 and z[0]["t3"] == T0 + 2 * B

# 2) a later bar that goes halfway in leaves only the upper part; a bar through the top fills the zone
half = down + bars([(96, 85)])[:1]
half[-1] = (T0 + 7 * B,) + half[-1][1:]
z = m.find_fvgs(half)
assert z[0]["open"] == 96 and z[0]["left"] == 4 and z[0]["tested"], z
full = down + [(T0 + 7 * B, 90, 100.5, 85, 90)]
assert m.find_fvgs(full) == []

# 3) `now` cuts the bars that are not closed yet: the bar that fills the zone opens at `now`
assert len(m.find_fvgs(full, now=T0 + 7 * B)) == 1

# 4) FVG+ mirror
up = bars([(100, 90), (112, 99), (120, 110), (121, 111), (122, 112), (123, 112), (124, 113)])
z = m.find_fvgs(up)
assert z[0]["code"] == "M15 FVG+" and z[0]["open"] == 110 and z[0]["ff"] == 100 and z[0]["side"] == 1

# 5) swings: a high with two lower highs on each side that nothing took; a taken high is gone
sw = bars([(100, 95), (104, 98), (110, 103), (106, 100), (103, 97), (101, 95), (102, 96)])
s = m.find_swings(sw)
assert [(x["kind"], x["price"]) for x in s if x["kind"] == "high"] == [("high", 110)], s
assert not [x for x in m.find_swings(sw + [(T0 + 7 * B, 105, 111, 104, 110)]) if x["price"] == 110]

# 6) scan. ADR 100: the FVG- 90-100 is 10% of ADR -> strong. Path: start 70 -> up to 120 -> down to 60.
adr = 100.0
now = T0 + 7 * B
pts = [{"time": now, "price": 70, "name": "start"}, {"time": now + 8 * B, "price": 120, "name": "POI-1"},
       {"time": now + 20 * B + 400, "price": 60, "name": "POI-2"}]
r = m.scan(down, pts, adr)
s1, s2 = r["sections"]
it = [x for x in s1["items"] if x["code"] == "M15 FVG-"][0]
assert it["role"] == "through" and it["weight"] == "strong" and it["label"] == "Open M15 FVG-", it
# the ready point sits on the straight section at the Open mark (90), on an M15 bar: 40% of the way from 70 to 120
assert it["point"]["price"] == 90 and it["point"]["time"] == m.snap(now + 0.4 * 8 * B) and it["point"]["time"] % B == 0
assert s1["change"] and r["sections_to_change"] == [1]
# section 1 has passed the zone, so it is filled for section 2
assert not [x for x in s2["items"] if x["code"] == "M15 FVG-"]
assert r["points_m15"][2]["time"] % B == 0 and r["points_m15"][2]["time"] == m.snap(pts[2]["time"])

# 7) the section ends inside the zone -> role end, the nearest mark is offered (0.5 = 95)
r = m.scan(down, [pts[0], {"time": now + 8 * B, "price": 94, "name": "POI-1"}], adr)
it = r["sections"][0]["items"][0]
assert it["role"] == "end" and it["label"] == "0.5 M15 FVG-" and it["point"]["price"] == 95, it
# the section stops 2 points before the zone (NEAR = 3% ADR = 3) -> beyond, the Open mark
r = m.scan(down, [pts[0], {"time": now + 8 * B, "price": 88, "name": "POI-1"}], adr)
it = r["sections"][0]["items"][0]
assert it["role"] == "beyond" and it["point"]["price"] == 90, it
# the section stops far before the zone -> nothing
assert m.scan(down, [pts[0], {"time": now + 8 * B, "price": 80}], adr)["sections"][0]["items"] == []
# a zone against the path only: the FVG- does not stand in the way of a section that goes down
assert m.scan(down, [{"time": now, "price": 105}, {"time": now + 4 * B, "price": 85}], adr)["sections"][0]["items"] == []

# 8) weights by the part that is left: 10 of ADR 100 strong, of ADR 250 weak (4%), of ADR 400 dropped (2.5%)
assert m.scan(down, pts, 250.0)["sections"][0]["items"][0]["weight"] == "weak"
r = m.scan(down, pts, 250.0)
assert not r["sections"][0]["change"]
r = m.scan(down, pts, 400.0)
assert r["zones"] == [] and r["zones_dropped_small"] == 1

# 9) swings on the path: the high 110 is taken by a section that goes up to 120 and is 2 points beyond one that stops at 108
r = m.scan(sw, [{"time": now, "price": 100}, {"time": now + 4 * B, "price": 120}], adr)
assert [(x["role"], x["price"]) for x in r["sections"][0]["items"] if x["code"] == "IDM M15"] == [("on_path", 110)]
r = m.scan(sw, [{"time": now, "price": 100}, {"time": now + 4 * B, "price": 108}], adr)
x = [x for x in r["sections"][0]["items"] if x["code"] == "IDM M15"][0]
assert x["role"] == "beyond" and x["point"]["price"] == 110 and r["sections"][0]["change"]

# 10) the command line: ISO bars as tv_session_ohlcv gives them; bars of another timeframe are refused
import datetime
iso = [[datetime.datetime.fromtimestamp(b[0], datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S"), *b[1:], 100] for b in down]
d = tempfile.mkdtemp()
io.open(os.path.join(d, "b.json"), "w").write(json.dumps({"bars": iso}))
io.open(os.path.join(d, "p.json"), "w").write(json.dumps(pts))
run = lambda *a: subprocess.run([sys.executable, "-B", os.path.join(HERE, "tv_m15.py"), *a], capture_output=True, text=True, encoding="utf-8")
p = run("scan", "--bars", os.path.join(d, "b.json"), "--points", os.path.join(d, "p.json"), "--adr", "100", "--out", os.path.join(d, "o.json"))
assert p.returncode == 0, p.stderr
assert json.load(io.open(os.path.join(d, "o.json"), encoding="utf-8"))["sections_to_change"] == [1]
io.open(os.path.join(d, "h.json"), "w").write(json.dumps([[b[0] * 4, *b[1:]] for b in down]))
p = run("scan", "--bars", os.path.join(d, "h.json"), "--points", os.path.join(d, "p.json"), "--adr", "100")
assert p.returncode != 0 and "not M15" in p.stderr
p = run("snap", os.path.join(d, "p.json"))
assert all(x["time"] % B == 0 for x in json.loads(p.stdout))
print("all m15 checks passed")
