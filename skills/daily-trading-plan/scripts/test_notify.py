"""Checks of tv_notify.py without Telegram (the Bot API call is replaced).
usage: <venv python> -B test_notify.py"""
import sys, os, json, tempfile, subprocess
HERE = os.path.dirname(os.path.abspath(__file__))
TMP = tempfile.mkdtemp(prefix="tda-notify-")
os.environ["TDA_NOTIFY_DIR"] = TMP
os.environ.pop("TDA_TG_TOKEN", None)
sys.path.insert(0, HERE)
import tv_notify as m

TOKEN = "123456:SECRET-token-value"
calls = []


def fake_post(method, fields, files=None, timeout=30):
    calls.append((method, dict(fields), sorted(files) if files else None))
    if str(fields.get("chat_id")) == "666":
        raise RuntimeError(m.mask("403: Forbidden: bot was blocked by the user (bot%s)" % TOKEN))
    return {"ok": True, "result": []}


m._post = fake_post
PLAN = {"date": "2026-11-27", "symbol": "ES1!", "session": "NY RTH 16:30–23:00 (Киев)", "run_at": "2026-11-27T15:45:00+02:00",
        "bias": "Bearish", "summary": "IB short → IB1 · Short: 7086 → 6992 → 6898 · отмена выше 7150",
        "ib": {"side": "SHORT", "reach": "IB1", "window": "16:30–18:30", "in_adr": True, "poi": "POI-1", "why": "x"},
        "theses": [{"thesis": "Bias", "plan": "Short"}, {"thesis": "Отмена", "plan": "закрытие H1 выше 7150"}]}
SKIP = {"date": "2026-11-26", "symbol": "NQ1!", "session": "NY RTH 16:30–23:00 (Киев)", "run_at": "2026-11-26T15:59:36+02:00",
        "status": "skipped", "bias": "Нет плана", "summary": "План пропущен: День благодарения", "reason": "NYSE закрыта.", "next": "Следующий план — 27.11."}


def cfg(chats, token=TOKEN):
    m._token_for_mask[0] = token
    return {"path": os.path.join(TMP, "telegram.json"), "exists": True, "token": token, "chats": chats}


# 0) helpers
assert m.sym_code("CME_MINI:ES1!") == "ES" and m.sym_code("FDAX1!") == "FDAX" and m.sym_code("nq") == "NQ"
assert m.doc_id(PLAN) == "2026-11-27_ES" and m.plan_link("2026-11-27_ES").endswith("#2026-11-27-ES")
t = m.message(PLAN)
print(t)
assert t.splitlines()[0] == "ES1! · пт 27.11.2026 · NY RTH 16:30–23:00 (Киев)"
assert "Окно от IB: SHORT до IB1, 16:30–18:30, в ADR" in t and "Отмена: закрытие H1 выше 7150" in t
assert t.splitlines()[-1] == "План на доске: https://claude.ai/artifact/7jKxzphbLp3jne2UU67UjE#2026-11-27-ES"
s = m.message(SKIP)
assert "План пропущен: День благодарения" in s and "NYSE закрыта." in s and s.endswith("#2026-11-26-NQ")
long = dict(PLAN, summary="x" * 5000)
lt = m.message(long, 1024)
assert len(lt) <= 1024 and lt.endswith("#2026-11-27-ES"), len(lt)
print(0, "ok")

# 1) not configured: no token, no chats, the example placeholder
out, code = m.cmd_send(PLAN, cfg=cfg([], ""))
assert code == 3 and out["status"] == "not_configured" and out["why"] == "нет токена"
out, code = m.cmd_send(PLAN, cfg=cfg([]))
assert code == 3 and out["why"] == "нет получателей"
with open(os.path.join(TMP, "telegram.json"), "w", encoding="utf-8") as f:
    json.dump({"token": "<from @BotFather>", "chats": [{"id": 1, "name": "a"}, {"id": "x"}]}, f)
c = m.load_config()
assert c["token"] == "" and [x["id"] for x in c["chats"]] == [1]
print(1, "ok")

# 2) send: symbol filter, photo vs text, skipped notices, a blocked chat, the token masked
photo = os.path.join(TMP, "shot.png")
open(photo, "wb").write(b"\x89PNG fake")
chats = [{"id": 111, "name": "Майкл"}, {"id": 222, "name": "Папа", "symbols": ["ES", "NQ"], "skipped": False},
         {"id": 333, "name": "Европа", "symbols": ["FDAX"]}, {"id": 444, "name": "Без фото", "photo": False}, {"id": 666, "name": "Заблокировал"}]
calls.clear()
out, code = m.cmd_send(PLAN, photo, cfg=cfg(chats))
print(2, json.dumps(out, ensure_ascii=False))
assert code == 4 and out["status"] == "failed"
assert [x["id"] for x in out["sent"]] == [111, 222, 444] and [x["how"] for x in out["sent"]] == ["photo", "photo", "text"]
assert [x["id"] for x in out["skipped"]] == [333] and [x["id"] for x in out["failed"]] == [666]
assert TOKEN not in json.dumps(out) and "<token>" in out["failed"][0]["error"]
assert [c_[0] for c_ in calls] == ["sendPhoto", "sendPhoto", "sendMessage", "sendPhoto"] and calls[0][2] == ["photo"]
assert calls[0][1]["caption"].endswith("#2026-11-27-ES")

# 3) the same plan again: nothing new; the failed chat is retried; --force sends to all
calls.clear()
out, code = m.cmd_send(PLAN, photo, cfg=cfg(chats))
assert [x["id"] for x in out["sent"]] == [] and [x["id"] for x in out["failed"]] == [666]
assert sorted(x["id"] for x in out["skipped"] if x["why"] == "уже отправлено") == [111, 222, 444]
out, code = m.cmd_send(PLAN, photo, force=True, cfg=cfg(chats[:2]))
assert code == 0 and [x["id"] for x in out["sent"]] == [111, 222]
#    a re-run with a new run_at is an update: sent again, marked
out, code = m.cmd_send(dict(PLAN, run_at="2026-11-27T16:05:00+02:00"), cfg=cfg(chats[:2]))
assert code == 0 and [x["id"] for x in out["sent"]] == [111, 222] and out["text"].startswith("Обновлено. ")
log = json.load(open(os.path.join(TMP, "sent.json"), encoding="utf-8"))
assert log["2026-11-27_ES"]["run_at"] == "2026-11-27T16:05:00+02:00" and log["2026-11-27_ES"]["chats"] == ["111", "222"]
print(3, "ok")

# 4) a skipped notice goes only to chats that want it; dry run sends nothing and writes no log
calls.clear()
out, code = m.cmd_send(SKIP, cfg=cfg(chats[:2]), dry=True)
assert code == 0 and [x["id"] for x in out["sent"]] == [111] and [x["id"] for x in out["skipped"]] == [222] and not calls
assert "2026-11-26_NQ" not in json.load(open(os.path.join(TMP, "sent.json"), encoding="utf-8"))
print(4, "ok")

# 5) CLI: not configured -> exit 3 and JSON, no network
env = dict(os.environ, TDA_NOTIFY_DIR=tempfile.mkdtemp(prefix="tda-notify-empty-"))
doc = os.path.join(TMP, "doc.json")
json.dump(PLAN, open(doc, "w", encoding="utf-8"), ensure_ascii=False)
r = subprocess.run([sys.executable, "-B", os.path.join(HERE, "tv_notify.py"), "send", "--doc-file", doc, "--dry-run"],
                   capture_output=True, text=True, encoding="utf-8", env=env)
assert r.returncode == 3, (r.returncode, r.stderr)
assert json.loads(r.stdout)["status"] == "not_configured"
print("all tv_notify tests passed")
