"""Проверки tv_ind.py без TradingView: python -B test_ind.py [папка scripts]."""
import datetime as dt
import json
import os
import sys

sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__)))
import tv_ind as t  # noqa: E402

D = dt.date
fails = 0


def check(name, got, want):
    global fails
    ok = got == want
    fails += not ok
    print(("ok   " if ok else "FAIL ") + name + ("" if ok else f"\n     got:  {got!r}\n     want: {want!r}"))


# рынок, день недели, сторона
check("рынок FDAX", t.market_of("EUREX:FDAX1!"), "EU")
check("рынок NQ", t.market_of("NQ1!"), "US")
check("день 2026-12-02", t.weekday_ru(D(2026, 12, 2)), "Ср")
check("SHORT → Шорт", t.side_to_list("short"), "Шорт")
check("NEUTRAL → Нет", t.side_to_list("NEUTRAL"), "Нет")

# разбор строк журнала — как в индикаторе
check("строка ДД.ММ", t.parse_line("17.11 US L", 2026), ("20261117", "US", "L"))
check("строка ISO и X", t.parse_line("2026-11-19 EU X", 2026), ("20261119", "EU", "X"))
check("строка без рынка", t.parse_line("18.11.2026 N", 2026), ("20261118", "*", "N"))
check("мусор", t.parse_line("заметка без даты", 2026), None)

# журнал: добавить, заменить, не затирать X, не трогать чужие строки, обрезка
j, a = t.journal_upsert("", D(2026, 12, 1), "EU", "S")
check("журнал: добавить", (j, a), ("01.12.2026 EU S", "added"))
j, a = t.journal_upsert("01.12.2026 EU S\n01.12.2026 US L", D(2026, 12, 1), "EU", "L")
check("журнал: заменить свой рынок", (j, a), ("01.12.2026 US L\n01.12.2026 EU L", "replaced"))
j, a = t.journal_upsert("1.12 EU X", D(2026, 12, 1), "EU", "S")
check("журнал: X не затирается", a, "kept_ban")
j, a = t.journal_upsert("01.12.2026 EU S", D(2026, 12, 1), "EU", "S")
check("журнал: то же значение", a, "same")
j, a = t.journal_upsert("мой комментарий\n30.11.2026 EU L", D(2026, 12, 1), "EU", "S")
check("журнал: чужая строка остаётся", j.splitlines()[0], "мой комментарий")
old = "\n".join(f"{d:02d}.11.2026 EU L" for d in range(1, 30))
j, _ = t.journal_upsert(old, D(2026, 12, 1), "EU", "S", keep=10)
check("журнал: обрезка до 10", (len(j.splitlines()), j.splitlines()[0], j.splitlines()[-1]),
      (10, "21.11.2026 EU L", "01.12.2026 EU S"))

# решение при записи: человек уже выставил день — не трогаем
W = D(2026, 12, 2)  # среда
check("set: вчерашний выбор", t.decide_set("Лонг", "Вт", W, "Шорт", None, False), ("set", "skill"))
check("set: уже стоит то же", t.decide_set("Шорт", "Ср", W, "Шорт", None, False), ("same", "skill"))
check("set: человек выставил на сегодня", t.decide_set("Лонг", "Ср", W, "Шорт", None, False), ("keep_human", "human"))
check("set: перезапуск скилла с новой стороной", t.decide_set("Лонг", "Ср", W, "Шорт", "Лонг", False), ("set", "skill"))
check("set: --force", t.decide_set("Лонг", "Ср", W, "Шорт", None, True), ("set", "skill"))
check("set: список без привязки", t.decide_set("Лонг", "Любой", W, "Шорт", None, False), ("set", "skill"))

# архив: что стояло вчера
check("архив: день совпал", t.archive_token("Шорт", "Вт", D(2026, 12, 1)), "S")
check("архив: человек выставил на завтра", t.archive_token("Лонг", "Ср", D(2026, 12, 1)), None)

# окно и сессия в UTC (зимнее время)
o, w, e = t.session_bounds("EU", D(2026, 12, 1))
check("Европа: открытие 08:00 UTC", dt.datetime.fromtimestamp(o, dt.timezone.utc).strftime("%H:%M"), "08:00")
check("Европа: конец окна 10:00 UTC", dt.datetime.fromtimestamp(w, dt.timezone.utc).strftime("%H:%M"), "10:00")
o, w, e = t.session_bounds("US", D(2026, 12, 1))
check("США: открытие 14:30 UTC, конец 21:00", (dt.datetime.fromtimestamp(o, dt.timezone.utc).strftime("%H:%M"),
                                              dt.datetime.fromtimestamp(e, dt.timezone.utc).strftime("%H:%M")), ("14:30", "21:00"))

# экспорт → исход
row = {"x_ver": 115, "x_dir": -1, "x_ban": 0, "x_ib_cls": 1, "x_ib_hi": 24010, "x_ib_lo": 23930, "x_adr": 260,
       "x_st1": 0, "x_st2": 0, "x_st3": 4, "x_r1": None, "x_r2": None, "x_r3": -1.0,
       "x_dead1": 3, "x_dead2": 6, "x_dead3": 0, "x_tr": 3, "x_tr_entry": 23925, "x_tr_stop": 24015, "x_tr_target": 23790}
d = t.describe_export(row)
check("экспорт: сделка сетапа 3 стоп", (d["trade"]["setup"], d["trade"]["status"], d["trade"]["r"]), (3, "стоп", -1.0))
check("экспорт: класс IB", d["ib_class"], "узкий")
check("экспорт: где сорвался сетап 1", d["setups"][1]["dead_rule"], 3)
row2 = dict(row, x_tr=0, x_st3=0, x_r3=None, x_dead3=8)
check("экспорт: сделки нет", t.describe_export(row2)["trade"], None)

# ответ tv_key.py: строкой JSON, строкой в JSON, с мусором вокруг
payload = {"symbol": "EUREX:FDAX1!", "list": "Шорт"}
raw = "TVIB:" + json.dumps(payload, ensure_ascii=False)
check("decode: как есть", t._decode("лог\n" + raw), payload)
check("decode: в кавычках JSON", t._decode(json.dumps(raw, ensure_ascii=False)), payload)
check("decode: внутри объекта", t._decode(json.dumps({"result": raw}, ensure_ascii=False)), payload)

# set целиком с подменённым TradingView
state = {"list": "Лонг", "day": "Вт", "journal": "30.11.2026 EU L", "symbol": "EUREX:FDAX1!"}


def fake_eval(sym, js):
    if "setInputValues" in js:
        want = json.loads(js.split("const want = ", 1)[1].split(";\n", 1)[0])
        state.update({k: v for k, v in want.items()})
    return dict(state)


t.tv_eval = fake_eval


class A:
    sym, date, side, ban, force, prev = "FDAX", "2026-12-02", "SHORT", None, False, None


out, code = t.cmd_set(A())
check("set: записал Шорт на Ср", (code, out["action"], state["list"], state["day"]), (0, "set", "Шорт", "Ср"))
A.side = "LONG"
out, code = t.cmd_set(A())
check("set: второй запуск без --prev = выбор человека", (code, out["action"]), (5, "keep_human"))
A.prev = "Шорт"
out, code = t.cmd_set(A())
check("set: второй запуск с --prev", (code, out["action"], state["list"]), (0, "set", "Лонг"))
A.ban = "отчёт гиганта"
out, code = t.cmd_set(A())
check("set: запрет X в журнал", (code, state["journal"].splitlines()[-1]), (0, "02.12.2026 EU X"))


class R:
    sym, date, skill_set = "FDAX", "2026-12-02", "Шорт"


out, code = t.cmd_archive(R())
check("архив: человек поменял на Лонг, X остаётся", (out["final"], out["by"], out["journal"]), ("Лонг", "human", "kept_ban"))

print("\n" + ("ВСЁ ОК" if not fails else f"ОШИБОК: {fails}"))
sys.exit(1 if fails else 0)
