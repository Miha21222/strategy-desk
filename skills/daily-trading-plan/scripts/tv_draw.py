"""Create / remove drawings with full override templates on the chart of an instrument in the agent's own tab.
usage: tv_draw.py create <spec.json>   -> prints created ids (json)
       tv_draw.py remove id1 id2 ...
       --sym FDAX | FESX | ES | NQ   required: the instrument (the agent tab and the chart are found by it)
spec.json: [{"shape":"rectangle","points":[{"time":..,"price":..},..],"text":"..","overrides":{...},"lock":false}, ...]
"""
import sys, json, time, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tv_tab
ARGV = tv_tab.strip_sym(sys.argv)                     # --sym FDAX | FESX | ES | NQ picks the agent tab and the chart in it
JS = """
(new Promise(async (resolve) => {
  const specs = __SPECS__;
  const ch = __CHART__;
  const out = [];
  for (const p of specs) {
    const before = new Set(ch.getAllShapes().map(s => s.id));
    const opts = {shape: p.shape, lock: !!p.lock, disableSelection: false, overrides: p.overrides || {}};
    if (p.text != null) opts.text = p.text;
    try {
      if (p.points.length === 1) ch.createShape(p.points[0], opts);
      else ch.createMultipointShape(p.points, opts);
    } catch (e) { out.push({error: String(e), spec: p.shape}); continue; }
    let created = [];
    for (let i = 0; i < 20; i++) {
      created = ch.getAllShapes().filter(s => !before.has(s.id));
      if (created.length) break;
      await new Promise(r => setTimeout(r, 100));
    }
    out.push({shape: p.shape, text: p.text || null, ids: created.map(s => s.id)});
  }
  resolve(JSON.stringify(out));
}))
"""
with tv_tab.open_chart(tv_tab.sym_arg()) as (page, CHART, info):
    if ARGV[1] == "create":
        specs = json.load(open(ARGV[2], encoding="utf-8"))
        print(page.eval(JS.replace("__SPECS__", json.dumps(specs, ensure_ascii=False)).replace("__CHART__", CHART), await_promise=True))
    elif ARGV[1] == "remove":
        ids = ARGV[2:]
        print(page.eval("(()=>{const ch=__CHART__;const r=[];for(const id of %s){try{ch.removeEntity(id);r.push(id)}catch(e){r.push('ERR '+id)}}return JSON.stringify(r)})()".replace("__CHART__", CHART) % json.dumps(ids)))

