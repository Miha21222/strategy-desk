"""Logic checks for tv_guard.py without a chart.   usage: python -B test_guard.py <scripts folder>"""
import sys
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else ".")
from tv_guard import diff_state, is_quiet

base = {"layout": "/chart/A/", "active": 0, "focus": True,
        "charts": [{"symbol": "EUREX:FDAX1!", "resolution": "5"}, {"symbol": "CME_MINI:NQ1!", "resolution": "5"}]}


def mod(**kw):
    s = {"layout": base["layout"], "active": base["active"], "focus": base["focus"], "charts": [dict(c) for c in base["charts"]]}
    for k, v in kw.items():
        if k.startswith("sym"):
            s["charts"][int(k[3:])]["symbol"] = v
        elif k.startswith("tf"):
            s["charts"][int(k[2:])]["resolution"] = v
        else:
            s[k] = v
    return s


# same state, focus and timestamps do not count
assert diff_state(base, mod()) == []
assert diff_state(base, mod(focus=False, at="x")) == []
# the morning of 23.11.2026: main chart went to 1D, lower chart NQ -> FESX, then H4 and became active
assert diff_state(base, mod(tf0="1D")) == ["chart 0 timeframe 5 -> 1D"]
d = diff_state(base, mod(tf0="1D", sym1="EUREX:FESX1!", tf1="240", active=1))
assert len(d) == 4 and d[-1] == "active chart 0 -> 1", d
assert diff_state(base, mod(layout="/chart/B/"))[0].startswith("layout ")
one = mod(); one["charts"] = one["charts"][:1]
assert diff_state(base, one) == ["charts in layout 2 -> 1"]
# numeric and string timeframes are the same thing
assert diff_state(mod(tf0=60), mod(tf0="60")) == []

# quiet = the last `stable` polls brought no change
a, b = mod(), mod(tf0="1D")
assert not is_quiet([a], 2)
assert not is_quiet([a, a], 2)
assert is_quiet([a, a, a], 2)
assert not is_quiet([a, a, b], 2)
assert not is_quiet([a, b, b], 2)
assert is_quiet([a, b, b, b], 2)
assert is_quiet([a, b, b], 1)
assert not is_quiet([a, a, a], 0)
print("all guard checks passed")
