"""The agent's own TradingView tabs (skill daily-trading-plan, section 2).

Michael's rule of 23.11.2026: the analysis runs ONLY in the two tabs he marked with colour - blue (FDAX1! + FESX1!) and
red (ES1! + NQ1!). Both are the layout "INDEX" with two charts each. Every other tab is his and must never be touched:
no symbol or timeframe changes, no drawings, no screenshots, no "bring to front".

This module finds those tabs over CDP by layout (never "the visible tab") and gives the other scripts a page + chart:
  open_chart("FESX")  -> (page, "window.TradingViewApi.chart(1)", info)     context manager
  shot(page, png, chart=N) -> screenshot of that tab in the background: the tab Michael is looking at stays in front

usage (tradingview-mcp venv python, -B):
  tv_tab.py list                      all chart tabs: which are the agent's, which are Michael's
  tv_tab.py eval  <SYM|eu|us> "<js>"  run JS in the agent tab (CHART in the js is replaced by the chart expression)
  tv_tab.py shot  <SYM|eu|us> out.png [--pane]   background screenshot of the tab; --pane crops the chart of SYM
  tv_tab.py warm                      agent tabs never shown since TradingView started are tiny: show each for 3 s in TV's own
                                      tab strip and return the tab that was open. Only while the TradingView window is NOT in
                                      focus; exit 3 = Michael is working in TradingView, nothing switched
  tv_tab.py repair <eu|us>            put the group's two instruments back on the charts of the agent tab (after a restart
                                      TradingView may show the same symbol on both)
  tv_tab.py tf    <SYM> <5|30|60|...>  set the timeframe of that chart and wait for the bars
  tv_tab.py reset <SYM>               reset the chart view (instead of the alt+r hotkey, which needs the tab in front)
SYM is FDAX, FESX, ES or NQ (a full symbol like EUREX:FDAX1! works too).
"""
import sys, json, os, time, base64
from contextlib import contextmanager

sys.path.insert(0, next((p for p in (os.environ.get("TVMCP_SRC", ""), os.path.expanduser(r"~\AppData\Local\tradingview-mcp\src"), os.path.expanduser(r"~\Projects\tradingview-mcp\src")) if p and os.path.isdir(p)), ""))  # tvmcp sources: TVMCP_SRC, then the usual install folders
CDP = "http://127.0.0.1:9223"
HERE = os.path.dirname(os.path.abspath(__file__))
CONFIG = os.path.join(os.path.dirname(HERE), "templates", "tv_tabs.json")
DEFAULT = {
    "layout_id": "f1tl31wu", "layout_name": "INDEX",
    "tabs": {
        "eu": {"color": "blue", "symbols": ["EUREX:FDAX1!", "EUREX:FESX1!"]},
        "us": {"color": "red", "symbols": ["CME_MINI:ES1!", "CME_MINI:NQ1!"]},
    },
}
ALIASES = {"FDAX": "EUREX:FDAX1!", "FESX": "EUREX:FESX1!", "ES": "CME_MINI:ES1!", "NQ": "CME_MINI:NQ1!"}

INFO_JS = """(()=>{const A=window.TradingViewApi;if(!A)return null;const o=[];
 for(let i=0;i<A.chartsCount();i++){const c=A.chart(i);o.push({symbol:c.symbol(),resolution:c.resolution()})}
 let name=null;try{name=A.layoutName&&A.layoutName()}catch(e){}
 return JSON.stringify({layout:location.pathname.split('/').filter(Boolean).pop(),name,active:A.activeChartIndex(),charts:o,
   visible:document.visibilityState,focus:document.hasFocus(),w:innerWidth,h:innerHeight})})()"""


def config():
    cfg = dict(DEFAULT)
    if os.path.exists(CONFIG):
        cfg.update(json.load(open(CONFIG, encoding="utf-8")))
    return cfg


def full_symbol(sym):
    s = sym.upper().rstrip("!")
    s = s[:-1] if s.endswith("1") and s[:-1] in ALIASES else s
    full = ALIASES.get(s, sym)
    # the symbol as this computer's agent tabs spell it (one account may show CME_MINI_DL:ES1! instead of CME_MINI:ES1!)
    tick = full.split(":")[-1].upper()
    for t in config()["tabs"].values():
        for c in t["symbols"]:
            if c.split(":")[-1].upper() == tick:
                return c
    return full


def layout_ids(cfg):
    """Layout ids and names of the agent tabs: one shared layout (playcoach) or one per tab (tabs.<g>.layout_id / layout_name)."""
    ids = {cfg.get("layout_id")} | {t.get("layout_id") for t in cfg["tabs"].values()}
    names = {cfg.get("layout_name")} | {t.get("layout_name") for t in cfg["tabs"].values()}
    return ids - {None, ""}, names - {None, ""}


def group_of(key, cfg=None):
    """'eu' / 'us' for a group name or a symbol."""
    cfg = cfg or config()
    if key.lower() in cfg["tabs"]:
        return key.lower()
    full = full_symbol(key)
    for g, t in cfg["tabs"].items():
        if full in t["symbols"]:
            return g
    raise SystemExit(f"{key}: not one of the agent's instruments {[s for t in cfg['tabs'].values() for s in t['symbols']]}")


def pick(tabs, group, cfg):
    """Choose the agent tab of `group` among chart tabs [{'layout','name','charts':[{'symbol',..}]}, ...].
    Only tabs of the agent layout qualify. Returns (index, problem): index is None when nothing can be used."""
    ids, names = layout_ids(cfg)
    own = [i for i, t in enumerate(tabs) if t.get("layout") in ids or (t.get("name") and t.get("name") in names)]
    if not own:
        return None, f"no tab with the layout {cfg['layout_name']} ({cfg['layout_id']}) is open"
    want = set(cfg["tabs"][group]["symbols"])
    other = set(s for g, t in cfg["tabs"].items() if g != group for s in t["symbols"])
    syms = lambda i: set(c["symbol"] for c in tabs[i]["charts"])
    exact = [i for i in own if syms(i) & want]
    if len(exact) == 1:
        return exact[0], None
    if len(exact) > 1:
        return exact[0], f"{len(exact)} tabs of the layout show {group} instruments; the first one is used"
    free = [i for i in own if not (syms(i) & other)]
    if free:
        return None, (f"the layout {cfg['layout_name']} is open, but no tab shows {sorted(want)}: "
                      f"put these symbols on its two charts (tab {group}, {cfg['tabs'][group]['color']}) and retry")
    return None, f"every {cfg['layout_name']} tab shows the other group's instruments; the {cfg['tabs'][group]['color']} tab is missing"


def chart_index(tab, sym):
    full = full_symbol(sym)
    for i, c in enumerate(tab["charts"]):
        if c["symbol"] == full:
            return i
    return None


def scan():
    """[(target, info)] for every chart tab that answers."""
    from tvmcp.desktop.driver import _chart_targets, _Cdp, DesktopPage
    out = []
    for t in _chart_targets(CDP):
        try:
            c = _Cdp(t["webSocketDebuggerUrl"], timeout=8)
        except Exception:
            continue
        try:
            raw = DesktopPage(c).eval(INFO_JS)
            if raw:
                out.append((t, json.loads(raw)))
        except Exception:
            pass
        finally:
            c.close()
    return out


@contextmanager
def open_tab(key):
    """Page of the agent tab for a group ('eu'/'us') or a symbol. Never falls back to another tab."""
    from tvmcp.desktop.driver import _Cdp, DesktopPage
    cfg = config()
    group = group_of(key, cfg)
    found = scan()
    i, problem = pick([info for _, info in found], group, cfg)
    if i is None:
        raise SystemExit("agent tab not found: " + problem + ". Nothing was touched.")
    if problem:
        print("warning:", problem, file=sys.stderr)
    target, info = found[i]
    c = _Cdp(target["webSocketDebuggerUrl"], timeout=40)
    try:
        yield DesktopPage(c), dict(info, group=group, target=target["id"])
    finally:
        c.close()


@contextmanager
def open_chart(sym):
    """(page, js expression of the chart showing `sym`, info). The chart is found by symbol inside the agent tab."""
    with open_tab(sym) as (page, info):
        n = chart_index(info, sym)
        if n is None:
            raise SystemExit(f"the {info['group']} tab has no chart with {full_symbol(sym)}: it shows "
                             f"{[c['symbol'] for c in info['charts']]}. Nothing was touched.")
        yield page, "window.TradingViewApi.chart(%d)" % n, dict(info, chart=n)


def sym_arg(argv=None, default=None):
    """The instrument from --sym (FDAX | FESX | ES | NQ); `default` is used when the option is absent."""
    argv = sys.argv if argv is None else argv
    if "--sym" in argv:
        return argv[argv.index("--sym") + 1]
    if default:
        return default
    raise SystemExit("say which instrument: --sym FDAX | FESX | ES | NQ (the scripts work only in the agent's tabs)")


def strip_sym(argv):
    """argv without the --sym option."""
    a = list(argv)
    if "--sym" in a:
        i = a.index("--sym"); del a[i:i + 2]
    return a


SHOT_JS = """(new Promise(async res=>{try{const A=window.TradingViewApi;
  const els=[...document.querySelectorAll('.chart-container')];const cv0=els[0].querySelector('canvas');
  const real=cv0.width/cv0.getBoundingClientRect().width;                      // the ratio the chart canvases were really painted with
  const desc=Object.getOwnPropertyDescriptor(window,'devicePixelRatio');const was=window.devicePixelRatio;
  const fix=desc&&Math.abs(was-real)>0.01;                                      // a background tab reports a doubled devicePixelRatio
  if(fix)Object.defineProperty(window,'devicePixelRatio',{get:()=>real,set:()=>{},configurable:true,enumerable:true});
  const hide=%s;const undo=[];
  for(let i=0;i<A.chartsCount();i++){const c=A.chart(i);
    try{const lp=c._chartWidget.model().model().properties().childs().paneProperties.childs().legendProperties.childs().showStudyTitles;
      if(lp.value()){lp.setValue(false);undo.push(()=>lp.setValue(true))}}catch(e){}
    for(const s of c.getAllStudies()){const on=hide.includes('+'+s.name);if(!on&&!hide.includes(s.name))continue;
      try{const st=c.getStudyById(s.id);if(st.isVisible()!==on){st.setVisible(on);undo.push(()=>st.setVisible(!on))}}catch(e){}}}
  if(undo.length)await new Promise(r=>setTimeout(r,700));
  let cv;try{cv=await A.takeClientScreenshot()}finally{if(fix)Object.defineProperty(window,'devicePixelRatio',desc);for(const u of undo)try{u()}catch(e){}}
  res(JSON.stringify({w:cv.width,h:cv.height,ratio:real,dpr_was:was,dpr_now:window.devicePixelRatio,
    rects:els.map(e=>{const r=e.getBoundingClientRect();return [r.left,r.top,r.width,r.height]}),data:cv.toDataURL('image/png')}))
 }catch(e){res(JSON.stringify({error:String(e)}))}}))"""
MIN_PANE = 480        # css px: a tab that was never shown after TradingView started has tiny charts (about 400 px);
                      # a shown chart next to an open side panel is narrower than 600 (laptop 17.12.2026: 566 px)
GREY_TOL = 3          # the border grey differs by a step between machines (laptop 17.12.2026: 33,33,33 for 34,34,34)


def _is(p, G):
    return abs(p[0] - G[0]) <= GREY_TOL and abs(p[1] - G[1]) <= GREY_TOL and abs(p[2] - G[2]) <= GREY_TOL


def geometry_boxes(rects, size):
    """Chart boxes from the layout geometry when the border lines are not found. The scale comes from the picture itself:
    the screenshot is not always painted at the ratio of the chart canvases (laptop 17.12.2026: 2314 px for 1343 css px)."""
    W, H = size
    L = min(r[0] for r in rects); T = min(r[1] for r in rects); R = max(r[0] + r[2] for r in rects)
    k = W / (R - L + 20)                                # 10 css px of margin on each side
    pad = round(10 * k); foot = H - round(60 * k)
    head = max(0, foot - round(max(r[1] - T + r[3] for r in rects) * k))
    return [(max(0, round(pad + (r[0] - L) * k)), head, min(W, round(pad + (r[0] - L + r[2]) * k)), foot) for r in rects]


def chart_boxes(im, n):
    """Pixel boxes of the n charts inside TradingView's client screenshot, left to right.
    Every chart is framed by border lines: light grey (245,245,245) in the light theme, dark grey (34,34,34) in the
    dark one (laptop, 08.12.2026); the charts lie between those lines."""
    for g in ((245, 245, 245), (34, 34, 34)):
        b = _chart_boxes(im, n, g)
        if b:
            return b
    return None


def _chart_boxes(im, n, G):
    rgb = im.convert("RGB"); W, H = rgb.size; px = rgb.load()
    rows = [y for y in range(H) if sum(_is(px[x, y], G) for x in range(0, W, 9)) > 0.5 * len(range(0, W, 9))]
    if len(rows) < 2:
        return None
    top, bottom = rows[0], rows[-1]
    ys = range(top + 12, bottom - 12, 7)
    cols = [x for x in range(W) if sum(_is(px[x, y], G) for y in ys) > 0.9 * len(ys)]
    boxes, prev = [], None
    for x in cols + [None]:
        if prev is not None and x is not None and x - prev > 200:
            boxes.append((prev + 1, top + 1, x, bottom))
        if x is not None:
            prev = x
    return boxes if len(boxes) == n else None


def shot(page, path, chart=None):
    """Screenshot of the agent tab WITHOUT bringing it to front (TradingView's own client screenshot).
    chart=N crops chart N (pane + price and time scales); otherwise the whole layout is saved."""
    from PIL import Image
    hide = config().get("shot_hide_studies", [])          # names to hide for the shot; "+name" = show for the shot
    d = json.loads(page.eval(SHOT_JS.replace("%s", json.dumps(hide), 1), await_promise=True))
    if d.get("error"):
        raise SystemExit("screenshot failed: " + d["error"])
    if d["rects"] and min(r[2] for r in d["rects"]) < MIN_PANE and chart is not None and d["rects"][chart][2] < MIN_PANE:
        raise SystemExit(f"the chart is only {round(d['rects'][chart][2])} px wide: this tab has not been shown since TradingView "
                         "started. Run `tv_tab.py warm` (it shows the tab for a few seconds while the TradingView window is not in focus).")
    with open(path, "wb") as f:
        f.write(base64.b64decode(d["data"].split(",", 1)[1]))
    out = {"size": [d["w"], d["h"]], "ratio": round(d["ratio"], 3), "dpr_restored": abs(d["dpr_was"] - d["dpr_now"]) < 1e-6}
    if chart is not None:
        im = Image.open(path)
        boxes = chart_boxes(im, len(d["rects"]))
        if not boxes:                                   # fall back to the layout geometry
            boxes = geometry_boxes(d["rects"], im.size)
            out["crop"] = "by geometry (borders not found)"
        order = sorted(range(len(d["rects"])), key=lambda i: d["rects"][i][0])
        box = boxes[order.index(chart)]
        im.crop(box).save(path); out["pane"] = [box[2] - box[0], box[3] - box[1]]
    return out


FRONT_JS = "(new Promise(res=>{let n=0;const f=()=>{n++;requestAnimationFrame(f)};requestAnimationFrame(f);setTimeout(()=>res(n),400)}))"


SHELL_JS = """(()=>{const tabs=[...document.querySelectorAll('.tab')];if(!tabs.length)return null;
  return JSON.stringify({focus:document.hasFocus(),tabs:tabs.map(e=>({id:e.id,active:e.classList.contains('active'),
    title:(e.innerText||'').trim().replace(/\\s+/g,' ')}))})})()"""
CLICK_JS = """(()=>{const e=document.getElementById(%s);if(!e)return 'missing';const r=e.getBoundingClientRect();
  const o={bubbles:true,cancelable:true,view:window,clientX:r.left+r.width/2,clientY:r.top+r.height/2,button:0};
  for(const t of ['pointerdown','mousedown','pointerup','mouseup','click'])e.dispatchEvent(new (t.startsWith('pointer')?PointerEvent:MouseEvent)(t,o));
  return 'clicked'})()"""


def shell_page():
    """The page of TradingView Desktop that holds the tab strip (not a chart)."""
    import urllib.request
    from tvmcp.desktop.driver import _Cdp, DesktopPage
    for t in json.load(urllib.request.urlopen(CDP + "/json/list", timeout=5)):
        if t.get("type") != "page" or "tradingview.com" in (t.get("url") or ""):
            continue
        try:
            c = _Cdp(t["webSocketDebuggerUrl"], timeout=6)
        except Exception:
            continue
        try:
            raw = DesktopPage(c).eval(SHELL_JS)
        except Exception:
            raw = None
        if raw:
            return c, DesktopPage(c), json.loads(raw)
        c.close()
    return None, None, None


def small_agent_tabs(cfg=None):
    """Groups whose agent tab has tiny charts (never laid out since TradingView started)."""
    from tvmcp.desktop.driver import _Cdp, DesktopPage
    cfg = cfg or config(); found = scan(); infos = [i for _, i in found]; out = []
    win = None                                          # width of the TradingView window now, from the tab strip page
    try:
        sc, sp, _ = shell_page()
        if sp:
            try:
                win = float(sp.eval("innerWidth"))
            finally:
                sc.close()
    except Exception:
        win = None
    for g in cfg["tabs"]:
        k, _ = pick(infos, g, cfg)
        if k is None:
            continue
        c = _Cdp(found[k][0]["webSocketDebuggerUrl"], timeout=8)
        try:
            w, iw, sw = json.loads(DesktopPage(c).eval("(()=>{const e=document.querySelector('.chart-container');"
                                    "return JSON.stringify([e?e.getBoundingClientRect().width:0,innerWidth,screen.availWidth])})()"))
        finally:
            c.close()
        # tiny charts (never shown) or a stale layout: the tab was last laid out for a smaller window than TradingView has now
        # (laptop 08.12.2026: 1440 px of a 1920 px window, the plan pane came out 667 px wide instead of about 900).
        # The window is measured, not the screen: a window that is not maximised is not a stale layout (17.12.2026).
        if w < MIN_PANE or (win and iw < 0.85 * win):
            out.append((g, round(w)))
    return out


def strip_group(title, cfg=None):
    """Group ('eu'/'us') of a tab in TradingView's tab strip, or None. The title is "<...> / <layout name>" on playcoach and
    only the symbol of the active chart ("ES1!", "FESX1!") on the laptop."""
    cfg = cfg or config()
    for g, t in cfg["tabs"].items():
        names = {t.get("layout_name"), cfg.get("layout_name")} - {None, ""}
        if any(title.endswith("/ " + n) for n in names):
            return g
        ticks = {x.split(":")[-1].upper() for x in t["symbols"]}       # the strip shows the symbol of the ACTIVE chart
        if title.strip().upper().split(" ")[0] in ticks:
            return g
    return None


def warm(wait=3.0):
    """Agent tabs that were never shown since TradingView started have tiny charts, and a background tab cannot resize.
    The only cure is to show such a tab once. This switches to every INDEX tab in TradingView's own tab strip for a few
    seconds and then returns the tab that was open. It is done ONLY while the TradingView window is not in focus
    (Michael is not working in it right now); otherwise nothing is touched and the exit code is 3."""
    cfg = config()
    small = small_agent_tabs(cfg)
    if not small:
        print("agent tabs are full size; nothing switched"); return 0
    c, page, st = shell_page()
    if not page:
        print("tab strip not found; nothing switched"); return 2
    try:
        if st["focus"]:
            print("TradingView window is in focus - Michael is working in it; nothing switched. Small tabs:", small); return 3
        home = next((t for t in st["tabs"] if t["active"]), None)
        mine = [t for t in st["tabs"] if strip_group(t["title"], cfg) and not t["active"]]
        if not mine:
            print("no other agent tab in the tab strip (titles:", [t["title"][:30] for t in st["tabs"]], ")"); return 2
        for t in mine:
            if json.loads(page.eval(SHELL_JS))["focus"]:
                print("TradingView window came into focus - stopping"); break
            print("show", t["title"][:40], "->", page.eval(CLICK_JS % json.dumps(t["id"])))
            time.sleep(wait)
        if home:
            print("back to", home["title"][:40], "->", page.eval(CLICK_JS % json.dumps(home["id"])))
            time.sleep(1.0)
    finally:
        c.close()
    left = small_agent_tabs(cfg)
    print("still small:" if left else "agent tabs are full size now", left if left else "")
    return 3 if left else 0


def repair_symbols(group):
    """The two agent tabs share one layout, and after a restart TradingView may restore both charts of a tab with the
    same symbol. Put the group's instruments back: chart 0 = first symbol, chart 1 = second. Only the agent tab is touched."""
    cfg = config(); want = cfg["tabs"][group]["symbols"]
    with open_tab(group) as (page, info):
        have = [c["symbol"] for c in info["charts"]]
        if have[:len(want)] == want:
            return "symbols ok: " + " | ".join(have)
        js = """(new Promise(async res=>{const A=window.TradingViewApi;const want=%s;const log=[];
          for(let i=0;i<want.length&&i<A.chartsCount();i++){const c=A.chart(i);if(c.symbol()!==want[i]){log.push(c.symbol()+' -> '+want[i]);c.setSymbol(want[i]);
            for(let k=0;k<40&&c.symbol()!==want[i];k++)await new Promise(r=>setTimeout(r,250));}}
          await new Promise(r=>setTimeout(r,1500));res(log.join('; ')+' | now: '+[...Array(A.chartsCount()).keys()].map(i=>A.chart(i).symbol()).join(' | '))}))""" % json.dumps(want)
        return "symbols repaired: " + page.eval(js, await_promise=True)


def main():
    a = sys.argv[1:]
    if not a:
        raise SystemExit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    cfg = config()
    if a[0] == "list":
        found = scan(); infos = [i for _, i in found]
        mine = {g: pick(infos, g, cfg) for g in cfg["tabs"]}
        for k, (t, i) in enumerate(found):
            role = next((f"AGENT {g} ({cfg['tabs'][g]['color']})" for g, (idx, _) in mine.items() if idx == k), "Michael's - do not touch")
            print(f"{role:28} layout {i['layout']} {i.get('name')!s:10} " + " | ".join(f"{c['symbol']} {c['resolution']}" for c in i["charts"])
                  + f"  active={i['active']} {i['w']}x{i['h']} focus={i['focus']}")
        for g, (idx, problem) in mine.items():
            if problem:
                print(f"{g}: {problem}")
        return
    if a[0] == "eval":
        with open_tab(a[1]) as (page, info):
            n = chart_index(info, a[1])
            js = a[2].replace("CHART", "window.TradingViewApi.chart(%d)" % (n or 0))
            print(page.eval(js, await_promise=True)); return
    if a[0] == "shot":
        with open_tab(a[1]) as (page, info):
            n = chart_index(info, a[1]) if "--pane" in a else None
            if "--pane" in a and n is None:
                raise SystemExit("--pane needs an instrument (FDAX | FESX | ES | NQ), not a group")
            print("shot", a[2], info["group"], shot(page, a[2], chart=n))
        return
    if a[0] == "warm":
        sys.exit(warm())
    if a[0] == "repair":
        print(repair_symbols(group_of(a[1], cfg))); return
    if a[0] == "tf":
        with open_chart(a[1]) as (page, chart, info):
            js = """(new Promise(async res=>{const c=%s;const want=%s;if(c.resolution()!==want){c.setResolution(want);
              for(let i=0;i<40&&c.resolution()!==want;i++)await new Promise(r=>setTimeout(r,250));await new Promise(r=>setTimeout(r,2500));}
              const b=c.getStudyById(c.getAllStudies()[0].id)._study.series().bars();
              res(c.symbol()+' '+c.resolution()+' bars='+(b.lastIndex()-b.firstIndex()+1))}))""" % (chart, json.dumps(a[2]))
            print(page.eval(js, await_promise=True)); return
    if a[0] == "reset":
        with open_chart(a[1]) as (page, chart, info):
            print(page.eval("(()=>{const c=%s;try{c.executeActionById('chartReset');return 'reset '+c.symbol()}catch(e){return 'ERR '+e}})()" % chart)); return
    raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
