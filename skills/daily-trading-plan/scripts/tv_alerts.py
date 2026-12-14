"""Recreate the IB Setups alerts of one window again and write the result into the plan files.

Strategy Desk starts it from the button next to «Алерты» when the plan run could not create the alerts
(TradingView was in focus, or the tool failed). It runs `ib-alerts.ps1 -Auto -Symbols <pair>` and sets
`indicator.alerts` ("ok" | "pending" | "fail") and `indicator.alerts_at` in `ott_<date>_<KEY>.json` of the pair.
Nothing else in the plan is touched; a plan file without an `indicator` block is left alone.

usage: <venv python> -B tv_alerts.py --date 2026-12-14 --region eu --state <vault>/indices-kb/state
                                     [--port 9223] [--tool <path>/ib-alerts.ps1]
exit: the tool's code (0 created, 3 TradingView in focus, 4 some not created, 1 error), 2 = nothing to run."""
import argparse, datetime, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
PAIRS = {"eu": [("FDAX", "FDAX1!"), ("FESX", "FESX1!")], "us": [("ES", "ES1!"), ("NQ", "NQ1!")]}
STATUS = {0: "ok", 3: "pending"}
SAY = {
    0: "Алерты созданы.",
    3: "Окно TradingView сейчас в фокусе, алерты не тронуты. Переключитесь на Strategy Desk и нажмите ещё раз.",
    4: "Часть алертов не создана. Подробности в выводе выше и в папке debug рядом с ib-alerts.ps1.",
}


def status_of(code: int) -> str:
    return STATUS.get(code, "fail")


def find_tool(explicit: str, state: str) -> str:
    """The owner's vault copy first (SKILL.md §3d «Где ib-alerts.ps1»), then the skill's own."""
    vault = os.path.dirname(os.path.dirname(os.path.abspath(state)))
    for p in (explicit, os.path.join(vault, "tradingview", "alert-tool", "ib-alerts.ps1"), os.path.join(HERE, "ib-alerts.ps1")):
        if p and os.path.isfile(p):
            return p
    return ""


def plan_files(state: str, date: str, region: str) -> list[tuple[str, str]]:
    """(symbol, path) of the pair's plans that carry an indicator block."""
    out = []
    for key, sym in PAIRS[region]:
        path = os.path.join(state, f"ott_{date}_{key}.json")
        try:
            with open(path, encoding="utf-8") as f:
                doc = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(doc, dict) and isinstance(doc.get("indicator"), dict):
            out.append((sym, path))
    return out


def mark(path: str, status: str, at: str) -> bool:
    """Set indicator.alerts in one plan file: temp file, then rename."""
    try:
        with open(path, encoding="utf-8") as f:
            doc = json.load(f)
        doc["indicator"]["alerts"] = status
        doc["indicator"]["alerts_at"] = at
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(doc, f, ensure_ascii=False, indent=2)
        os.replace(tmp, path)
        return True
    except (OSError, ValueError, KeyError, TypeError) as e:
        print(f"не записан статус в {os.path.basename(path)}: {e}")
        return False


def run_tool(tool: str, port: int, symbols: list[str]) -> int:
    cmd = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", tool,
           "-Auto", "-Port", str(port), "-Symbols", ",".join(symbols)]
    try:
        return subprocess.run(cmd, timeout=600).returncode
    except subprocess.TimeoutExpired:
        print("ib-alerts.ps1 не завершился за 10 минут")
        return 1
    except OSError as e:
        print(f"powershell не запустился: {e}")
        return 1


def now_iso() -> str:
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def main(argv=None, runner=run_tool) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--date", required=True)
    ap.add_argument("--region", required=True, choices=sorted(PAIRS))
    ap.add_argument("--state", required=True)
    ap.add_argument("--port", type=int, default=9223)
    ap.add_argument("--tool", default="")
    a = ap.parse_args(argv)
    try:
        datetime.date.fromisoformat(a.date)
    except ValueError:
        print(f"дата не в виде ГГГГ-ММ-ДД: {a.date}")
        return 2
    files = plan_files(a.state, a.date, a.region)
    if not files:
        print(f"За {a.date} нет плана с BIAS по этому окну: алерты создавать не для чего. Сначала постройте план.")
        return 2
    tool = find_tool(a.tool, a.state)
    if not tool:
        print("Не найден ib-alerts.ps1 ни в папке проекта (tradingview\\alert-tool), ни рядом со скриптами скилла.")
        return 2
    symbols = [s for s, _ in files]
    print(f"Создаю алерты: {', '.join(symbols)} (порт {a.port})")
    sys.stdout.flush()
    code = runner(tool, a.port, symbols)
    status, at = status_of(code), now_iso()
    for _, path in files:
        mark(path, status, at)
    print(SAY.get(code, f"ib-alerts.ps1 завершился с кодом {code}. Подробности в выводе выше."))
    return code


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except (AttributeError, ValueError):
        pass
    sys.exit(main())
