import sys
sys.path.insert(0, sys.argv[1])
import tv_adr_path as m

def run(pts, adr, peak, t_open, hi0=None, lo0=None):
    specs, rep = m.colour_path([{"time": t, "price": p} for t, p in pts], adr, peak, t_open, hi0, lo0)
    return [(s["color"], [(q["time"], q["price"]) for q in s["points"]], s["overrides"]["rightEnd"]) for s in specs], rep

# 1) FDAX 18.11 morning path: the last leg crosses 100% ADR at 26165-256=25909
sp, rep = run([(0, 26150), (10, 26165), (30, 26005), (60, 26085), (80, 25884)], 256, 423, 0)
print(1, [(c, [p for _, p in pts]) for c, pts, _ in sp])
assert [c for c, _, _ in sp] == ["green", "orange"] and sp[0][1][-1][1] == 25909 and sp[-1][2] == 1
assert all(o["lineStyle"] == 1 and o["lineWidth"] == 2 for o in [s["overrides"] for s in m.colour_path([{"time": 0, "price": 1}, {"time": 1, "price": 2}], 5, 6, 0)[0]])

# 2) all three colours on one leg: 500 pts down, adr 200, peak 300
sp, _ = run([(0, 1000), (100, 500)], 200, 300, 0)
print(2, [(c, [p for _, p in pts]) for c, pts, _ in sp])
assert [(c, pts[-1][1]) for c, pts, _ in sp] == [("green", 800), ("orange", 700), ("red", 500)]

# 3) a retrace inside an already over-extended range is green again; new extremes are red
sp, _ = run([(0, 1000), (10, 700), (20, 900), (30, 650)], 200, 250, 0)
print(3, [(c, [p for _, p in pts]) for c, pts, _ in sp])
assert [c for c, _, _ in sp] == ["green", "orange", "red", "green", "red"]

# 4) range already made in the session counts: 150 of 200 used -> only 50 pts of green left below the low
sp, _ = run([(100, 1000), (110, 800)], 200, 300, 0, hi0=1100, lo0=950)
print(4, [(c, [p for _, p in pts]) for c, pts, _ in sp])
assert [(c, pts[-1][1]) for c, pts, _ in sp] == [("green", 900), ("orange", 800)]

# 5) a pre-session leg does not eat the session budget: session opens at t=50 (price 900)
sp, rep = run([(0, 1000), (100, 800), (200, 650)], 200, 300, 50)
print(5, [(c, pts) for c, pts, _ in sp])
assert [(c, pts[-1][1]) for c, pts, _ in sp] == [("green", 700), ("orange", 650)]
assert rep[0]["section"] == 1 and rep[1]["section"] == 2 and rep[1]["range_after"] == 250

# 6) peak below ADR is clamped by the caller; equal -> no orange
sp, _ = run([(0, 1000), (10, 700)], 200, 200, 0)
assert [c for c, _, _ in sp] == ["green", "red"]

# 7) bar snapping (H1): boundaries move to the nearest bar but stay on the straight section
def runtf(pts, adr, peak, tf):
    specs, rep = m.colour_path([{"time": t, "price": p} for t, p in pts], adr, peak, 0, tf=tf)
    return [(s["color"], [(q["time"], q["price"]) for q in s["points"]]) for s in specs], rep
sp, rep = runtf([(0, 1000), (7200, 500)], 200, 300, 3600)      # exact cuts at t=2880 and 4320 -> both snap to 3600
print(7, sp)
assert sp == [("green", [(0, 1000.0), (3600, 750.0)]), ("red", [(3600, 750.0), (7200, 500.0)])]
assert rep[0]["colors"] == [["green", 1000.0, 800.0], ["orange", 800.0, 700.0], ["red", 700.0, 500.0]]   # report keeps exact prices
sp, _ = runtf([(0, 1000), (3600, 500)], 200, 300, 3600)        # one-bar section: colour of its end
assert sp == [("red", [(0, 1000.0), (3600, 500.0)])]
sp, _ = runtf([(0, 26150), (3600, 26165), (10800, 26005), (21600, 26085), (28800, 25884)], 256, 423, 3600)
print(8, sp)
assert sp[-1][0] == "orange" and sp[-1][1][0][0] == 25200 and abs(sp[-1][1][0][1] - 25984.5) < 0.01
for c, p in sp:
    for (t, _) in p: assert t % 3600 == 0
print("all checks passed")
