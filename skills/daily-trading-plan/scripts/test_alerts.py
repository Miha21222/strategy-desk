"""Checks of tv_alerts.py without TradingView (the ib-alerts.ps1 call is replaced).
usage: <venv python> -B test_alerts.py"""
import json, os, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import tv_alerts as m

TMP = tempfile.mkdtemp(prefix="tda-alerts-")
STATE = os.path.join(TMP, "indices-kb", "state")
os.makedirs(STATE)
D = "2026-12-14"


def put(key, doc):
    with open(os.path.join(STATE, f"ott_{D}_{key}.json"), "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False)


def get(key):
    with open(os.path.join(STATE, f"ott_{D}_{key}.json"), encoding="utf-8") as f:
        return json.load(f)


calls = []


def runner(code):
    def run(tool, port, symbols):
        calls.append((os.path.basename(tool), port, list(symbols)))
        return code
    return run


ARGS = ["--date", D, "--region", "eu", "--state", STATE]

# 1) no plan: nothing runs
assert m.main(ARGS, runner(0)) == 2 and not calls

# 2) both plans, the tool succeeds: both files say ok, the rest of the plan is intact
put("FDAX", {"symbol": "FDAX1!", "summary": "Окно: Long до IB1", "indicator": {"set": "Long", "alerts": "pending"}})
put("FESX", {"symbol": "FESX1!", "indicator": {"set": "Нет", "alerts": "fail"}})
assert m.main(ARGS + ["--port", "9333"], runner(0)) == 0
assert calls == [("ib-alerts.ps1", 9333, ["FDAX1!", "FESX1!"])]
a, b = get("FDAX"), get("FESX")
assert a["indicator"]["alerts"] == "ok" and b["indicator"]["alerts"] == "ok"
assert a["indicator"]["set"] == "Long" and a["summary"] == "Окно: Long до IB1" and a["indicator"]["alerts_at"]
assert not os.path.exists(os.path.join(STATE, f"ott_{D}_FDAX.json.tmp"))

# 3) TradingView in focus: pending, code 3; a failure: fail, the code passes through
assert m.main(ARGS, runner(3)) == 3 and get("FDAX")["indicator"]["alerts"] == "pending"
assert m.main(ARGS, runner(4)) == 4 and get("FESX")["indicator"]["alerts"] == "fail"
assert m.main(ARGS, runner(1)) == 1 and get("FDAX")["indicator"]["alerts"] == "fail"

# 4) a plan without an indicator block (skipped day) is not a reason to touch alerts
put("ES", {"symbol": "ES1!", "status": "skipped"})
calls.clear()
assert m.main(["--date", D, "--region", "us", "--state", STATE], runner(0)) == 2 and not calls
put("NQ", {"symbol": "NQ1!", "indicator": {"set": "Short", "alerts": "pending"}})
assert m.main(["--date", D, "--region", "us", "--state", STATE], runner(0)) == 0
assert calls[-1][2] == ["NQ1!"] and "indicator" not in get("ES")

# 5) the vault's own tool wins over the skill's copy; a bad date is refused
vt = os.path.join(TMP, "tradingview", "alert-tool")
os.makedirs(vt)
open(os.path.join(vt, "ib-alerts.ps1"), "w").close()
assert m.find_tool("", STATE) == os.path.join(vt, "ib-alerts.ps1")
assert m.main(["--date", "14.12.2026", "--region", "eu", "--state", STATE], runner(0)) == 2
assert m.status_of(0) == "ok" and m.status_of(3) == "pending" and m.status_of(7) == "fail"

print("all alerts checks passed")
