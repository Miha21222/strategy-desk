"""Telegram notices about fresh plans on the hypotheses board (SKILL.md section 6, item 5).

The bot token and the recipients live outside the skill, in %USERPROFILE%\\.tvmcp\\notify\\telegram.json
(Michael fills it in himself; the token is never written into the skill, its package or the chat):
  {"token": "<from @BotFather>",
   "chats": [{"id": 123456789, "name": "Michael"},
             {"id": 987654321, "name": "Dad", "symbols": ["ES", "NQ"], "photo": true, "skipped": false}]}
  symbols  - which instruments this person gets (FDAX, FESX, ES, NQ); missing = all four
  photo    - send the H1 screenshot with the text (default true); the link alone needs board access
  skipped  - also send "plan skipped" notices (default true)
The token may also come from the environment variable TDA_TG_TOKEN.

usage (<venv python> -B tv_notify.py ...):
  who                         people who wrote /start to the bot: their chat id for the config
  test [--dry-run]            a test message to every chat in the config
  send --doc-file <doc.json> [--photo <png>] [--dry-run] [--force]
                              one notice for one board document (the `data` written to hypotheses);
                              a document already sent with the same run_at is not sent again
exit codes: 0 sent or nothing to send, 3 not configured (no file or no token / no chats), 4 some sends failed.
Output: one JSON object on stdout. The token never appears in it."""
import sys, os, json, re, time, uuid, argparse, datetime
import urllib.request, urllib.error

NOTIFY_DIR = os.environ.get("TDA_NOTIFY_DIR", os.path.join(os.path.expanduser("~"), ".tvmcp", "notify"))
BOARD_URL = "https://claude.ai/artifact/7jKxzphbLp3jne2UU67UjE"
API = "https://api.telegram.org"
CAPTION_MAX = 1024
TEXT_MAX = 4096
DAYS = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"]
_token_for_mask = [""]


def mask(s):
    s = str(s)
    t = _token_for_mask[0]
    return s.replace(t, "<token>") if t else s


def load_config(path=None):
    path = path or os.path.join(NOTIFY_DIR, "telegram.json")
    cfg = {}
    if os.path.exists(path):
        with open(path, encoding="utf-8-sig") as f:
            cfg = json.load(f)
    token = os.environ.get("TDA_TG_TOKEN") or cfg.get("token") or ""
    if token.startswith("<"):
        token = ""                                   # the placeholder from the example file
    chats = [c for c in cfg.get("chats", []) if isinstance(c, dict) and str(c.get("id", "")).lstrip("-").isdigit()]
    _token_for_mask[0] = token
    return {"path": path, "exists": os.path.exists(path), "token": token, "chats": chats}


def sym_code(symbol):
    """'ES1!' / 'CME_MINI:ES1!' / 'ES' -> 'ES'."""
    s = str(symbol or "").upper().split(":")[-1]
    return re.sub(r"[^A-Z]", "", s.replace("1!", ""))


def doc_id(doc):
    return "%s_%s" % (doc.get("date", ""), sym_code(doc.get("symbol")))


def plan_link(did):
    return BOARD_URL + "#" + re.sub(r"[^A-Za-z0-9-]", "-", did)


def nice_date(d):
    try:
        dt = datetime.date.fromisoformat(str(d))
        return "%s %s" % (DAYS[dt.weekday()], dt.strftime("%d.%m.%Y"))
    except ValueError:
        return str(d or "")


def wants(chat, doc):
    syms = chat.get("symbols")
    if syms and sym_code(doc.get("symbol")) not in [sym_code(x) for x in syms]:
        return False
    if doc.get("status") == "skipped" and chat.get("skipped", True) is False:
        return False
    return True


def message(doc, limit=TEXT_MAX):
    """Plain text (no parse mode, so prices and arrows need no escaping)."""
    did = doc_id(doc)
    head = " · ".join(x for x in [str(doc.get("symbol") or sym_code(doc.get("symbol"))), nice_date(doc.get("date")), str(doc.get("session") or "")] if x)
    lines = [head]
    if doc.get("status") == "skipped":
        lines.append(str(doc.get("summary") or "План пропущен"))
        if doc.get("reason"):
            lines.append(str(doc["reason"]))
        if doc.get("next"):
            lines.append(str(doc["next"]))
    else:
        if doc.get("summary"):
            lines.append(str(doc["summary"]))
        ib = doc.get("ib") if isinstance(doc.get("ib"), dict) else None
        if ib and ib.get("side"):
            part = "Окно от IB: %s до %s" % (ib.get("side"), ib.get("reach") or "IB1")
            if ib.get("window"):
                part += ", " + str(ib["window"])
            if "in_adr" in ib:
                part += ", " + ("в ADR" if ib.get("in_adr") else "сверх ADR")
            lines.append(part)
        for t in doc.get("theses") or []:
            if isinstance(t, dict) and str(t.get("thesis", "")).startswith("Отмена") and t.get("plan"):
                lines.append("Отмена: " + str(t["plan"]))
                break
    lines.append("План на доске: " + plan_link(did))
    text = "\n".join(lines)
    if len(text) > limit:                              # keep the link, cut the middle
        tail = "\n" + lines[-1]
        text = text[: limit - len(tail) - 2].rstrip() + " …" + tail
    return text


def _post(method, fields, files=None, timeout=30):
    """POST to the Bot API; returns the decoded JSON answer. Raises RuntimeError with a masked message."""
    url = "%s/bot%s/%s" % (API, _token_for_mask[0], method)
    if files:
        boundary = uuid.uuid4().hex
        body = b""
        for k, v in fields.items():
            body += ("--%s\r\nContent-Disposition: form-data; name=\"%s\"\r\n\r\n%s\r\n" % (boundary, k, v)).encode("utf-8")
        for k, (name, data, ctype) in files.items():
            body += ("--%s\r\nContent-Disposition: form-data; name=\"%s\"; filename=\"%s\"\r\nContent-Type: %s\r\n\r\n" % (boundary, k, name, ctype)).encode("utf-8")
            body += data + b"\r\n"
        body += ("--%s--\r\n" % boundary).encode("utf-8")
        req = urllib.request.Request(url, data=body, headers={"Content-Type": "multipart/form-data; boundary=" + boundary})
    else:
        req = urllib.request.Request(url, data=json.dumps(fields).encode("utf-8"), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            ans = json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        try:
            ans = json.loads(e.read().decode("utf-8"))
        except Exception:
            raise RuntimeError(mask("HTTP %s" % e.code))
    except Exception as e:                            # network, timeout
        raise RuntimeError(mask("%s: %s" % (type(e).__name__, e)))
    if not ans.get("ok"):
        raise RuntimeError(mask("%s: %s" % (ans.get("error_code"), ans.get("description"))))
    return ans


def send_one(chat, text, photo=None):
    if photo and chat.get("photo", True) and os.path.exists(photo):
        cap = text if len(text) <= CAPTION_MAX else message_cut(text, CAPTION_MAX)
        with open(photo, "rb") as f:
            data = f.read()
        _post("sendPhoto", {"chat_id": chat["id"], "caption": cap},
              {"photo": (os.path.basename(photo), data, "image/png")}, timeout=60)
        return "photo"
    _post("sendMessage", {"chat_id": chat["id"], "text": text, "disable_web_page_preview": True})
    return "text"


def message_cut(text, limit):
    lines = text.split("\n")
    tail = "\n" + lines[-1]
    return text[: limit - len(tail) - 2].rstrip() + " …" + tail


def sent_log_path():
    return os.path.join(NOTIFY_DIR, "sent.json")


def read_log():
    try:
        with open(sent_log_path(), encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return {}


def write_log(log):
    os.makedirs(NOTIFY_DIR, exist_ok=True)
    tmp = sent_log_path() + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(log, f, ensure_ascii=False, indent=1)
    os.replace(tmp, sent_log_path())


def cmd_send(doc, photo=None, dry=False, force=False, cfg=None):
    cfg = cfg or load_config()
    did = doc_id(doc)
    out = {"doc_id": did, "link": plan_link(did), "dry_run": dry, "sent": [], "skipped": [], "failed": []}
    if not cfg["token"] or not cfg["chats"]:
        out.update(status="not_configured", config=cfg["path"],
                   why="нет файла настроек" if not cfg["exists"] else ("нет токена" if not cfg["token"] else "нет получателей"))
        return out, 3
    log = read_log()
    prev = log.get(did, {})
    updated = bool(prev) and prev.get("run_at") != doc.get("run_at")
    text = message(doc)
    if updated:
        text = "Обновлено. " + text
    out["text"] = text
    for chat in cfg["chats"]:
        who = {"id": chat["id"], "name": chat.get("name", "")}
        if not wants(chat, doc):
            out["skipped"].append(dict(who, why="не подписан на этот инструмент или на пропуски"))
            continue
        if not force and not updated and str(chat["id"]) in [str(x) for x in prev.get("chats", [])]:
            out["skipped"].append(dict(who, why="уже отправлено"))
            continue
        if dry:
            out["sent"].append(dict(who, how="photo" if (photo and chat.get("photo", True)) else "text"))
            continue
        try:
            how = send_one(chat, text, photo)
            out["sent"].append(dict(who, how=how))
        except RuntimeError as e:
            out["failed"].append(dict(who, error=str(e)))
        time.sleep(0.1)
    if not dry and out["sent"]:
        ids = [str(x) for x in prev.get("chats", [])] if not updated else []
        ids += [str(s["id"]) for s in out["sent"] if str(s["id"]) not in ids]
        log[did] = {"run_at": doc.get("run_at"), "chats": ids, "at": datetime.datetime.now().astimezone().isoformat(timespec="seconds")}
        write_log(log)
    out["status"] = "failed" if out["failed"] else "ok"
    return out, (4 if out["failed"] else 0)


def cmd_who(cfg=None):
    cfg = cfg or load_config()
    if not cfg["token"]:
        return {"status": "not_configured", "config": cfg["path"], "why": "нет токена"}, 3
    ans = _post("getUpdates", {"limit": 100, "timeout": 0})
    seen = {}
    for u in ans.get("result", []):
        m = u.get("message") or u.get("edited_message") or u.get("my_chat_member") or {}
        c = m.get("chat") or {}
        if "id" in c:
            name = " ".join(x for x in [c.get("first_name"), c.get("last_name")] if x) or c.get("title", "")
            seen[c["id"]] = {"id": c["id"], "name": name, "username": c.get("username", ""), "type": c.get("type", ""),
                             "last_text": str(m.get("text", ""))[:40]}
    known = {str(c["id"]) for c in cfg["chats"]}
    for v in seen.values():
        v["in_config"] = str(v["id"]) in known
    return {"status": "ok", "chats": list(seen.values()),
            "hint": "Нет нужного человека — пусть найдёт бота в Telegram и нажмёт Start, затем повтори who."}, 0


def cmd_test(dry=False, cfg=None):
    cfg = cfg or load_config()
    if not cfg["token"] or not cfg["chats"]:
        return {"status": "not_configured", "config": cfg["path"]}, 3
    text = "Проверка связи: сюда будут приходить ссылки на свежие планы с Доски гипотез.\n" + BOARD_URL
    out = {"status": "ok", "sent": [], "failed": []}
    for chat in cfg["chats"]:
        who = {"id": chat["id"], "name": chat.get("name", "")}
        if dry:
            out["sent"].append(who)
            continue
        try:
            _post("sendMessage", {"chat_id": chat["id"], "text": text, "disable_web_page_preview": True})
            out["sent"].append(who)
        except RuntimeError as e:
            out["failed"].append(dict(who, error=str(e)))
    if out["failed"]:
        out["status"] = "failed"
    return out, (4 if out["failed"] else 0)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Telegram notices about fresh plans")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("who")
    t = sub.add_parser("test")
    t.add_argument("--dry-run", action="store_true")
    s = sub.add_parser("send")
    s.add_argument("--doc-file", required=True)
    s.add_argument("--photo")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--force", action="store_true")
    a = ap.parse_args(argv)
    try:
        if a.cmd == "who":
            out, code = cmd_who()
        elif a.cmd == "test":
            out, code = cmd_test(a.dry_run)
        else:
            with open(a.doc_file, encoding="utf-8-sig") as f:
                doc = json.load(f)
            out, code = cmd_send(doc, a.photo, a.dry_run, a.force)
    except RuntimeError as e:
        out, code = {"status": "failed", "error": str(e)}, 4
    sys.stdout.reconfigure(encoding="utf-8")
    print(json.dumps(out, ensure_ascii=False, indent=1))
    return code


if __name__ == "__main__":
    sys.exit(main())
