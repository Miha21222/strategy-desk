"""tv_ind.py — связка скилла daily-trading-plan с индикатором «IB Setups Checklist [GT]» (§3d SKILL.md).

Команды (вкладка и график агента находятся через tv_key.py по --sym, как у остальных скриптов скилла):

  get     --sym FDAX                                   что сейчас стоит в индикаторе: список рынка, день недели, журнал
  set     --sym FDAX --date 2026-12-02 --side SHORT [--ban "отчёт NVDA"] [--force]
          ставит список своего рынка (LONG → Лонг, SHORT → Шорт, NEUTRAL → Нет) и день недели торгового дня;
          --ban добавляет в журнал строку «ДД.ММ.ГГГГ EU X» (запрет, которого нет в Forex Factory).
          Если день недели в индикаторе уже равен дню плана, а значение не то, что скилл ставил раньше, — это
          выбор человека: скилл его не перезаписывает (by = human), без --force.
  archive --sym FDAX --date 2026-12-01 [--skill-set Шорт]
          утром D+1, до set: читает, что реально стояло в индикаторе в день --date, и дописывает в журнал
          «01.12.2026 EU S» (история для реплея и разбора). --skill-set — что ставил скилл (из документа доски):
          если отличается, by = human.
  export  --sym FDAX --date 2026-12-01                 исход дня по экспорту v1.15 (x_*): на конце окна и на конце сессии.
          График должен быть на M5 (scripts/tv_tab.py tf <SYM> 5).

Вывод — одна строка JSON. Коды: 0 — ок, 2 — индикатор не найден / ошибка TradingView, 5 — человек уже выставил день (set без --force).
Проверка логики без TradingView: test_ind.py.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import subprocess
import sys
from zoneinfo import ZoneInfo

HERE = os.path.dirname(os.path.abspath(__file__))

MARKET = {"FDAX": "EU", "FESX": "EU", "ES": "US", "NQ": "US"}
LIST_RX = {"EU": r"^BIAS Европа", "US": r"^BIAS США"}
DAY_RX = r"задан на день"
JOURNAL_RX = r"^Журнал BIAS"
SIDE_TO_LIST = {"LONG": "Лонг", "SHORT": "Шорт", "NEUTRAL": "Нет"}
LIST_TO_TOKEN = {"Лонг": "L", "Шорт": "S", "Нет": "N"}
WD_RU = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]
JOURNAL_KEEP = 60
# сессия и окно (2 ч от открытия) — время биржи
SESSION = {"EU": ("Europe/Berlin", (9, 0), (17, 30)), "US": ("America/New_York", (9, 30), (16, 0))}
WINDOW_MIN = 120
ST_NAME = {0: "нет", 1: "лимитка", 2: "в сделке", 3: "тейк", 4: "стоп", 5: "безубыток", 6: "время", 7: "не взяли", 8: "отмена"}
IB_CLS = {0: "неизвестен", 1: "узкий", 2: "средний", 3: "широкий"}


# ───────────────────────── чистая логика (тестируется без TradingView) ─────────────────────────
def market_of(sym: str) -> str:
    s = sym.upper().replace("1!", "").split(":")[-1]
    if s not in MARKET:
        raise ValueError(f"неизвестный инструмент {sym}")
    return MARKET[s]


def weekday_ru(d: dt.date) -> str:
    return WD_RU[d.weekday()]


def side_to_list(side: str) -> str:
    side = side.upper()
    if side not in SIDE_TO_LIST:
        raise ValueError(f"сторона {side}: нужно LONG | SHORT | NEUTRAL")
    return SIDE_TO_LIST[side]


def _date_key(tok: str, default_year: int) -> str | None:
    """Ключ YYYYMMDD так же, как f_dateKey в индикаторе (ДД.ММ[.ГГ[ГГ]] или ГГГГ-ММ-ДД)."""
    if "-" in tok:
        a = tok.split("-")
        if len(a) == 3 and all(x.isdigit() for x in a):
            return f"{a[0]}{int(a[1]):02d}{int(a[2]):02d}"
        return None
    if "." in tok:
        b = [x for x in tok.split(".")]
        if len(b) >= 2 and b[0].isdigit() and b[1].isdigit():
            y = b[2] if len(b) >= 3 and b[2].isdigit() else str(default_year)
            y = "20" + y if len(y) == 2 else y
            return f"{y}{int(b[1]):02d}{int(b[0]):02d}"
    return None


_MKT_TOK = {"US": {"US", "USA", "США", "ES", "NQ", "SPX", "US500", "NAS100"},
            "EU": {"EU", "ЕС", "ЕВРОПА", "DAX", "FDAX", "GER40", "STOXX", "FESX", "CAC"},
            "UK": {"UK", "FTSE", "UK100", "БРИТАНИЯ"}, "JP": {"JP", "NIKKEI", "JP225", "ЯПОНИЯ"}}
_DIR_TOK = {"L": {"L", "LONG", "BUY", "Л", "ЛОНГ"}, "S": {"S", "SHORT", "SELL", "Ш", "ШОРТ"},
            "N": {"N", "NO", "NONE", "0", "Н", "НЕТ"}, "X": {"X", "BAN", "Х", "ЗАПРЕТ"}}


def parse_line(line: str, default_year: int) -> tuple[str, str, str] | None:
    """(ключ даты, рынок или '*', токен L/S/N/X) — или None, если строка не запись журнала."""
    dk, mk, v = None, "*", None
    for tok in line.replace("\t", " ").upper().split():
        if dk is None and len(tok) >= 3 and ("." in tok or "-" in tok):
            dk = _date_key(tok, default_year)
            continue
        m = next((k for k, s in _MKT_TOK.items() if tok in s), None)
        if m:
            mk = m
            continue
        d = next((k for k, s in _DIR_TOK.items() if tok in s), None)
        if d:
            v = d
    return (dk, mk, v) if dk and v else None


def journal_upsert(text: str, date: dt.date, market: str, token: str, keep: int = JOURNAL_KEEP) -> tuple[str, str]:
    """Записать «ДД.ММ.ГГГГ <рынок> <токен>». Возвращает (новый журнал, что сделано).

    Запрет X на эту дату не затирается направлением: в день X сделки и так нет.
    Строки человека, которые не разбираются как запись, не трогаются. Записей больше keep — уходят самые старые.
    """
    key = date.strftime("%Y%m%d")
    raw = [ln for ln in re.split(r"[\n;,]", text or "")]
    lines = [ln.strip() for ln in raw if ln.strip()]
    kept, action = [], "added"
    for ln in lines:
        p = parse_line(ln, date.year)
        if p and p[0] == key and p[1] == market:
            if p[2] == "X" and token != "X":
                return "\n".join(lines), "kept_ban"
            if p[2] == token:
                return "\n".join(lines), "same"
            action = "replaced"
            continue
        kept.append(ln)
    kept.append(f"{date.strftime('%d.%m.%Y')} {market} {token}")
    parsed = [(i, parse_line(ln, date.year)) for i, ln in enumerate(kept)]
    entries = sorted((p[0], i) for i, p in parsed if p)
    drop = {i for _, i in entries[:-keep]} if len(entries) > keep else set()
    return "\n".join(ln for i, ln in enumerate(kept) if i not in drop), action


def decide_set(cur_list: str, cur_day: str, plan_date: dt.date, skill_value: str,
               prev_skill_value: str | None, force: bool) -> tuple[str, str]:
    """(действие, кто). Действия: set — ставим; keep_human — человек уже выставил этот день; same — уже стоит."""
    wd = weekday_ru(plan_date)
    if cur_day == wd and cur_list == skill_value:
        return "same", "skill"
    if cur_day == wd and not force and cur_list != (prev_skill_value or skill_value):
        return "keep_human", "human"
    return "set", "skill"


def archive_token(cur_list: str, cur_day: str, date: dt.date) -> str | None:
    """Что стояло в индикаторе в день date — если день недели в индикаторе совпадает; иначе неизвестно."""
    if cur_day != weekday_ru(date):
        return None
    return LIST_TO_TOKEN.get(cur_list)


def session_bounds(market: str, date: dt.date) -> tuple[int, int, int]:
    """unix (сек) открытия, конца окна и конца сессии."""
    tz, (oh, om), (ch, cm) = SESSION[market]
    z = ZoneInfo(tz)
    o = dt.datetime(date.year, date.month, date.day, oh, om, tzinfo=z)
    c = dt.datetime(date.year, date.month, date.day, ch, cm, tzinfo=z)
    return int(o.timestamp()), int((o + dt.timedelta(minutes=WINDOW_MIN)).timestamp()), int(c.timestamp())


def describe_export(row: dict | None) -> dict | None:
    """Строка x_* → понятный исход для разбора (§9 п. 4b)."""
    if not row:
        return None
    g = lambda k: row.get(k)
    i = lambda k: int(g(k)) if g(k) is not None else None
    tr = i("x_tr") or 0
    st = i(f"x_st{tr}") if tr else 0
    out = {"ver": i("x_ver"), "dir": i("x_dir"), "ban": bool(i("x_ban")), "ib_class": IB_CLS.get(i("x_ib_cls") or 0),
           "ib_high": g("x_ib_hi"), "ib_low": g("x_ib_lo"), "adr": g("x_adr"),
           "setups": {s: {"status": ST_NAME.get(i(f"x_st{s}")), "r": g(f"x_r{s}"), "dead_rule": i(f"x_dead{s}") or None}
                      for s in (1, 2, 3)},
           "trade": None}
    if tr:
        out["trade"] = {"setup": tr, "status": ST_NAME.get(st), "r": g(f"x_r{tr}"),
                        "entry": g("x_tr_entry"), "stop": g("x_tr_stop"), "target": g("x_tr_target")}
    return out


# ───────────────────────── TradingView через tv_key.py ─────────────────────────
_FIND = r"""
const c = CHART;
const all = c.getAllStudies().filter(s => /IB Setups/.test(s.name));
if (!all.length) return 'TVIB:' + JSON.stringify({err: 'IB Setups не найден на графике ' + c.symbol()});
const api = c.getStudyById(all[0].id);
const meta = (api._study.metaInfo().inputs || []);
const nm = {}; for (const m of meta) nm[m.id] = m.name;
const read = () => { const v = {}, ids = {}; for (const x of api.getInputValues()) if (nm[x.id]) { v[nm[x.id]] = x.value; ids[nm[x.id]] = x.id; } return [v, ids]; };
const pick = (v, rx) => { const k = Object.keys(v).find(k => new RegExp(rx).test(k)); return k === undefined ? null : k; };
"""


def _js_get(market: str) -> str:
    return "(async () => {" + _FIND + f"""
const [v] = read();
const L = pick(v, {json.dumps(LIST_RX[market])}), D = pick(v, {json.dumps(DAY_RX)}), J = pick(v, {json.dumps(JOURNAL_RX)});
return 'TVIB:' + JSON.stringify({{symbol: c.symbol(), studies: all.length, list: L && v[L], day: D && v[D], journal: J && v[J],
  names: {{list: L, day: D, journal: J}}}});
}})()"""


# Запись входов индикатора живёт только в открытой раскладке: без сохранения на сервер TradingView
# после перезапуска возвращает прежние значения (проверено 13.12.2026 на NQ). Поэтому после записи
# раскладка вкладки сохраняется тем же вызовом, что и кнопка «Сохранить».
_JS_SAVE = r"""
const saved = await new Promise(res => {
  const A = window.TradingViewApi;
  const t = setTimeout(() => res('timeout 20s'), 20000);
  try { A.saveChartToServer(() => { clearTimeout(t); res('ok'); }, e => { clearTimeout(t); res('fail: ' + String(e)); }); }
  catch (e) { clearTimeout(t); res('throw: ' + e.message); }
});
"""


def _js_set(market: str, values: dict) -> str:
    return "(async () => {" + _FIND + f"""
const want = {json.dumps(values, ensure_ascii=False)};
const rx = {{list: {json.dumps(LIST_RX[market])}, day: {json.dumps(DAY_RX)}, journal: {json.dumps(JOURNAL_RX)}}};
let [v, ids] = read();
const upd = [];
for (const k of Object.keys(want)) {{ const n = pick(v, rx[k]); if (!n) return 'TVIB:' + JSON.stringify({{err: 'нет входа ' + k}}); upd.push({{id: ids[n], value: want[k]}}); }}
api.setInputValues(upd);
await new Promise(r => setTimeout(r, 1500));
[v] = read();
const L = pick(v, rx.list), D = pick(v, rx.day), J = pick(v, rx.journal);
{_JS_SAVE}
return 'TVIB:' + JSON.stringify({{symbol: c.symbol(), list: v[L], day: v[D], journal: v[J], saved: saved}});
}})()"""


def _js_export(t_from: int, t_win: int, t_end: int) -> str:
    return "(async () => {" + _FIND + f"""
const mi = api._study.metaInfo(); const styles = mi.styles || {{}};
const cols = (mi.plots || []).map(p => (styles[p.id] && styles[p.id].title) || p.id);
const d = api._study.data();
if (d.isEmpty()) return 'TVIB:' + JSON.stringify({{err: 'у индикатора нет данных (скрыт или график не на M5)'}});
if (!cols.includes('x_ver')) return 'TVIB:' + JSON.stringify({{err: 'нет экспорта x_*: индикатор старше v1.15'}});
const at = lim => {{ let best = null;
  for (let i = d.lastIndex(); i >= d.firstIndex(); i--) {{ const v = d.valueAt(i); if (!v) continue;
    if (v[0] < {t_from}) break; if (v[0] < lim) {{ best = v; break; }} }}
  if (!best) return null; const o = {{time: best[0]}};
  cols.forEach((n, k) => {{ if (/^x_/.test(n)) {{ const x = best[k + 1]; o[n] = (x === null || x === undefined || Number.isNaN(x) || Math.abs(x) > 1e30) ? null : x; }} }});
  return o; }};
return 'TVIB:' + JSON.stringify({{symbol: c.symbol(), window: at({t_win}), session: at({t_end})}});
}})()"""


def _find_tvib(x, depth: int = 0):
    """Найти строку «TVIB:{…}» в ответе eval: она может быть строкой, строкой JSON или полем объекта."""
    if depth > 4:
        return None
    if isinstance(x, str):
        s = x.strip()
        if s.startswith("TVIB:"):
            return json.JSONDecoder().raw_decode(s[5:])[0]
        try:
            return _find_tvib(json.loads(s), depth + 1)
        except ValueError:
            return None
    if isinstance(x, dict):
        x = list(x.values())
    if isinstance(x, list):
        for v in x:
            r = _find_tvib(v, depth + 1)
            if r is not None:
                return r
    return None


def _decode(stdout: str) -> dict:
    for line in reversed(stdout.splitlines()):
        if "TVIB:" not in line:
            continue
        r = _find_tvib(line)
        if r is not None:
            return r
        i = line.index("TVIB:") + 5  # запасной путь: текст с экранированными кавычками
        return json.JSONDecoder().raw_decode(line[i:].replace('\\"', '"'))[0]
    raise RuntimeError("tv_key.py не вернул ответ TVIB: " + stdout[-300:])


def tv_eval(sym: str, js: str) -> dict:
    p = subprocess.run([sys.executable, "-B", os.path.join(HERE, "tv_key.py"), "eval", js, "--sym", sym],
                       capture_output=True, text=True, encoding="utf-8", timeout=90)
    if p.returncode != 0:
        raise RuntimeError(f"tv_key.py: {p.stderr.strip()[-300:] or p.stdout.strip()[-300:]}")
    r = _decode(p.stdout)
    if r.get("err"):
        raise RuntimeError(r["err"])
    return r


# ───────────────────────── команды ─────────────────────────
def cmd_get(a) -> tuple[dict, int]:
    return tv_eval(a.sym, _js_get(market_of(a.sym))), 0


def cmd_set(a) -> tuple[dict, int]:
    mk, date = market_of(a.sym), dt.date.fromisoformat(a.date)
    want = side_to_list(a.side)
    cur = tv_eval(a.sym, _js_get(mk))
    action, by = decide_set(cur["list"], cur["day"], date, want, a.prev, a.force)
    out = {"symbol": cur["symbol"], "date": a.date, "skill": want, "before": {"list": cur["list"], "day": cur["day"]},
           "action": action, "by": by}
    if action == "keep_human":
        out["final"] = cur["list"]
        return out, 5
    vals = {}
    if action == "set":
        vals = {"list": want, "day": weekday_ru(date)}
    if a.ban:
        j, ja = journal_upsert(cur["journal"] or "", date, mk, "X")
        out["ban"] = {"why": a.ban, "journal": ja}
        if ja in ("added", "replaced"):
            vals["journal"] = j
    if vals:
        after = tv_eval(a.sym, _js_set(mk, vals))
        out["final"] = after["list"]
        out["saved"] = after.get("saved")
        if out["saved"] != "ok":
            out["warning"] = "раскладка не сохранена: после перезапуска TradingView запись пропадёт"
        if vals.get("list") and (after["list"] != want or after["day"] != weekday_ru(date)):
            out["error"] = f"после записи в индикаторе {after['list']} / {after['day']}"
            return out, 2
    else:
        out["final"] = cur["list"]
    return out, 0


def cmd_archive(a) -> tuple[dict, int]:
    mk, date = market_of(a.sym), dt.date.fromisoformat(a.date)
    cur = tv_eval(a.sym, _js_get(mk))
    tok = archive_token(cur["list"], cur["day"], date)
    out = {"symbol": cur["symbol"], "date": a.date, "list": cur["list"], "day": cur["day"]}
    if tok is None:
        out.update(final=None, by=None, journal="unknown",
                   note=f"в индикаторе день «{cur['day']}», а не «{weekday_ru(date)}»: что стояло {a.date}, неизвестно")
        return out, 0
    final = {v: k for k, v in LIST_TO_TOKEN.items()}[tok]
    out["final"] = final
    out["by"] = None if a.skill_set is None else ("skill" if a.skill_set == final else "human")
    j, ja = journal_upsert(cur["journal"] or "", date, mk, tok)
    out["journal"] = ja
    if ja in ("added", "replaced"):
        tv_eval(a.sym, _js_set(mk, {"journal": j}))
    return out, 0


def cmd_export(a) -> tuple[dict, int]:
    mk, date = market_of(a.sym), dt.date.fromisoformat(a.date)
    t0, tw, te = session_bounds(mk, date)
    r = tv_eval(a.sym, _js_export(t0, tw, te))
    return {"symbol": r["symbol"], "date": a.date, "window": describe_export(r["window"]),
            "session": describe_export(r["session"])}, 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sp = ap.add_subparsers(dest="cmd", required=True)
    g = sp.add_parser("get"); g.add_argument("--sym", required=True)
    s = sp.add_parser("set"); s.add_argument("--sym", required=True); s.add_argument("--date", required=True)
    s.add_argument("--side", required=True); s.add_argument("--ban"); s.add_argument("--force", action="store_true")
    s.add_argument("--prev", help="что скилл ставил в прошлый раз (из документа доски) — чтобы отличить выбор человека")
    r = sp.add_parser("archive"); r.add_argument("--sym", required=True); r.add_argument("--date", required=True)
    r.add_argument("--skill-set", dest="skill_set")
    e = sp.add_parser("export"); e.add_argument("--sym", required=True); e.add_argument("--date", required=True)
    a = ap.parse_args(argv)
    try:
        out, code = {"get": cmd_get, "set": cmd_set, "archive": cmd_archive, "export": cmd_export}[a.cmd](a)
    except Exception as ex:  # noqa: BLE001 — ответ всегда одной строкой JSON
        out, code = {"error": str(ex)}, 2
    print(json.dumps(out, ensure_ascii=False))
    return code


if __name__ == "__main__":
    sys.exit(main())
