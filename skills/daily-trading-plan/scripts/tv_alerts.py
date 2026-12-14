"""Recreate the IB Setups alerts of one window again and write the result into the plan files.

Strategy Desk starts it from the button next to «Алерты» when the plan run could not create the alerts
(TradingView was in focus, or the tool failed). It runs `ib-alerts.ps1 -Auto -Symbols <pair>` and sets
`indicator.alerts` ("ok" | "pending" | "fail") and `indicator.alerts_at` in `ott_<date>_<KEY>.json` of the pair.
Success is one fresh alert per symbol of the plan, counted from the tool's lines, not from its «made N of N».
A symbol that got none (the dialog did not open, or the tab came back with one symbol on both charts) or two gets one
more try after `tv_tab.py repair`; with code 4 each plan file says what its own chart got.
Nothing else in the plan is touched; a plan file without an `indicator` block is left alone.

usage: <venv python> -B tv_alerts.py --date 2026-12-14 --region eu --state <vault>/indices-kb/state
                                     [--port 9223] [--tool <path>/ib-alerts.ps1]
exit: the tool's code (0 created, 3 TradingView in focus, 4 some not created, 1 error), 2 = nothing to run."""
import argparse, datetime, json, os, subprocess, sys, threading, time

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


def run_tool(tool: str, port: int, symbols: list[str]) -> tuple[int, list[str]]:
    """Run ib-alerts.ps1 for these symbols; its lines go on to our stdout. Returns (exit code, the symbol of every alert it created: a symbol twice = two charts carry it)."""
    cmd = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", tool,
           "-Auto", "-Port", str(port), "-Symbols", ",".join(symbols)]
    made: list[str] = []
    try:
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
    except OSError as e:
        print(f"powershell не запустился: {e}")
        return 1, made
    timer = threading.Timer(600, p.kill)
    timer.start()
    try:
        for line in p.stdout:
            line = line.rstrip()
            if line:
                print(line)
                sys.stdout.flush()
            for s in symbols:
                if f"{s}: алерт создан" in line:
                    made.append(s)  # twice = two charts carry this symbol
        code = p.wait()
    finally:
        timer.cancel()
    return code, made


RETRY_PAUSE = 8  # seconds: a chart that has just opened may not show the alert dialog yet (14.12.2026)


def repair_tab(region: str) -> None:
    """After a restart TradingView may restore both charts of the agent tab with one symbol (14.12.2026: two FDAX
    alerts, none for FESX, and the tool said «2 of 2»). The plan run repairs the tab at its start; so do we."""
    try:
        r = subprocess.run([sys.executable, "-B", os.path.join(HERE, "tv_tab.py"), "repair", region],
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=120)
        last = [x for x in (r.stdout or "").splitlines() if x.strip()]
        print("Графики окна: " + (last[-1].strip() if last else f"tv_tab.py repair, код {r.returncode}"))
    except (OSError, subprocess.SubprocessError) as e:
        print(f"Не удалось проверить графики окна: {e}")
    sys.stdout.flush()


def create(runner, tool: str, port: int, symbols: list[str], region: str = "", pause=time.sleep, repair=repair_tab) -> tuple[int, list[str]]:
    """One run, and one more for the symbols that did not get exactly one alert. Returns (code, symbols that have
    exactly one fresh alert). The tool's own «made N of N» is not trusted: it counts charts, not symbols."""
    code, made = runner(tool, port, symbols)
    if code not in (0, 4):
        return code, []
    good = [s for s in symbols if made.count(s) == 1]
    left = [s for s in symbols if s not in good]
    if left:
        twice = [s for s in left if made.count(s) > 1]
        print(f"Не создано: {', '.join(left)}." + (f" Два графика с одним тикером: {', '.join(twice)}." if twice else "") + " Пробую ещё раз.")
        sys.stdout.flush()
        repair(region)
        pause(RETRY_PAUSE)
        # The tool deletes the old alerts of the symbols it is given: a doubled symbol is cleaned up by its own rerun.
        code2, made2 = runner(tool, port, left)
        good += [s for s in left if code2 in (0, 4) and made2.count(s) == 1]
    return (0 if len(good) == len(symbols) else 4), good


def now_iso() -> str:
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def main(argv=None, runner=run_tool, pause=time.sleep, repair=repair_tab) -> int:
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
    code, made = create(runner, tool, a.port, symbols, a.region, pause, repair)
    at = now_iso()
    for sym, path in files:
        # Code 4: the charts that got their alert say so, the rest failed.
        mark(path, "ok" if code == 4 and sym in made else status_of(code), at)
    print(SAY.get(code, f"ib-alerts.ps1 завершился с кодом {code}. Подробности в выводе выше."))
    return code


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except (AttributeError, ValueError):
        pass
    sys.exit(main())
