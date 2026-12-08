"""Run JavaScript in the agent's own TradingView tab (skill daily-trading-plan).
usage: tv_key.py eval "<js>" --sym FDAX | FESX | ES | NQ       CHART in the js = the chart of that instrument
Hotkeys, the mouse wheel and CDP screenshots are gone on purpose: they need the tab in front, and the tab in front is
Michael's. Use tv_tab.py instead: `tv_tab.py reset SYM` (was alt+r), `tv_tab.py tf SYM 60`, `tv_tab.py shot SYM out.png --pane`;
zoom with CHART.getTimeScale().setBarSpacing(...) / setRightOffset(...).
"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tv_tab

a = tv_tab.strip_sym(sys.argv)[1:]
if len(a) == 2 and a[0] == "eval":
    with tv_tab.open_chart(tv_tab.sym_arg()) as (page, chart, info):
        print(page.eval(a[1].replace("CHART", chart), await_promise=True))
else:
    raise SystemExit(__doc__)
