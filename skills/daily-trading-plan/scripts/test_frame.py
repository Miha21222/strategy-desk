"""Logic checks for tv_frame.py without TradingView.   usage: python -B test_frame.py <scripts folder>"""
import sys
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else ".")
from tv_frame import wrap_text, layout, fit_future, place_labels, FRAME, TABLE_W, CHAR_W, NOTE_H, LABEL_GAP, LINE_H

# wrapping: every line fits, continuation lines are indented, line order is kept
text = "POI-1 - pre-market: " + "слово " * 40 + "\nPOI-2 - короткая строка\nОтмена: " + "цена " * 30
lines = wrap_text(text, 57)
assert all(len(l) <= 57 for l in lines), max(len(l) for l in lines)
assert lines[0].startswith("POI-1 - ") and lines[1].startswith("   ")
i2 = next(i for i, l in enumerate(lines) if l.startswith("POI-2"))
i3 = next(i for i, l in enumerate(lines) if l.startswith("Отмена"))
assert 1 < i2 < i3 and wrap_text("", 50) == [""]

# layout: the candles and the plan stay below the text band, the band is inside the pane
bars = [[1000 + 3600 * i, 7200 + i, 7100 + i] for i in range(46)]          # highs up to 7245, lows from 7100
fr = layout(858, 795, bars, [7116, 7067.25, 7216.75], [7052.5, 7216.75], 21, 12, 12)
assert abs(fr["bs"] - 858 / 58) < 1e-9 and fr["ro"] == 12
top_of_content = 7245 + (7245 - 7052.5) * 0.06
band_bottom_price = fr["hi"] - (fr["hi"] - fr["lo"]) * (fr["band_px"] / 795)
assert band_bottom_price >= top_of_content - 1e-6, (band_bottom_price, top_of_content)
assert fr["lo"] < 7052.5 and fr["hi"] > band_bottom_price > 7245
assert fr["lo"] < fr["anchor_price"] < fr["hi"] and (fr["hi"] - fr["anchor_price"]) / (fr["hi"] - fr["lo"]) < 0.05
# more lines -> a taller band -> a wider price range, but the band never takes more than 60% of the pane
fr2 = layout(630, 795, bars, [7116], [], 29, 12, 12)
assert fr2["hi"] > fr["hi"] and fr2["band_share"] <= 0.6
fr3 = layout(630, 795, bars, [7116], [], 80, 12, 12)
assert fr3["band_share"] == 0.6
# the text width leaves room for the ADR table
assert int((858 - TABLE_W) / (10 * CHAR_W)) == 112 and int((630 - TABLE_W) / (10 * CHAR_W)) == 72
# room on the right: on M15 a point 10 hours after the last bar needs 40 bars + 1, on H1 the same point needs 11
last = 1_000_000
assert fit_future(858, 72, last, [(last + 36000, "", 0)], 16, 96, 900) == 41
assert fit_future(858, 46, last, [(last + 36000, "", 0)], 16, 40, 3600) == 16
# a label grows the room and the cap holds
n = fit_future(858, 72, last, [(last + 36000, "POI-3 (0.5 M15 FVG-)", 14)], 40, 96, 900)
assert 41 < n <= 96 and fit_future(858, 72, last, [(last + 900 * 500, "", 0)], 40, 96, 900) == 96
assert FRAME["15"][0] == 72 and FRAME["60"] == (46, 16, 40)
# a free band at the bottom: the lowest price of the content stays above the note of the IB indicator
note_top_price = fr["lo"] + (fr["hi"] - fr["lo"]) * (NOTE_H / 795)
assert note_top_price <= 7052.5 - (7245 - 7052.5) * 0.06 + 1e-6, note_top_price
# POI labels go next to their own points: one bar to the right, above a high of the path and below a low
pts = [{"time": 9000, "price": 100}, {"time": 18000, "price": 120}, {"time": 27000, "price": 90}, {"time": 36000, "price": 110}]
lab = [{"shape": "text", "text": "POI-2 (Open M15 FVG+)", "points": [{"time": 0, "price": 0}]},
       {"shape": "text", "text": "POI-1 (PRE H)", "points": [{"time": 0, "price": 0}], "overrides": {"fontsize": 14}},
       {"shape": "text", "text": "POI-3 (TARGET)", "points": [{"time": 0, "price": 0}]},
       {"shape": "text", "text": "POI-9 (нет такой точки)", "points": [{"time": 5, "price": 5}]}]
assert place_labels(lab, pts, 900, 800, 0.0, 400.0) == 3              # 0.5 price per px
assert lab[1]["points"] == [{"time": 18900, "price": round(120 + (LABEL_GAP + 14 * LINE_H) * 0.5, 2)}]     # a high: above
assert lab[0]["points"] == [{"time": 27900, "price": 90 - LABEL_GAP * 0.5}]                              # a low: below
assert lab[2]["points"][0]["time"] == 36900 and lab[2]["points"][0]["price"] > 110                          # the last point, up
assert lab[3]["points"] == [{"time": 5, "price": 5}]

# 17.12.2026: the label keeps off the border of its own zone, the path and other labels
pts = [{"time": 0, "price": 100}, {"time": 9000, "price": 90}, {"time": 18000, "price": 120}]
zone = [{"shape": "rectangle", "text": "M15 FVG+", "points": [{"time": 0, "price": 90}, {"time": 900, "price": 86}]}]
lab = [{"shape": "text", "text": "POI-1 (M15 FVG+)", "points": [{"time": 0, "price": 0}], "overrides": {"fontsize": 14}},
       {"shape": "text", "text": "POI-2 (TARGET)", "points": [{"time": 0, "price": 0}], "overrides": {"fontsize": 14}}]
frm = {"bs": 12.0, "t0": 0, "pane_w": 600.0, "top_px": 100}
assert place_labels(lab, pts, 900, 800, 0.0, 400.0, frm, zone) == 2
from tv_frame import label_obstacles, _hits
xo = lambda t: t / 900 * 12.0; yo = lambda pr: (400.0 - pr) / 0.5
obs = label_obstacles(zone, pts, xo, yo, 600.0)
for l in lab:
    x0, y0 = xo(l["points"][0]["time"]), yo(l["points"][0]["price"])
    box = (x0, y0, x0 + len(l["text"]) * 14 * CHAR_W, y0 + 14 * LINE_H)
    assert _hits(box, obs) == 0, (l["text"], box)
    assert 0 <= box[0] and box[2] <= 600 and box[1] >= 100
assert abs(yo(lab[0]["points"][0]["price"]) - yo(90)) < 80                 # still next to its point
print("all frame checks passed")
