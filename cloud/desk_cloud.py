#!/usr/bin/env python3
"""Strategy Desk, cloud runs (Playbook Lab).

The scheduled cloud sessions (09:30 EU, 16:00 US, 20:00 day review, Sunday week, Kyiv time) call this
script for every number they write into the Strategy Desk artifact. The script is deterministic:
prices come from Yahoo Finance (chart API), the technical factors of the scale and the gauge are
computed here, never guessed by the model. The model adds only what needs reading: the news verdict,
the news tone, one judgment item and the texts (headline, pros/cons, AI opinion, lessons).

Standard library only (Python 3.9+). Data and archive live in DESK_CLOUD_DIR
(default /mnt/project-files/desk-cloud).

Commands (all print JSON to stdout):
  due eu|us [--now ISO]                    is a run due now (US window moves in DST-mismatch weeks)
  window eu|us [--date D] [--now ISO]      facts + technical/macro factors for one window
  finalize eu|us --input F [--date D]      add the model's part, compute the gauge -> artifact Window
  review [--date D]                        window outcomes of the day -> draft Review (20:00)
  week [--date D] [--trades F]             stats of the ISO week -> draft week record
  calendar [--date D] [--days N]           ForexFactory calendar (EUR/USD, medium+high), Kyiv time
  backfill eu|us [--days N]                rebuild the history used for «похожие дни»
"""
from __future__ import annotations

import argparse
import json
import math
import os
import sys
import time
import urllib.parse
import urllib.request
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

KYIV = ZoneInfo("Europe/Kyiv")
UTC = timezone.utc
DIR = Path(os.environ.get("DESK_CLOUD_DIR", "/mnt/project-files/desk-cloud"))
UA = "Mozilla/5.0 (X11; Linux x86_64) desk-cloud/1.0"

# ---------------------------------------------------------------- configuration

REGIONS = {
    "eu": {
        "tz": "Europe/Berlin", "open": (9, 0), "close": (17, 30), "window_min": 120,
        "symbols": "FDAX · FESX",
        # main instrument drives the factors; pair is shown in markets
        "main": {"label": "DAX", "yahoo": os.environ.get("DESK_EU_MAIN", "^GDAXI")},
        "pair": {"label": "ESTX50", "yahoo": os.environ.get("DESK_EU_PAIR", "^STOXX50E")},
        "peer": "ES=F", "asia": "^N225",
        # Free data has no DAX futures: the cash index stops at 17:30. The night (premarket) is taken from
        # the S&P future, scaled to the DAX at yesterday's cash close, and every text says so.
        "night_proxy": "ES=F",
        "holidays": {"2026-01-01", "2026-04-03", "2026-04-06", "2026-05-01", "2026-12-24", "2026-12-25",
                     "2026-12-31", "2027-01-01", "2027-03-26", "2027-03-29", "2027-12-24", "2027-12-31"},
    },
    "us": {
        "tz": "America/New_York", "open": (9, 30), "close": (16, 0), "window_min": 120,
        "symbols": "ES · NQ",
        "main": {"label": "ES", "yahoo": "ES=F"},
        "pair": {"label": "NQ", "yahoo": "NQ=F"},
        "peer": "^GDAXI", "asia": None, "night_proxy": None,
        "holidays": {"2026-01-01", "2026-01-19", "2026-02-16", "2026-04-03", "2026-05-25", "2026-06-19",
                     "2026-07-03", "2026-09-07", "2026-11-26", "2026-12-25", "2027-01-01", "2027-01-18",
                     "2027-02-15", "2027-03-26", "2027-05-31", "2027-06-18", "2027-07-05", "2027-09-06",
                     "2027-11-25", "2027-12-24"},
    },
}
MACRO = {"vix": ("^VIX", "VIX"), "yields": ("^TNX", "US10Y"), "dollar": ("DX-Y.NYB", "DXY"), "oil": ("CL=F", "Нефть")}

# Scale v3.3: context 35 · window 45 · macro 15 · judgment 5. Inside a group the shares keep the
# proportions of the desk's v3.1 config; they are rescaled to the group total here.
GROUP_TOTAL = {"контекст дня": 35, "окно открытия": 45, "макро": 15, "суждение": 5}
FACTORS = {
    "eu": [
        ("bias_a", "Точка A / направление D1", "контекст дня", 12), ("d1_flow", "D1 — направление", "контекст дня", 6),
        ("h4_flow", "Структура H4", "контекст дня", 6), ("dr_zone", "Premium / Discount H4", "контекст дня", 4),
        ("h1_flow", "Структура H1", "контекст дня", 5),
        ("night_sweep", "Что снял премаркет", "окно открытия", 14), ("m15_flow", "Структура M15 (премаркет)", "окно открытия", 6),
        ("room", "Место до цели в окне", "окно открытия", 12), ("night_move", "Ход премаркета к закрытию Xetra", "окно открытия", 6),
        ("opens", "Цена к DO / WO", "окно открытия", 5), ("prev_close", "Как закрылась вчерашняя Xetra", "окно открытия", 4),
        ("m_verdict", "Новостной вердикт", "макро", 7), ("m_peers", "США ночью", "макро", 3), ("m_asia", "Азия", "макро", 1),
        ("m_vol", "Волатильность (VIX)", "макро", 1), ("m_yields", "Доходности США", "макро", 1),
        ("m_dollar", "Доллар", "макро", 1), ("m_oil", "Нефть", "макро", 1),
        ("judgment", "Суждение ИИ", "суждение", 5),
    ],
    "us": [
        ("bias_a", "Точка A / направление D1", "контекст дня", 12), ("d1_flow", "D1 — направление", "контекст дня", 6),
        ("h4_flow", "Структура H4", "контекст дня", 5), ("dr_zone", "Premium / Discount H4", "контекст дня", 4),
        ("h1_flow", "Структура H1", "контекст дня", 6),
        ("night_sweep", "Что сняла ночь", "окно открытия", 11), ("m15_flow", "Структура M15 (ночь)", "окно открытия", 10),
        ("room", "Место до цели в окне", "окно открытия", 12), ("night_move", "Ход ночи к вчерашнему закрытию", "окно открытия", 6),
        ("opens", "Цена к DO / WO", "окно открытия", 5), ("prev_close", "Как закрылся вчерашний RTH", "окно открытия", 3),
        ("m_verdict", "Новостной вердикт", "макро", 7), ("m_peers", "Европа сегодня", "макро", 2),
        ("m_vol", "Волатильность (VIX)", "макро", 2), ("m_yields", "Доходности США", "макро", 1),
        ("m_dollar", "Доллар", "макро", 1), ("m_oil", "Нефть", "макро", 1), ("m_tone", "Тон новостей", "макро", 1),
        ("judgment", "Суждение ИИ", "суждение", 5),
    ],
}
MODEL_FACTORS = {"m_verdict", "m_tone", "judgment"}  # filled by the model from news, everything else is computed


def shares(region: str) -> dict[str, float]:
    raw = FACTORS[region]
    tot = {g: sum(s for _, _, gg, s in raw if gg == g) for g in GROUP_TOTAL}
    return {fid: round(s * GROUP_TOTAL[g] / tot[g], 2) for fid, _, g, s in raw}


# ---------------------------------------------------------------- data

class Bar:
    __slots__ = ("t", "o", "h", "l", "c")

    def __init__(self, t, o, h, l, c):
        self.t, self.o, self.h, self.l, self.c = t, o, h, l, c

    def j(self):
        return [int(self.t.timestamp()), self.o, self.h, self.l, self.c]


def yahoo(sym: str, interval: str, rng: str) -> list[Bar]:
    q = urllib.parse.quote(sym, safe="=")
    last = None
    for host in ("query1", "query2"):
        url = f"https://{host}.finance.yahoo.com/v8/finance/chart/{q}?interval={interval}&range={rng}&includePrePost=true"
        for attempt in range(2):
            try:
                req = urllib.request.Request(url, headers={"User-Agent": UA})
                with urllib.request.urlopen(req, timeout=25) as r:
                    d = json.load(r)
                res = d["chart"]["result"][0]
                ts = res.get("timestamp") or []
                qd = res["indicators"]["quote"][0]
                out = []
                for i, t in enumerate(ts):
                    o, h, l, c = (qd[k][i] for k in ("open", "high", "low", "close"))
                    if None in (o, h, l, c):
                        continue
                    out.append(Bar(datetime.fromtimestamp(t, UTC), o, h, l, c))
                return out
            except Exception as e:  # noqa: BLE001 - report the last error
                last = e
                time.sleep(1.5)
    raise RuntimeError(f"yahoo {sym} {interval}: {last}")



def load_raw(region: str, need: str = "live") -> dict:
    """All bars a window needs. need='backfill' takes 60 days of M15."""
    cfg = REGIONS[region]
    syms = {cfg["main"]["yahoo"], cfg["pair"]["yahoo"], cfg["peer"]} | {v[0] for v in MACRO.values()}
    if cfg["asia"]:
        syms.add(cfg["asia"])
    raw = {"fetched_at": datetime.now(UTC).isoformat(), "bars": {}}
    m15_range = "60d" if need == "backfill" else "10d"
    for s in sorted(syms):
        main = s in (cfg["main"]["yahoo"], cfg["pair"]["yahoo"], cfg["night_proxy"])
        b = {"h1": [x.j() for x in yahoo(s, "60m", "60d")]}
        if main:
            b["d1"] = [x.j() for x in yahoo(s, "1d", "1y")]
            b["m15"] = [x.j() for x in yahoo(s, "15m", m15_range)]
        raw["bars"][s] = b
    return raw


def bars(raw: dict, sym: str, tf: str) -> list[Bar]:
    return [Bar(datetime.fromtimestamp(t, UTC), o, h, l, c) for t, o, h, l, c in raw["bars"].get(sym, {}).get(tf, [])]


# ---------------------------------------------------------------- helpers

def fmt(p: float) -> str:
    return f"{p:,.0f}".replace(",", " ") if p > 500 else f"{p:.2f}"


def sgn(x):
    return "LONG" if x > 0 else "SHORT" if x < 0 else ""


def clamp01(x):
    return max(0.0, min(1.0, x))


def h4_from_h1(h1: list[Bar]) -> list[Bar]:
    out: list[Bar] = []
    for b in h1:
        key = b.t.replace(minute=0, second=0, hour=b.t.hour - b.t.hour % 4)
        if out and out[-1].t == key:
            o = out[-1]
            o.h, o.l, o.c = max(o.h, b.h), min(o.l, b.l), b.c
        else:
            out.append(Bar(key, b.o, b.h, b.l, b.c))
    return out


def structure(bs: list[Bar], n: int = 2):
    """Direction of the last break of a fractal swing: ('LONG'|'SHORT'|'', strength, text)."""
    if len(bs) < 2 * n + 3:
        return "", 0.0, "мало баров"
    highs, lows = [], []
    for i in range(n, len(bs) - n):
        if all(bs[i].h >= bs[j].h for j in range(i - n, i + n + 1)):
            highs.append(i)
        if all(bs[i].l <= bs[j].l for j in range(i - n, i + n + 1)):
            lows.append(i)
    last_dir, last_i = "", -1
    for k in range(len(bs)):
        hs = [i for i in highs if i + n < k]
        ls = [i for i in lows if i + n < k]
        if hs and bs[k].c > bs[hs[-1]].h and last_dir != "LONG":
            last_dir, last_i = "LONG", k
        elif ls and bs[k].c < bs[ls[-1]].l and last_dir != "SHORT":
            last_dir, last_i = "SHORT", k
    if not last_dir:
        return "", 0.0, "слома структуры нет"
    age = len(bs) - 1 - last_i
    closes = [b.c for b in bs[-3:]]
    aligned = (closes[-1] > closes[0]) if last_dir == "LONG" else (closes[-1] < closes[0])
    strength = 1.0 if (age <= 8 and aligned) else 0.6 if aligned else 0.3
    word = "вверх" if last_dir == "LONG" else "вниз"
    return last_dir, strength, f"последний слом {word}, {plural(age, 'бар', 'бара', 'баров')} назад"


def plural(n: int, one: str, few: str, many: str) -> str:
    k = n % 100
    w = many if 11 <= k <= 14 else one if n % 10 == 1 else few if 2 <= n % 10 <= 4 else many
    return f"{n} {w}"


def pct(a, b):
    return (a / b - 1) * 100 if b else 0.0


def change_24h(h1: list[Bar], now: datetime):
    upto = [b for b in h1 if b.t <= now - timedelta(minutes=60)] or [b for b in h1 if b.t <= now]
    if not upto:
        return None
    last = upto[-1]
    base = [b for b in upto if b.t <= last.t - timedelta(hours=24)]
    if not base:
        return None
    return pct(last.c, base[-1].c), last.c


# ---------------------------------------------------------------- the window

def local_dt(region, d: date, hm) -> datetime:
    return datetime(d.year, d.month, d.day, hm[0], hm[1], tzinfo=ZoneInfo(REGIONS[region]["tz"]))


def is_trading_day(region, d: date) -> bool:
    return d.weekday() < 5 and d.isoformat() not in REGIONS[region]["holidays"]


def prev_trading_day(region, d: date) -> date:
    d -= timedelta(days=1)
    while not is_trading_day(region, d):
        d -= timedelta(days=1)
    return d


def run_time(region, d: date) -> datetime:
    """When the window's review is made: 30 minutes before the open (09:30 / 16:00 Kyiv)."""
    return local_dt(region, d, REGIONS[region]["open"]) - timedelta(minutes=30)


def compute_window(raw: dict, region: str, d: date, now: datetime) -> dict:
    cfg = REGIONS[region]
    tz = ZoneInfo(cfg["tz"])
    main = cfg["main"]["yahoo"]
    d1_all = bars(raw, main, "d1")
    d1 = [b for b in d1_all if b.t.astimezone(tz).date() < d]
    h1 = [b for b in bars(raw, main, "h1") if b.t <= now - timedelta(minutes=60)]
    m15 = [b for b in bars(raw, main, "m15") if b.t <= now - timedelta(minutes=15)]
    if len(d1) < 22 or len(h1) < 40 or len(m15) < 20:
        raise RuntimeError(f"not enough bars for {main}: d1={len(d1)} h1={len(h1)} m15={len(m15)}")
    prev, prev2 = d1[-1], d1[-2]
    adr = sum(b.h - b.l for b in d1[-20:]) / 20
    pd_ = prev_trading_day(region, d)
    close_t = local_dt(region, pd_, cfg["close"])
    open_t = local_dt(region, pd_, cfg["open"])
    sess = [b for b in m15 if open_t <= b.t < close_t]
    cash_close = sess[-1].c if sess else prev.c
    proxy_note = ""
    if cfg.get("night_proxy") and not [b for b in m15 if b.t >= close_t]:
        px = [b for b in bars(raw, cfg["night_proxy"], "m15") if b.t <= now - timedelta(minutes=15)]
        at_close = [b for b in px if b.t < close_t]
        if at_close:
            r = cash_close / at_close[-1].c
            m15 = m15 + [Bar(b.t, b.o * r, b.h * r, b.l * r, b.c * r) for b in px if b.t >= close_t]
            proxy_note = " (ночь оценена по фьючерсу S&P)"
    h4 = h4_from_h1(h1)
    price = m15[-1].c
    cash_hi = max((b.h for b in sess), default=prev.h)
    cash_lo = min((b.l for b in sess), default=prev.l)
    night = [b for b in m15 if b.t >= close_t]
    night_hi = max((b.h for b in night), default=price)
    night_lo = min((b.l for b in night), default=price)
    day0 = datetime(d.year, d.month, d.day, tzinfo=tz)
    do_bars = [b for b in m15 if b.t >= day0]
    do = do_bars[0].o if do_bars else price
    monday = day0 - timedelta(days=d.weekday())
    wo_bars = [b for b in h1 if b.t >= monday]
    wo = wo_bars[0].o if wo_bars else do
    week_prev = [b for b in d1 if monday - timedelta(days=7) <= datetime(b.t.year, b.t.month, b.t.day, tzinfo=tz) < monday]
    pwh = max((b.h for b in week_prev), default=prev.h)
    pwl = min((b.l for b in week_prev), default=prev.l)
    A = lambda x: round(x / adr, 2)  # noqa: E731
    f: dict[str, tuple] = {}

    # context of the day
    if prev.h > prev2.h and prev.c < prev2.h:
        f["bias_a"] = ("SHORT", 1.0, f"вчера сняли позавчерашний максимум {fmt(prev2.h)} и закрылись ниже, это точка A для шорта")
    elif prev.l < prev2.l and prev.c > prev2.l:
        f["bias_a"] = ("LONG", 1.0, f"вчера сняли позавчерашний минимум {fmt(prev2.l)} и закрылись выше, это точка A для лонга")
    elif prev.c > prev2.h:
        f["bias_a"] = ("LONG", 0.6, "вчера закрылись выше позавчерашнего максимума, продолжение вверх")
    elif prev.c < prev2.l:
        f["bias_a"] = ("SHORT", 0.6, "вчера закрылись ниже позавчерашнего минимума, продолжение вниз")
    else:
        f["bias_a"] = ("", 0.0, "вчера день внутри позавчерашнего, точки A нет")
    for fid, bs, tf in (("d1_flow", d1[-60:], "D1"), ("h4_flow", h4[-60:], "H4"), ("h1_flow", h1[-60:], "H1")):
        s, st, why = structure(bs)
        f[fid] = (s, st, f"{tf}: {why}")
    rng = h4[-30:]
    hi, lo = max(b.h for b in rng), min(b.l for b in rng)
    pos = (price - lo) / (hi - lo) if hi > lo else 0.5
    if pos > 0.6:
        f["dr_zone"] = ("SHORT", round(clamp01((pos - 0.5) * 2), 2), f"цена в верхней части диапазона H4 ({pos:.0%}), Premium")
    elif pos < 0.4:
        f["dr_zone"] = ("LONG", round(clamp01((0.5 - pos) * 2), 2), f"цена в нижней части диапазона H4 ({pos:.0%}), Discount")
    else:
        f["dr_zone"] = ("", 0.0, f"цена в середине диапазона H4 ({pos:.0%})")

    # opening window
    took_h, took_l = night_hi > prev.h, night_lo < prev.l
    if took_h and price < prev.h and not took_l:
        f["night_sweep"] = ("SHORT", 1.0, f"ночь сняла вчерашний максимум {fmt(prev.h)} и вернулась ниже")
    elif took_l and price > prev.l and not took_h:
        f["night_sweep"] = ("LONG", 1.0, f"ночь сняла вчерашний минимум {fmt(prev.l)} и вернулась выше")
    elif took_h and price >= prev.h:
        f["night_sweep"] = ("LONG", 0.4, f"ночь пробила вчерашний максимум {fmt(prev.h)} и держится выше")
    elif took_l and price <= prev.l:
        f["night_sweep"] = ("SHORT", 0.4, f"ночь пробила вчерашний минимум {fmt(prev.l)} и держится ниже")
    else:
        f["night_sweep"] = ("", 0.0, "ночь не сняла ни вчерашний максимум, ни минимум")
    s, st, why = structure(night if len(night) >= 9 else m15[-24:])
    f["m15_flow"] = (s, st, f"M15: {why}")
    pool = [(prev.h, "вчерашний максимум"), (prev.l, "вчерашний минимум"), (night_hi, "максимум ночи"),
            (night_lo, "минимум ночи"), (pwh, "максимум прошлой недели"), (pwl, "минимум прошлой недели"),
            (cash_hi, "максимум вчерашней сессии"), (cash_lo, "минимум вчерашней сессии")]
    above = sorted([(p, n) for p, n in pool if p > price + 0.05 * adr])
    below = sorted([(p, n) for p, n in pool if p < price - 0.05 * adr], reverse=True)
    up = (above[0][0] - price) / adr if above else 1.0
    dn = (price - below[0][0]) / adr if below else 1.0
    tgt_up = f"{above[0][1]} {fmt(above[0][0])}" if above else "свободно"
    tgt_dn = f"{below[0][1]} {fmt(below[0][0])}" if below else "свободно"
    why = f"вверх до «{tgt_up}» {up:.2f} ADR, вниз до «{tgt_dn}» {dn:.2f} ADR"
    if up - dn > 0.15:
        f["room"] = ("LONG", round(clamp01((up - dn) / 0.5), 2), why)
    elif dn - up > 0.15:
        f["room"] = ("SHORT", round(clamp01((dn - up) / 0.5), 2), why)
    else:
        f["room"] = ("", 0.0, why)
    nm = (price - cash_close) / adr
    f["night_move"] = (sgn(nm) if abs(nm) >= 0.1 else "", round(clamp01(abs(nm) / 0.5), 2) if abs(nm) >= 0.1 else 0.0,
                       f"цена {'выше' if nm >= 0 else 'ниже'} вчерашнего закрытия сессии на {abs(nm):.2f} ADR")
    if price > do and price > wo:
        f["opens"] = ("LONG", 1.0, f"цена выше открытия дня {fmt(do)} и недели {fmt(wo)}")
    elif price < do and price < wo:
        f["opens"] = ("SHORT", 1.0, f"цена ниже открытия дня {fmt(do)} и недели {fmt(wo)}")
    else:
        f["opens"] = ("", 0.0, f"цена между открытием дня {fmt(do)} и недели {fmt(wo)}")
    cp = (cash_close - cash_lo) / (cash_hi - cash_lo) if cash_hi > cash_lo else 0.5
    if cp > 0.7:
        f["prev_close"] = ("LONG", round(clamp01((cp - 0.5) * 2), 2), f"вчера сессия закрылась у максимума ({cp:.0%} диапазона)")
    elif cp < 0.3:
        f["prev_close"] = ("SHORT", round(clamp01((0.5 - cp) * 2), 2), f"вчера сессия закрылась у минимума ({cp:.0%} диапазона)")
    else:
        f["prev_close"] = ("", 0.0, f"вчера сессия закрылась в середине диапазона ({cp:.0%})")

    # macro, from 24h changes
    markets = []
    for lab, sym in ((cfg["main"]["label"], main), (cfg["pair"]["label"], cfg["pair"]["yahoo"])):
        mb = [b for b in bars(raw, sym, "m15") if b.t <= now - timedelta(minutes=15)]
        sb = [b for b in mb if open_t <= b.t < close_t]
        if mb and sb:
            markets.append({"label": lab, "chg_pct": round(pct(mb[-1].c, sb[-1].c), 2), "price": round(mb[-1].c, 2)})
    if proxy_note:  # the cash index has no night: show the estimate and the real S&P future instead
        markets = [{"label": cfg["main"]["label"] + " (оценка)", "chg_pct": round(pct(price, cash_close), 2),
                    "price": round(price, 2)}]
        pxb = [b for b in bars(raw, cfg["night_proxy"], "m15") if b.t <= now - timedelta(minutes=15)]
        pxc = [b for b in pxb if b.t < close_t]
        if pxb and pxc:
            markets.append({"label": "ES", "chg_pct": round(pct(pxb[-1].c, pxc[-1].c), 2), "price": round(pxb[-1].c, 2)})
    macro_vals = {}
    for key, (sym, lab) in MACRO.items():
        ch = change_24h(bars(raw, sym, "h1"), now)
        if ch:
            macro_vals[key] = ch[0]
            markets.append({"label": lab, "chg_pct": round(ch[0], 2), "price": round(ch[1], 2)})

    def mvote(fid, val, thr, full, inverse, text):
        if val is None:
            f[fid] = ("", 0.0, "нет данных")
            return
        side = sgn(-val if inverse else val) if abs(val) >= thr else ""
        f[fid] = (side, round(clamp01(abs(val) / full), 2) if side else 0.0, text.format(v=val))

    if proxy_note:
        for fid in ("night_sweep", "m15_flow", "room", "night_move", "opens"):
            s_, st_, why_ = f[fid]
            f[fid] = (s_, st_, why_ + proxy_note)
    pc = change_24h(bars(raw, cfg["peer"], "h1"), now)
    mvote("m_peers", pc[0] if pc else None, 0.15, 0.8, False,
          ("фьючерс S&P за сутки {v:+.2f}%" if region == "eu" else "DAX за сутки {v:+.2f}%"))
    if cfg["asia"]:
        ac = change_24h(bars(raw, cfg["asia"], "h1"), now)
        mvote("m_asia", ac[0] if ac else None, 0.3, 1.5, False, "Nikkei за сутки {v:+.2f}%")
    mvote("m_vol", macro_vals.get("vix"), 3.0, 10.0, True, "VIX за сутки {v:+.1f}%")
    mvote("m_yields", macro_vals.get("yields"), 1.0, 3.0, True, "доходность 10-леток США за сутки {v:+.1f}%")
    mvote("m_dollar", macro_vals.get("dollar"), 0.25, 0.8, True, "индекс доллара за сутки {v:+.2f}%")
    mvote("m_oil", macro_vals.get("oil"), 1.5, 4.0, True, "нефть за сутки {v:+.1f}%")

    levels = {"price_estimated": bool(proxy_note), "price": round(price, 2), "adr": round(adr, 2), "pdh": prev.h, "pdl": prev.l, "do": do, "wo": wo,
              "night_hi": night_hi, "night_lo": night_lo, "cash_close": cash_close, "pwh": pwh, "pwl": pwl,
              "up_target": tgt_up, "up_adr": round(up, 2), "down_target": tgt_dn, "down_adr": round(dn, 2)}
    return {"region": region, "date": d.isoformat(), "asof": now.astimezone(KYIV).isoformat(timespec="minutes"),
            "symbols": cfg["symbols"], "levels": levels, "markets": markets,
            "factors": {k: {"side": v[0], "strength": v[1], "why": v[2]} for k, v in f.items()},
            "model_factors": sorted(MODEL_FACTORS & {x[0] for x in FACTORS[region]})}


def gauge(region: str, votes: dict) -> tuple[dict, list]:
    sh = shares(region)
    out, long_, short_ = [], 0.0, 0.0
    groups: dict[str, list] = {}
    for fid, name, group, _ in FACTORS[region]:
        v = votes.get(fid) or {"side": "", "strength": 0.0, "why": "нет данных"}
        side = v.get("side") or ""
        st = float(v.get("strength") or 0.0) if side else 0.0
        pts = round(sh[fid] * st, 2) * (1 if side == "LONG" else -1 if side == "SHORT" else 0)
        long_ += max(pts, 0)
        short_ += max(-pts, 0)
        groups.setdefault(group, []).append(pts)
        out.append({"id": fid, "group": group, "name": name, "side": side or "NONE", "strength": round(st, 2),
                    "share": sh[fid], "points": round(pts, 1), "why": v.get("why", "")})
    needle = round(long_ - short_)
    a = abs(needle)
    side = "NONE" if a < 15 else ("LONG" if needle > 0 else "SHORT")
    zone = "нейтрально" if a < 15 else ("сильный " if a > 40 else "") + ("лонг" if needle > 0 else "шорт")
    g_ctx, g_win = sum(groups["контекст дня"]), sum(groups["окно открытия"])
    agree = g_ctx * g_win > 0 and (g_ctx > 0) == (needle > 0)
    conf = "low" if a < 15 else "high" if (a >= 40 and agree) else "medium"
    g = {"needle": needle, "side": side, "zone": zone, "long": round(long_), "short": round(short_),
         "undecided": 100 - round(long_) - round(short_), "confidence": conf, "scale": "v3.3",
         "groups": {k: round(sum(v)) for k, v in groups.items()}}
    return g, out


def vector(factors: list) -> dict:
    return {x["id"]: (1 if x["side"] == "LONG" else -1 if x["side"] == "SHORT" else 0) * x["strength"] for x in factors}


def distance(region, a: dict, b: dict) -> float:
    sh = {k: v for k, v in shares(region).items() if k not in MODEL_FACTORS}
    return round(sum(s * abs(a.get(k, 0) - b.get(k, 0)) for k, s in sh.items()) / (2 * sum(sh.values())), 3)


def window_outcome(raw: dict, region: str, d: date) -> dict | None:
    cfg = REGIONS[region]
    t0 = local_dt(region, d, cfg["open"])
    t1 = t0 + timedelta(minutes=cfg["window_min"])
    m15 = bars(raw, cfg["main"]["yahoo"], "m15")
    w = [b for b in m15 if t0 <= b.t < t1]
    d1 = [b for b in bars(raw, cfg["main"]["yahoo"], "d1") if b.t.astimezone(ZoneInfo(cfg["tz"])).date() < d][-20:]
    if len(w) < 4 or len(d1) < 20:
        return None
    adr = sum(b.h - b.l for b in d1) / 20
    chg = (w[-1].c - w[0].o) / adr
    up, dn = (max(b.h for b in w) - w[0].o) / adr, (w[0].o - min(b.l for b in w)) / adr
    fact = "без хода" if abs(chg) < 0.15 else ("LONG" if chg > 0 else "SHORT")
    return {"chg_adr": round(chg, 2), "max_up_adr": round(up, 2), "max_down_adr": round(dn, 2), "fact": fact,
            "open": w[0].o, "close": w[-1].c}


def right(side: str, fact: str):
    if side not in ("LONG", "SHORT") or fact not in ("LONG", "SHORT"):
        return None
    return side == fact


# ---------------------------------------------------------------- storage

def save(name: str, obj) -> Path:
    p = DIR / name
    p.parent.mkdir(parents=True, exist_ok=True)
    tmp = p.with_suffix(p.suffix + ".tmp")
    tmp.write_text(json.dumps(obj, ensure_ascii=False, indent=1), encoding="utf-8")
    tmp.replace(p)
    return p


def load(name: str, default=None):
    p = DIR / name
    return json.loads(p.read_text(encoding="utf-8")) if p.exists() else default


def raw_for(region: str, d: date, need="live") -> dict:
    name = f"raw/{d.isoformat()}_{region}.json"
    if os.environ.get("DESK_OFFLINE"):
        return load(name) or load(f"raw/{region}_latest.json")
    raw = load_raw(region, need)
    save(name, raw)
    return raw


def parse_now(s: str | None) -> datetime:
    if not s:
        return datetime.now(UTC)
    t = datetime.fromisoformat(s)
    return t if t.tzinfo else t.replace(tzinfo=KYIV)


def emit(obj):
    json.dump(obj, sys.stdout, ensure_ascii=False, indent=1)
    sys.stdout.write("\n")


# ---------------------------------------------------------------- commands

def cmd_due(a):
    now = parse_now(a.now)
    d = now.astimezone(ZoneInfo(REGIONS[a.region]["tz"])).date()
    if not is_trading_day(a.region, d):
        return emit({"due": False, "reason": "выходной или праздник биржи", "date": d.isoformat()})
    op = local_dt(a.region, d, REGIONS[a.region]["open"])
    mins = (op - now).total_seconds() / 60
    emit({"due": 0 < mins <= 75, "minutes_to_open": round(mins), "open_kyiv": op.astimezone(KYIV).strftime("%H:%M"),
          "date": d.isoformat()})


def cmd_window(a):
    now = parse_now(a.now)
    d = date.fromisoformat(a.date) if a.date else now.astimezone(ZoneInfo(REGIONS[a.region]["tz"])).date()
    if not is_trading_day(a.region, d):
        return emit({"status": "skipped", "reason": "выходной или праздник биржи", "date": d.isoformat()})
    if a.date and not a.now:
        now = min(run_time(a.region, d), datetime.now(UTC))
    raw = raw_for(a.region, d)
    w = compute_window(raw, a.region, d, now)
    hist = load(f"history_{a.region}.json", {"days": []})
    g, fl = gauge(a.region, w["factors"])
    w["tech_gauge"] = g  # the gauge before the model's part, for reference
    vec = vector(fl)
    sims = sorted(({"date": h["date"], "distance": distance(a.region, vec, h["vector"]), "needle": h["needle"],
                    "outcome": h.get("outcome")} for h in hist["days"] if h["date"] < d.isoformat()),
                  key=lambda x: x["distance"])[:3]
    w["similar"] = [s for s in sims if s["distance"] <= 0.35]
    save(f"runs/{d.isoformat()}_{a.region}.facts.json", w)
    emit(w)


def outcome_text(o):
    if not o:
        return "нет данных"
    if o["fact"] == "без хода":
        return f"окно без хода ({o['chg_adr']:+.2f} ADR)"
    return f"окно {'вверх' if o['fact'] == 'LONG' else 'вниз'} {o['chg_adr']:+.2f} ADR"


def cmd_finalize(a):
    d = a.date or datetime.now(KYIV).date().isoformat()
    facts = load(f"runs/{d}_{a.region}.facts.json")
    if not facts:
        sys.exit(f"no facts for {d} {a.region}: run `window` first")
    m = json.loads(Path(a.input).read_text(encoding="utf-8"))
    votes = dict(facts["factors"])
    for fid in facts["model_factors"]:
        if fid in (m.get("factors") or {}):
            votes[fid] = m["factors"][fid]
    g, fl = gauge(a.region, votes)
    g.pop("groups", None)
    g["confidence"] = m.get("confidence") or g["confidence"]
    win = {
        "run_at": datetime.now(KYIV).isoformat(timespec="seconds"), "status": "ok", "reason": "",
        "symbols": facts["symbols"], "headline": m.get("headline", ""), "gauge": g,
        "markets": [{"label": x["label"], "chg_pct": x["chg_pct"]} for x in facts["markets"]],
        "news": m.get("news", []), "pros": m.get("pros", []), "cons": m.get("cons", []),
        "factors": [{k: x[k] for k in ("group", "name", "side", "strength", "share", "points", "why")} for x in fl],
        "ai": m.get("ai", {}),
        "similar": [{"date": s["date"], "distance": s["distance"], "needle": s["needle"],
                     "outcome": outcome_text(s.get("outcome"))} for s in facts.get("similar", [])],
        "remember": m.get("remember", []),
        "levels": facts["levels"],
        "note": "Цифры шкалы посчитаны скриптом desk_cloud.py по котировкам Yahoo Finance; новости и суждение — Claude.",
    }
    save(f"runs/{d}_{a.region}.json", win)
    emit({"path": f"days/{d}", "data": {"date": d, a.region: win}})


def cmd_review(a):
    d = date.fromisoformat(a.date) if a.date else datetime.now(KYIV).date()
    res = {"date": d.isoformat(), "windows": {}}
    for region in ("eu", "us"):
        if not is_trading_day(region, d):
            res["windows"][region] = {"gauge_side": "NONE", "fact": "биржа закрыта", "chg_adr": 0, "right": None, "why": ""}
            continue
        run = load(f"runs/{d.isoformat()}_{region}.json") or {}
        side = (run.get("gauge") or {}).get("side", "NONE")
        try:
            raw = load_raw(region) if not os.environ.get("DESK_OFFLINE") else raw_for(region, d)
            save(f"raw/{d.isoformat()}_{region}_review.json", raw)
            o = window_outcome(raw, region, d)
        except Exception as e:  # noqa: BLE001
            o, res.setdefault("errors", []).append(f"{region}: {e}")
        fact = o["fact"] if o else "нет данных"
        res["windows"][region] = {"gauge_side": side, "needle": (run.get("gauge") or {}).get("needle"),
                                  "fact": "пила" if fact == "без хода" else fact,
                                  "chg_adr": o["chg_adr"] if o else None, "right": right(side, fact),
                                  "max_up_adr": o and o["max_up_adr"], "max_down_adr": o and o["max_down_adr"],
                                  "why": ""}
        # feed the history used by «похожие дни»
        facts = load(f"runs/{d.isoformat()}_{region}.facts.json")
        if facts and o:
            _, fl = gauge(region, facts["factors"])
            hist = load(f"history_{region}.json", {"days": []})
            hist["days"] = [h for h in hist["days"] if h["date"] != d.isoformat()]
            hist["days"].append({"date": d.isoformat(), "vector": vector(fl), "needle": (run.get("gauge") or {}).get("needle", 0),
                                 "outcome": o, "source": "live"})
            hist["days"].sort(key=lambda h: h["date"])
            save(f"history_{region}.json", hist)
    res["draft"] = {"run_at": datetime.now(KYIV).isoformat(timespec="seconds"), "summary": "",
                    "windows": {k: {kk: v[kk] for kk in ("gauge_side", "fact", "chg_adr", "right", "why")}
                                for k, v in res["windows"].items()},
                    "changed": [], "lessons": [], "tomorrow": []}
    save(f"runs/{d.isoformat()}_review.facts.json", res)
    emit(res)


def cmd_week(a):
    d = date.fromisoformat(a.date) if a.date else datetime.now(KYIV).date()
    # the week that just ended: Monday..Friday before (or containing) d
    mon = d - timedelta(days=d.weekday()) if d.weekday() < 5 else d - timedelta(days=d.weekday())
    fri = mon + timedelta(days=4)
    iso = mon.isocalendar()
    stats = {"windows": 0, "gauge_side": 0, "gauge_right": 0, "trades": 0, "sum_r": 0.0, "e_r": None}
    days = []
    for i in range(5):
        dd = (mon + timedelta(days=i)).isoformat()
        rv = load(f"runs/{dd}_review.facts.json")
        for region in ("eu", "us"):
            run = load(f"runs/{dd}_{region}.json")
            if run:
                stats["windows"] += 1
            w = (rv or {}).get("windows", {}).get(region)
            if w and w.get("gauge_side") in ("LONG", "SHORT"):
                stats["gauge_side"] += 1
                stats["gauge_right"] += 1 if w.get("right") else 0
            if w:
                days.append({"date": dd, "region": region, **w})
    trades = json.loads(Path(a.trades).read_text(encoding="utf-8")) if a.trades else []
    rs = [float(t["r"]) for t in trades if t.get("taken") and t.get("r") is not None
          and mon.isoformat() <= str(t.get("date", "")) <= fri.isoformat()]
    stats["trades"], stats["sum_r"] = len(rs), round(sum(rs), 2)
    stats["e_r"] = round(sum(rs) / len(rs), 2) if rs else None
    out = {"week": f"{iso[0]}-W{iso[1]:02d}", "from": mon.isoformat(), "to": fri.isoformat(), "stats": stats,
           "windows": days,
           "draft": {"week": f"{iso[0]}-W{iso[1]:02d}", "from": mon.isoformat(), "to": fri.isoformat(),
                     "run_at": datetime.now(KYIV).isoformat(timespec="seconds"), "five_lines": [], "stats": stats,
                     "lessons": [], "next_week": [], "text": ""}}
    save(f"runs/{out['week']}_week.facts.json", out)
    emit(out)


def cmd_calendar(a):
    d = date.fromisoformat(a.date) if a.date else datetime.now(KYIV).date()
    evs = []
    for feed in ("thisweek", "nextweek"):
        # The feed rate-limits shared cloud IPs (HTTP 429): keep the last good copy for 6 hours and fall back to it.
        cache = DIR / f"calendar/ff_{feed}.json"
        fresh = cache.exists() and time.time() - cache.stat().st_mtime < 6 * 3600
        got = None
        if not fresh:
            for attempt in range(3):
                try:
                    req = urllib.request.Request(f"https://nfs.faireconomy.media/ff_calendar_{feed}.json",
                                                 headers={"User-Agent": UA})
                    with urllib.request.urlopen(req, timeout=25) as r:
                        got = json.load(r)
                    save(f"calendar/ff_{feed}.json", got)
                    break
                except Exception as e:  # noqa: BLE001 - nextweek is published late in the week
                    err = e
                    time.sleep(10 * (attempt + 1) if "429" in str(e) else 1)
        if got is None and cache.exists():
            got = json.loads(cache.read_text(encoding="utf-8"))
        if got is None:
            if feed == "thisweek":
                evs.append({"error": f"{feed}: {err}; take the day's events from WebSearch"})
            continue
        evs += got
    out, seen = [], set()
    for e in evs:
        if "error" in e:
            out.append(e)
            continue
        if e.get("country") not in ("USD", "EUR") or e.get("impact") not in ("High", "Medium"):
            continue
        try:
            t = datetime.fromisoformat(e["date"]).astimezone(KYIV)
        except Exception:  # noqa: BLE001
            continue
        if not (d <= t.date() < d + timedelta(days=a.days)):
            continue
        key = (e["title"], e["date"])
        if key in seen:
            continue
        seen.add(key)
        out.append({"day": t.date().isoformat(), "time": t.strftime("%H:%M"), "country": e["country"],
                    "title": e["title"], "impact": "high" if e["impact"] == "High" else "medium",
                    "forecast": e.get("forecast", ""), "previous": e.get("previous", "")})
    out.sort(key=lambda x: (x.get("day", ""), x.get("time", "")))
    emit(out)


def cmd_backfill(a):
    region = a.region
    raw = load_raw(region, "backfill")
    save(f"raw/{region}_backfill.json", raw)
    today = datetime.now(KYIV).date()
    hist = load(f"history_{region}.json", {"days": []})
    live = {h["date"]: h for h in hist["days"] if h.get("source") == "live"}
    days, d = [], today - timedelta(days=a.days)
    while d < today:
        if is_trading_day(region, d) and d.isoformat() not in live:
            try:
                w = compute_window(raw, region, d, run_time(region, d))
                o = window_outcome(raw, region, d)
                if o:
                    g, fl = gauge(region, w["factors"])
                    days.append({"date": d.isoformat(), "vector": vector(fl), "needle": g["needle"], "outcome": o,
                                 "source": "backfill"})
            except Exception:  # noqa: BLE001 - days without enough bars are skipped
                pass
        d += timedelta(days=1)
    hist["days"] = sorted(days + list(live.values()), key=lambda h: h["date"])
    save(f"history_{region}.json", hist)
    n = [h for h in days if right(("NONE" if abs(h["needle"]) < 15 else "LONG" if h["needle"] > 0 else "SHORT"),
                                  h["outcome"]["fact"]) is not None]
    hits = sum(1 for h in n if right("LONG" if h["needle"] > 0 else "SHORT", h["outcome"]["fact"]))
    emit({"region": region, "days": len(days), "gauge_with_side_and_move": len(n), "gauge_right": hits})


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sp = p.add_subparsers(dest="cmd", required=True)
    for name in ("due", "window"):
        s = sp.add_parser(name)
        s.add_argument("region", choices=["eu", "us"])
        s.add_argument("--now")
        s.add_argument("--date")
    s = sp.add_parser("finalize")
    s.add_argument("region", choices=["eu", "us"])
    s.add_argument("--input", required=True)
    s.add_argument("--date")
    s = sp.add_parser("review")
    s.add_argument("--date")
    s = sp.add_parser("week")
    s.add_argument("--date")
    s.add_argument("--trades")
    s = sp.add_parser("calendar")
    s.add_argument("--date")
    s.add_argument("--days", type=int, default=1)
    s = sp.add_parser("backfill")
    s.add_argument("region", choices=["eu", "us"])
    s.add_argument("--days", type=int, default=58)
    a = p.parse_args(argv)
    {"due": cmd_due, "window": cmd_window, "finalize": cmd_finalize, "review": cmd_review, "week": cmd_week,
     "calendar": cmd_calendar, "backfill": cmd_backfill}[a.cmd](a)


if __name__ == "__main__":
    main()
