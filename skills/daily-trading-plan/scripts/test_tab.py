"""Logic checks for tv_tab.py without TradingView.   usage: python -B test_tab.py <scripts folder>"""
import sys
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else ".")
from tv_tab import pick, chart_index, group_of, full_symbol, sym_arg, strip_sym, DEFAULT as CFG
import tv_tab, json, os, tempfile

# a computer whose agent tabs are two layouts and show delayed CME_MINI_DL symbols (laptop, 08.12.2026)
_two = os.path.join(tempfile.gettempdir(), "tv_tabs_two_layouts_test.json")
json.dump({"layout_id": "", "layout_name": "", "tabs": {
    "eu": {"color": "blue", "layout_id": "EUxxxxxx", "layout_name": "Europe", "symbols": ["EUREX:FDAX1!", "EUREX:FESX1!"]},
    "us": {"color": "red", "layout_id": "USxxxxxx", "layout_name": "US", "symbols": ["CME_MINI_DL:ES1!", "CME_MINI_DL:NQ1!"]}}},
    open(_two, "w", encoding="utf-8"))
tv_tab.CONFIG = _two
_c = tv_tab.config()
assert full_symbol("ES") == "CME_MINI_DL:ES1!" and full_symbol("fdax") == "EUREX:FDAX1!"
_t = [{"layout": "EUxxxxxx", "name": "Europe", "charts": [{"symbol": "EUREX:FDAX1!"}, {"symbol": "EUREX:FESX1!"}]},
      {"layout": "MINE", "name": "Mine", "charts": [{"symbol": "CME_MINI_DL:ES1!"}, {"symbol": "CME_MINI_DL:NQ1!"}]},
      {"layout": "USxxxxxx", "name": "US", "charts": [{"symbol": "CME_MINI_DL:ES1!"}, {"symbol": "CME_MINI_DL:NQ1!"}]}]
assert pick(_t, "us", _c) == (2, None) and pick(_t, "eu", _c) == (0, None)
assert chart_index(_t[2], "NQ") == 1
tv_tab.CONFIG = os.path.join(tempfile.gettempdir(), "no_such_tv_tabs.json")  # the checks below use DEFAULT, not this computer's file


def tab(layout, name, *syms):
    return {"layout": layout, "name": name, "charts": [{"symbol": s, "resolution": "5"} for s in syms]}


EU = tab("f1tl31wu", "INDEX", "EUREX:FDAX1!", "EUREX:FESX1!")
US = tab("f1tl31wu", "INDEX", "CME_MINI:ES1!", "CME_MINI:NQ1!")
MINE_ES = tab("46G6iZOU", "Unnamed", "CME_MINI:ES1!", "CME_MINI:NQ1!")     # Michael's own ES tab: same symbols, another layout
GOLD = tab("AbHTmSAR", "METALS", "COMEX:GC1!")

# the tabs as they stood on 23.11.2026: Michael's ES tab must never be taken, even though it shows ES and NQ
tabs = [MINE_ES, EU, US, GOLD]
assert pick(tabs, "eu", CFG) == (1, None)
assert pick(tabs, "us", CFG) == (2, None)
# order does not matter
assert pick([US, GOLD, EU, MINE_ES], "eu", CFG)[0] == 2
# only Michael's tabs are open -> nothing is used, never a fallback
i, why = pick([MINE_ES, GOLD], "us", CFG)
assert i is None and "no tab with the layout" in why
# the red tab is closed: the blue one must not be taken for US work
i, why = pick([MINE_ES, EU], "us", CFG)
assert i is None and "missing" in why, why
# both agent tabs show the same pair after a restart: the tab that shows the wanted pair is used, with a warning
i, why = pick([EU, tab("f1tl31wu", "INDEX", "EUREX:FDAX1!", "EUREX:FESX1!")], "eu", CFG)
assert i == 0 and "2 tabs" in why
# an agent tab with foreign symbols is reported, not silently repurposed
i, why = pick([tab("f1tl31wu", "INDEX", "COMEX:GC1!", "CAPITALCOM:DXY"), EU], "us", CFG)
assert i is None and "put these symbols" in why, why
# a renamed copy of the layout still counts by name
assert pick([tab("zzzzzzzz", "INDEX", "CME_MINI:ES1!", "CME_MINI:NQ1!")], "us", CFG)[0] == 0

assert chart_index(EU, "FDAX") == 0 and chart_index(EU, "FESX") == 1 and chart_index(EU, "EUREX:FESX1!") == 1
assert chart_index(US, "NQ") == 1 and chart_index(US, "nq1!") == 1 and chart_index(EU, "ES") is None
assert group_of("FESX", CFG) == "eu" and group_of("CME_MINI:NQ1!", CFG) == "us" and group_of("us", CFG) == "us"
assert full_symbol("ES1!") == "CME_MINI:ES1!" and full_symbol("fdax") == "EUREX:FDAX1!" and full_symbol("COMEX:GC1!") == "COMEX:GC1!"
try:
    group_of("GC1!", CFG); raise AssertionError("gold must be refused")
except SystemExit:
    pass
assert sym_arg(["x", "--sym", "NQ"]) == "NQ" and sym_arg(["x"], "EUREX:FDAX1!") == "EUREX:FDAX1!"
try:
    sym_arg(["x"]); raise AssertionError("an instrument is required")
except SystemExit:
    pass
assert strip_sym(["a", "create", "--sym", "ES", "f.json"]) == ["a", "create", "f.json"]
print("all tab checks passed")


# ---------- 17.12.2026 (laptop): border grey off by one, crop by geometry scaled from the picture, strip title = any symbol ----------
from PIL import Image as _I, ImageDraw as _D
_im = _I.new("RGB", (1200, 600), (19, 23, 34)); _d = _D.Draw(_im)
for _y in (40, 560):
    _d.line([(0, _y), (1199, _y)], fill=(33, 33, 33))
for _x in (10, 600, 1190):
    _d.line([(_x, 40), (_x, 560)], fill=(33, 33, 33))
_b = tv_tab.chart_boxes(_im, 2)
assert _b and len(_b) == 2 and _b[0][0] == 11 and _b[1][2] == 1190, _b
_g = tv_tab.geometry_boxes([[56, 40, 566, 700], [626, 40, 777, 700]], (2314, 1400))
assert _g[0][0] >= 0 and _g[1][2] <= 2314 and _g[0][2] <= _g[1][0] + 12, _g
assert abs((_g[0][2] - _g[0][0]) / 566 - 2314 / 1367) < 0.01, _g
_cfg = {"layout_name": "", "tabs": {"eu": {"layout_name": "EU", "symbols": ["EUREX:FDAX1!", "EUREX:FESX1!"]},
                                   "us": {"layout_name": "US", "symbols": ["CME_MINI_DL:ES1!", "CME_MINI_DL:NQ1!"]}}}
assert tv_tab.strip_group("FESX1!", _cfg) == "eu" and tv_tab.strip_group("NQ1! 25000", _cfg) == "us" and tv_tab.strip_group("BTCUSD", _cfg) is None
assert tv_tab.MIN_PANE <= 566
print("tab checks of 17.12 passed")
