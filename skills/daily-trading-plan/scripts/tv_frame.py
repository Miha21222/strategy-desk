"""Frame of the plan screenshot for the agent's two-chart tabs (skill daily-trading-plan, sections 4 and 5).

In the agent's tabs every chart is a narrow pane (about 860 px for the left chart, 650 px for the right one, 795 px high),
so the black explanation text cannot run in long lines to the right of the candles. It is wrapped to the pane width
and put in a band ABOVE the candles; the price range is stretched so that the band stays empty.

usage (tradingview-mcp venv python, -B; the chart of the instrument must be on M15, the timeframe of the plan picture
since 17.12.2026, or on H1 for a plan of the old kind):
  tv_frame.py plan  --sym X --spec spec.json --points points.json [--past N] [--future N] [--font 10] --out frame.json
        -> rewrites the explanation text inside spec.json (the longest text shape): wrapped lines, font size, anchor in
           the top left corner under the chart title; puts every POI-N label next to point N of the path; computes barSpacing, rightOffset and the
           price range (with a free band at the bottom for the note of the IB indicator); saves frame.json.
           Run it BEFORE tv_draw.py create spec.json.
  tv_frame.py apply --sym X frame.json
        -> sets barSpacing, rightOffset and the price range on the chart (run it after all drawings, right before the shot).
  tv_frame.py restore --sym X [--tf 5]
        -> back to everyday view: the timeframe (default 5), right offset 10, auto price scale.
past / future = how many chart bars before the last bar and how many empty bars after it are in the frame. Defaults:
M15 - 72 and 40 (18 hours back, 10 hours ahead), H1 - 46 and 16. future grows by itself (M15 up to 96, H1 up to 40)
when the last point of the path or a POI label would otherwise be cut by the right edge.
"""
import sys, json, io, os, textwrap, time, math

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tv_tab

TABLE_W = 215          # css px: the ADR table of the session indicator in the top right corner of every pane
TITLE_H = 26           # css px: the chart title row in the top left corner
CHAR_W = 0.57          # average glyph width of the bold text font, in font sizes (measured 23.11.2026: about 0.545)
LINE_H = 1.15          # line height, in font sizes (measured 23.11.2026: about 1.0-1.1)
NOTE_H = 40            # css px: off M5 the IB checklist indicator leaves a one-line note at the bottom of the pane
LABEL_GAP = 6          # css px between a point of the path and its POI label


def wrap_text(text, chars):
    """Wrap every line to `chars`; continuation lines are indented so the POI lines stay readable."""
    out = []
    for ln in text.split("\n"):
        out += textwrap.wrap(ln, chars, subsequent_indent="   ") or [""]
    return out


def layout(pane_w, pane_h, bars, plan_prices, zone_prices, n_lines, font, future, title_h=TITLE_H, note_h=NOTE_H):
    """barSpacing and the price range that leave a free band of n_lines above the candles and a band of note_h px
    under them (the note of the IB checklist indicator must not cover the lowest levels: laptop, 17.12.2026).
    bars = [[time, high, low], ...] of the frame; returns dict(bs, ro, lo, hi, anchor_price, band_px)."""
    band_px = math.ceil(title_h + n_lines * font * LINE_H + 12)
    prices = [b[1] for b in bars] + [b[2] for b in bars] + list(plan_prices) + list(zone_prices)
    lo, top = min(prices), max(prices)
    pad = (top - lo) * 0.06
    lo -= pad; top += pad
    f = min(0.6, band_px / pane_h)                       # share of the pane height taken by the text band
    g = note_h / pane_h                                  # share of the pane height kept free at the bottom
    full = (top - lo) / (1 - f - g)
    hi, lo = top + f * full, lo - g * full
    return {"bs": pane_w / (len(bars) + future), "ro": future, "lo": lo, "hi": hi,
            "anchor_price": hi - (hi - lo) * (title_h / pane_h), "band_px": band_px, "band_share": round(f, 3)}


FRAME = {"15": (72, 40, 96), "60": (46, 16, 40)}     # chart resolution -> past bars, future bars, cap of future


def _hits(box, obstacles):
    """Cost of a label box (x0, y0, x1, y1 in pane px) against the obstacles: ("h", y, x_from, x_to, w) a horizontal
    line, ("s", xa, ya, xb, yb, w) a segment, ("b", x0, y0, x1, y1, w) a box."""
    x0, y0, x1, y1 = box
    cost = 0.0
    for o in obstacles:
        if o[0] == "h":
            if y0 - 2 <= o[1] <= y1 + 2 and o[2] < x1 and o[3] > x0:
                cost += o[4]
        elif o[0] == "s":
            _, xa, ya, xb, yb, w = o
            n = max(2, int(max(abs(xb - xa), abs(yb - ya)) / 4))
            if any(x0 <= xa + (xb - xa) * i / n <= x1 and y0 <= ya + (yb - ya) * i / n <= y1 for i in range(n + 1)):
                cost += w
        elif o[1] < x1 and o[3] > x0 and o[2] < y1 and o[4] > y0:
            cost += o[5]
    return cost


def label_obstacles(spec, points, x_of, y_of, pane_w):
    """What a POI label must not lie on: the path, the borders and the caption of every zone, level rays."""
    obs = []
    for a, b in zip(points, points[1:]):
        obs.append(("s", x_of(a["time"]), y_of(a["price"]), x_of(b["time"]), y_of(b["price"]), 3.0))
    for x in spec:
        pts = x.get("points") or []
        if x.get("shape") == "rectangle" and len(pts) == 2:
            xa = x_of(min(p["time"] for p in pts))
            ya, yb = sorted(y_of(p["price"]) for p in pts)
            obs.append(("h", ya, xa, pane_w, 3.0)); obs.append(("h", yb, xa, pane_w, 3.0))
            mid = (ya + yb) / 2
            obs.append(("h", mid, xa, pane_w, 1.0))                       # the dashed middle of the zone
            t = x.get("text") or ""
            if t:                                                         # the caption sits at the right end of the zone
                w = len(t) * 12 * CHAR_W + 8
                obs.append(("b", pane_w - w, ya - 16, pane_w, yb + 16, 3.0))
        elif x.get("shape") in ("horizontal_ray", "horizontal_line") and pts:
            obs.append(("h", y_of(pts[0]["price"]), x_of(pts[0]["time"]) if x.get("shape") == "horizontal_ray" else 0, pane_w, 3.0))
    return obs


def place_labels(labels, points, bar_s, pane_h, lo, hi, frame=None, spec=None):
    """Put every POI label next to its own point of the path (laptop, 17.12.2026: on M15 the agent left labels 4-5 hours
    to the left of their points). labels = text shapes "POI-N (...)"; points = the path, points[0] is the start, so
    POI-N belongs to points[N]. The label starts one bar to the right of the point: above the point when the point is
    a local high of the path, below it otherwise. Returns how many labels were moved.
    With frame = dict(bs, t0, pane_w) and the spec, that place is only the first choice: the label is tried at several
    places around its point and takes the one that lies on nothing - the path, a zone border or caption, a level ray,
    another label (laptop, 17.12.2026: the point sits on the border of its zone, so the fixed place put the text on the
    line, and the agent may not move the label)."""
    import re
    per_px = (hi - lo) / pane_h
    moved = 0
    obs = None
    if frame and hi > lo:
        x_of = lambda t: (t - frame["t0"]) / bar_s * frame["bs"]
        y_of = lambda pr: (hi - pr) / per_px
        obs = label_obstacles(spec or [], points, x_of, y_of, frame["pane_w"])
    for x in labels:
        m = re.match(r"\s*POI-(\d+)", x.get("text") or "")
        n = int(m.group(1)) if m else 0
        if not 0 < n < len(points):
            continue
        p = points[n]
        prev = points[n - 1]["price"]
        nxt = points[n + 1]["price"] if n + 1 < len(points) else None
        high = p["price"] > prev if nxt is None else (p["price"] >= prev and p["price"] >= nxt)
        fs = (x.get("overrides") or {}).get("fontsize", 14)
        price = p["price"] + (LABEL_GAP + fs * LINE_H) * per_px if high else p["price"] - LABEL_GAP * per_px
        t = int(p["time"]) + bar_s
        if obs is not None:
            text = x.get("text") or ""
            w, h = len(text) * fs * CHAR_W, fs * LINE_H
            wb = math.ceil(w / frame["bs"]) + 1                           # label width in bars
            px, py = x_of(p["time"]), y_of(p["price"])
            best = None
            ups = [-(LABEL_GAP + h) - k * (h + LABEL_GAP) for k in range(3)]      # top edge of the box, above the point
            downs = [LABEL_GAP + k * (h + LABEL_GAP) for k in range(3)]
            for rank, (dbar, dy) in enumerate([(db, dy) for dys in ((ups + downs) if high else (downs + ups))
                                               for db, dy in ((1, dys), (-wb, dys), (3, dys))]):
                bx, by = px + dbar * frame["bs"], py + dy
                box = (bx, by, bx + w, by + h)
                cost = _hits(box, obs) + 0.05 * rank
                if bx < 0 or bx + w > frame["pane_w"] or by < frame.get("top_px", 0) or by + h > pane_h:
                    cost += 10
                if best is None or cost < best[0]:
                    best = (cost, dbar, by, box)
            t = int(p["time"]) + best[1] * bar_s
            price = hi - best[2] * per_px
            obs.append(("b",) + best[3] + (5.0,))                         # later labels keep off this one
        x["points"] = [{"time": t, "price": round(price, 2)}]
        moved += 1
    return moved


def fit_future(pane_w, n_bars, last_t, labels, future, cap=40, bar_s=3600):
    """Empty bars needed on the right so that every label fits: labels = [(time, text, font size), ...].
    A label starts at its time and runs to the right; bar_s = seconds in one chart bar. Never less than `future`,
    never more than `cap`."""
    for _ in range(8):
        bs = pane_w / (n_bars + future)
        need = max([future] + [(t - last_t) / bar_s + len(text) * font * CHAR_W / bs + 1 for t, text, font in labels])
        need = min(cap, math.ceil(need))
        if need <= future:
            break
        future = need
    return future


def opt(a, n, d=None):
    return a[a.index(n) + 1] if n in a else d


BARS_JS = """(async()=>{const c=%s;const A=window.TradingViewApi;const b=c.getStudyById(c.getAllStudies()[0].id)._study.series().bars();const o=[];
  for(let i=Math.max(b.firstIndex(),b.lastIndex()-%d+1);i<=b.lastIndex();i++){const v=b.valueAt(i);if(v)o.push([v[0],v[2],v[3]])}
  let n=0;for(let i=0;i<A.chartsCount();i++)if(A.chart(i)===c)n=i;
  const cont=[...document.querySelectorAll('.chart-container')][n];const cv=cont.querySelector('canvas').getBoundingClientRect();
  // the shot is taken with the study titles hidden (tv_tab.py shot), so the legend is measured the same way:
  // an expanded legend made the text band start 192 px down on FESX while the picture had one title row (laptop, 17.12.2026)
  let lp=null;try{lp=c._chartWidget.model().model().properties().childs().paneProperties.childs().legendProperties.childs().showStudyTitles;
    if(lp.value()){lp.setValue(false);await new Promise(r=>setTimeout(r,400))}else lp=null}catch(e){lp=null}
  let lg=0;for(const e of cont.querySelectorAll('[data-name=legend-source-item],[data-name=legend-series-item],[class*=legend] [class*=item]')){
    const r=e.getBoundingClientRect();if(r.height>0&&(e.innerText||'').trim()&&r.top<cv.top+cv.height/2)lg=Math.max(lg,r.bottom-cv.top)}
  if(lp)try{lp.setValue(true)}catch(e){}
  return JSON.stringify({bars:o,w:cv.width,h:cv.height,res:c.resolution(),sym:c.symbol(),legend:Math.round(lg)})})()"""
APPLY_JS = """(new Promise(async res=>{const c=%s;const ts=c.getTimeScale();const ps=c.getPanes()[0].getMainSourcePriceScale();
  for(let k=0;k<2;k++){ts.setBarSpacing(%f);ts.setRightOffset(%f);ps.setAutoScale(false);ps.setVisiblePriceRange({from:%f,to:%f});await new Promise(r=>setTimeout(r,900))}
  res(JSON.stringify({bs:ts.barSpacing(),ro:ts.rightOffset(),range:ps.getVisiblePriceRange()}))}))"""


def main():
    a = sys.argv[1:]
    if not a or a[0] not in ("plan", "apply", "restore"):
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    sym = tv_tab.sym_arg(a)
    if a[0] == "plan":
        spec_file, font = opt(a, "--spec"), int(opt(a, "--font", 10))
        spec = json.load(io.open(spec_file, encoding="utf-8"))
        points = json.load(io.open(opt(a, "--points"), encoding="utf-8"))
        with tv_tab.open_chart(sym) as (page, ch, info):
            res = json.loads(page.eval("JSON.stringify({res:%s.resolution()})" % ch))["res"]
            if res not in FRAME:
                raise SystemExit(f"the chart is on {res}; switch it to M15 first: tv_tab.py tf {sym} 15")
            past, future, cap = FRAME[res]
            past, future = int(opt(a, "--past", past)), int(opt(a, "--future", future))
            g = json.loads(page.eval(BARS_JS % (ch, past), await_promise=True))
        bar_s = int(res) * 60
        texts = [x for x in spec if x.get("shape") == "text"]
        if not texts:
            raise SystemExit("no text shapes in the spec")
        txt = max(texts, key=lambda x: len(x.get("text") or ""))
        chars = int((g["w"] - TABLE_W) / (font * CHAR_W))
        lines = wrap_text(" ".join(ln.strip() if ln.startswith("   ") else "\n" + ln for ln in txt["text"].split("\n")).strip("\n").replace(" \n", "\n"), chars)
        zone = [p["price"] for x in spec if x is not txt and x.get("shape") != "fib_retracement" for p in x["points"]]
        poi = [x for x in texts if x is not txt]
        for x in poi:                                        # the time first: the room on the right depends on it
            place_labels([x], points, bar_s, g["h"], 0.0, 0.0)
        labels = [(x["points"][0]["time"], x.get("text") or "", (x.get("overrides") or {}).get("fontsize", 14)) for x in poi]
        labels += [(p["time"], "", 0) for p in points]         # the last point of the path must be inside the frame
        future = fit_future(g["w"], len(g["bars"]), g["bars"][-1][0], labels, future, cap, bar_s)
        title_h = max(TITLE_H, g.get("legend", 0) + 6)      # the legend may be expanded: title + one row per indicator
        fr = layout(g["w"], g["h"], g["bars"], [p["price"] for p in points], zone, len(lines), font, future, title_h)
        fr["labels_placed"] = place_labels(poi, points, bar_s, g["h"], fr["lo"], fr["hi"],
                                           {"bs": fr["bs"], "t0": g["bars"][0][0], "pane_w": g["w"], "top_px": fr["band_px"]},
                                           [x for x in spec if x not in texts])
        txt["text"] = "\n".join(lines)
        txt["overrides"] = dict(txt.get("overrides") or {}, fontsize=font, wordWrap=False)
        txt["points"] = [{"time": g["bars"][0][0], "price": round(fr["anchor_price"], 2)}]
        json.dump(spec, io.open(spec_file, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
        fr.update(legend_px=g.get("legend", 0), title_h=title_h, sym=g["sym"], pane=[round(g["w"]), round(g["h"])], lines=len(lines), chars=chars, font=font, past=len(g["bars"]), res=res)
        json.dump(fr, open(opt(a, "--out", os.path.splitext(spec_file)[0] + "_frame.json"), "w"), indent=1)
        print(json.dumps(fr, ensure_ascii=False)); return
    if a[0] == "apply":
        fr = json.load(open([x for x in tv_tab.strip_sym(a)[1:] if not x.startswith("--")][0]))
        with tv_tab.open_chart(sym) as (page, ch, info):
            print(page.eval(APPLY_JS % (ch, fr["bs"], fr["ro"], fr["lo"], fr["hi"]), await_promise=True)); return
    tf = opt(a, "--tf", "5")
    with tv_tab.open_chart(sym) as (page, ch, info):
        print(page.eval("""(new Promise(async res=>{const c=%s;const want=%s;if(c.resolution()!==want){c.setResolution(want);
          for(let i=0;i<40&&c.resolution()!==want;i++)await new Promise(r=>setTimeout(r,250));await new Promise(r=>setTimeout(r,2000));}
          const ts=c.getTimeScale();ts.setBarSpacing(6);ts.setRightOffset(10);c.getPanes()[0].getMainSourcePriceScale().setAutoScale(true);
          await new Promise(r=>setTimeout(r,600));res(c.symbol()+' '+c.resolution()+' everyday view')}))""" % (ch, json.dumps(tf)), await_promise=True))


if __name__ == "__main__":
    main()
