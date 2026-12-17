"""Logic checks for tv_frame.py without TradingView.   usage: python -B test_frame.py <scripts folder>"""
import sys
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else ".")
from tv_frame import wrap_text, layout, fit_future, FRAME, TABLE_W, CHAR_W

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
print("all frame checks passed")
