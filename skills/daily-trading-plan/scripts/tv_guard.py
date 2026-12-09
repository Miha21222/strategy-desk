"""Is the agent's TradingView tab free, or is Michael working in it right now? (skill daily-trading-plan, section 2)

The analysis runs only in the agent's own tabs (tv_tab.py). Michael can still open one of them and switch something
there; then the run must step back instead of fighting him for the chart.

usage (tradingview-mcp venv python, -B); --sym FDAX | FESX | ES | NQ (or eu | us) is required and picks the tab:
  tv_guard.py save  --sym X
        -> remember the current state of that tab as "ours". Call it right after every own change of timeframe.
  tv_guard.py check --sym X
        -> exit 0 and "free" when the tab still looks the way we left it; exit 3 and "busy: <what changed>"
           when somebody else changed it; exit 2 when nothing was saved yet.
  tv_guard.py wait  --sym X [--minutes 7] [--every 140] [--stable 2]
        -> poll the tab; "free" (exit 0) once nothing changed for `stable` polls in a row, and that state is
           saved as "ours"; "still busy" (exit 3) when the time is over. Nothing on the chart is touched.
  common: [--state <file>]   default %USERPROFILE%\\.tvmcp\\tda\\tv_guard_state_<eu|us>.json

Only symbols, timeframes, the active chart index and the layout are compared: scrolling and zooming are not.
"""
import sys, json, time, os

sys.path.insert(0, next((p for p in (os.environ.get("TVMCP_SRC", ""), os.path.expanduser(r"~\AppData\Local\tradingview-mcp\src"), os.path.expanduser(r"~\Projects\tradingview-mcp\src")) if p and os.path.isdir(p)), ""))  # tvmcp sources: TVMCP_SRC, then the usual install folders
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tv_tab
STATE = os.path.join(os.path.expanduser("~"), ".tvmcp", "tda", "tv_guard_state_%s.json")      # one state file per agent tab (eu / us)

READ_JS = """
(() => {
  const A = window.TradingViewApi, charts = [];
  for (let i = 0; i < A.chartsCount(); i++) { const c = A.chart(i); charts.push({symbol: c.symbol(), resolution: c.resolution()}); }
  return JSON.stringify({layout: location.pathname, active: A.activeChartIndex(), charts,
                         focus: document.hasFocus(), visible: document.visibilityState});
})()
"""


def diff_state(a, b):
    """What differs between two states, as short human-readable strings. Empty list = same."""
    out = []
    if a.get("layout") != b.get("layout"):
        out.append(f"layout {a.get('layout')} -> {b.get('layout')}")
    ca, cb = a.get("charts") or [], b.get("charts") or []
    if len(ca) != len(cb):
        out.append(f"charts in layout {len(ca)} -> {len(cb)}")
    for i, (x, y) in enumerate(zip(ca, cb)):
        if x.get("symbol") != y.get("symbol"):
            out.append(f"chart {i} symbol {x.get('symbol')} -> {y.get('symbol')}")
        if str(x.get("resolution")) != str(y.get("resolution")):
            out.append(f"chart {i} timeframe {x.get('resolution')} -> {y.get('resolution')}")
    if a.get("active") != b.get("active"):
        out.append(f"active chart {a.get('active')} -> {b.get('active')}")
    return out


def is_quiet(reads, stable):
    """True when the last `stable` polls brought no change, i.e. the last stable+1 reads are identical."""
    if stable < 1 or len(reads) < stable + 1:
        return False
    tail = reads[-(stable + 1):]
    return all(not diff_state(tail[i], tail[i + 1]) for i in range(stable))


def read_state(key):
    """State of the agent tab of a group or an instrument: its charts, active chart and layout."""
    with tv_tab.open_tab(key) as (page, info):
        st = {"layout": info["layout"], "active": info["active"], "charts": info["charts"], "focus": info["focus"], "group": info["group"]}
    st["at"] = time.strftime("%Y-%m-%d %H:%M:%S")
    return st


def brief(st):
    charts = " | ".join(f"{c['symbol']} {c['resolution']}" for c in st.get("charts", []))
    return f"{st.get('at', '')[11:]} active={st.get('active')} {charts} focus={st.get('focus')}"


def opt(args, name, default, cast=str):
    return cast(args[args.index(name) + 1]) if name in args else default


def main():
    args = sys.argv[1:]
    if not args or args[0] not in ("save", "check", "wait"):
        raise SystemExit(__doc__)
    key = tv_tab.sym_arg(args)
    state_file = opt(args, "--state", STATE % tv_tab.group_of(key))
    if args[0] == "save":
        st = read_state(key)
        os.makedirs(os.path.dirname(state_file), exist_ok=True)
        json.dump(st, open(state_file, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
        print("saved:", brief(st)); return
    if args[0] == "check":
        if not os.path.exists(state_file):
            print("no saved state; run `tv_guard.py save` first"); sys.exit(2)
        ours, now = json.load(open(state_file, encoding="utf-8")), read_state(key)
        d = diff_state(ours, now)
        if d:
            print("busy:", "; ".join(d), "| now:", brief(now)); sys.exit(3)
        print("free:", brief(now)); return
    minutes, every, stable = opt(args, "--minutes", 7.0, float), opt(args, "--every", 140.0, float), opt(args, "--stable", 2, int)
    deadline, reads = time.time() + minutes * 60, []
    while True:
        reads.append(read_state(key))
        change = diff_state(reads[-2], reads[-1]) if len(reads) > 1 else []
        print(brief(reads[-1]), ("changed: " + "; ".join(change)) if change else "", flush=True)
        if is_quiet(reads, stable):
            json.dump(reads[-1], open(state_file, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
            print(f"free: nothing changed for {stable} polls ({int(stable * every)} s); this state is saved as ours"); return
        if time.time() + every > deadline:
            print(f"still busy after {minutes:g} min"); sys.exit(3)
        time.sleep(every)


if __name__ == "__main__":
    main()
