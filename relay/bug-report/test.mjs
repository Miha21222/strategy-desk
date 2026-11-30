// The Worker against a fake Resend and an in-memory KV, on Node 22 (its
// Request, FormData, Blob and btoa are the Workers' own web APIs).
// Run: node relay/bug-report/test.mjs  — no install, no network.

import assert from "node:assert/strict";
import { handle, base64, LIMITS } from "./worker.js";

class MemoryKV {
  constructor() {
    this.m = new Map();
  }
  async get(k) {
    return this.m.has(k) ? this.m.get(k) : null;
  }
  async put(k, v) {
    this.m.set(k, v);
  }
}

function env() {
  return { RATE: new MemoryKV(), REPORT_TO: "owner@example.com", RESEND_API_KEY: "re_test_not_real" };
}

function fakeResend(status = 200) {
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url, init, body: JSON.parse(init.body) });
    return new Response(JSON.stringify(status === 200 ? { id: "email_123" } : { message: "nope" }), { status });
  };
  return { calls, fetch };
}

function form(extra = {}) {
  const f = new FormData();
  f.set("subject", extra.subject ?? "Strategy Desk 0.4.0 · TradingView: порт не ответил");
  f.set("body", extra.body ?? "Что случилось: порт не ответил.");
  f.set("version", "0.4.0");
  f.set("os", "Windows 11 (26100)");
  if (extra.reply_to !== undefined) f.set("reply_to", extra.reply_to);
  if (extra.context) f.set("context", extra.context);
  for (const [name, bytes, file] of extra.files ?? []) f.append(name, new Blob([bytes]), file);
  return f;
}

function req(body, headers = {}, path = "/report", method = "POST") {
  const r = new Request(`https://relay.example${path}`, { method, body: method === "POST" ? body : undefined });
  // Request built from FormData sets the multipart content type itself.
  const h = new Headers(r.headers);
  h.set("x-desk-version", "0.4.0");
  h.set("cf-connecting-ip", "203.0.113.7");
  for (const [k, v] of Object.entries(headers)) {
    if (v === null) h.delete(k);
    else h.set(k, v);
  }
  return new Request(r, { headers: h });
}

const now = () => Date.UTC(2026, 10, 30, 9, 30);
let passed = 0;
async function t(name, fn) {
  await fn();
  passed++;
  console.log(`ok - ${name}`);
}

await t("a good report is mailed with its attachments and the id comes back", async () => {
  const e = env();
  const r = fakeResend();
  const png = new Uint8Array([137, 80, 78, 71, 0, 255]);
  const res = await handle(
    req(
      form({
        reply_to: "trader@example.com",
        context: JSON.stringify({ title_hint: "tvfix.fail.port_silent" }),
        files: [
          ["journal", new TextEncoder().encode('{"msg":"session_start"}\n'), "journal.jsonl"],
          ["screenshot", png, "экран.png"],
        ],
      }),
    ),
    e,
    { fetch: r.fetch, now },
  );
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { id: "email_123" });
  assert.equal(r.calls.length, 1);
  const m = r.calls[0].body;
  assert.equal(r.calls[0].url, "https://api.resend.com/emails");
  assert.equal(r.calls[0].init.headers.authorization, "Bearer re_test_not_real");
  assert.equal(m.from, "Strategy Desk <onboarding@resend.dev>");
  assert.deepEqual(m.to, ["owner@example.com"]);
  assert.equal(m.subject, "[Strategy Desk] Strategy Desk 0.4.0 · TradingView: порт не ответил");
  assert.equal(m.reply_to, "trader@example.com");
  assert.match(m.text, /^Что случилось: порт не ответил\./);
  assert.match(m.text, /Версия: 0\.4\.0/);
  assert.match(m.text, /tvfix\.fail\.port_silent/);
  assert.deepEqual(m.attachments.map((a) => a.filename), ["journal.jsonl", "экран.png"]);
  assert.equal(m.attachments[1].content, Buffer.from(png).toString("base64"));
});

await t("method, path and the version header are checked first", async () => {
  const r = fakeResend();
  assert.equal((await handle(req(form(), {}, "/other"), env(), { fetch: r.fetch, now })).status, 404);
  assert.equal((await handle(req(null, {}, "/report", "GET"), env(), { fetch: r.fetch, now })).status, 405);
  assert.equal((await handle(req(form(), { "x-desk-version": null }), env(), { fetch: r.fetch, now })).status, 400);
  assert.equal(r.calls.length, 0);
});

await t("required fields, a bad reply address and too many files are refused", async () => {
  const r = fakeResend();
  const run = (f) => handle(req(f), env(), { fetch: r.fetch, now });
  assert.equal((await run(form({ subject: "  " }))).status, 400);
  assert.equal((await run(form({ body: "" }))).status, 400);
  assert.equal((await run(form({ reply_to: "not an address" }))).status, 400);
  const seven = Array.from({ length: 7 }, (_, i) => ["screenshot", new Uint8Array([i]), `${i}.png`]);
  assert.equal((await run(form({ files: seven }))).status, 400);
  assert.equal(r.calls.length, 0);
});

await t("over 20 MB is 413 (by header and by content)", async () => {
  const r = fakeResend();
  const res = await handle(req(form(), { "content-length": String(LIMITS.totalBytes + 1) }), env(), { fetch: r.fetch, now });
  assert.equal(res.status, 413);
  const big = new Uint8Array(LIMITS.totalBytes + 10);
  const res2 = await handle(req(form({ files: [["screenshot", big, "big.png"]] }), { "content-length": null }), env(), {
    fetch: r.fetch,
    now,
  });
  assert.equal(res2.status, 413);
  assert.equal(r.calls.length, 0);
});

await t("five an hour per IP, twenty a day", async () => {
  const e = env();
  const r = fakeResend();
  for (let i = 0; i < 5; i++) {
    assert.equal((await handle(req(form()), e, { fetch: r.fetch, now })).status, 200);
  }
  assert.equal((await handle(req(form()), e, { fetch: r.fetch, now })).status, 429);
  // Another IP is not counted with it.
  assert.equal((await handle(req(form(), { "cf-connecting-ip": "198.51.100.1" }), e, { fetch: r.fetch, now })).status, 200);
  // Next hours: 20 in the day, then 429 all day.
  let sent = 5;
  for (let h = 1; sent < 20; h++) {
    for (let i = 0; i < 5 && sent < 20; i++, sent++) {
      const at = () => now() + h * 3600000;
      assert.equal((await handle(req(form()), e, { fetch: r.fetch, now: at })).status, 200);
    }
  }
  const later = () => now() + 6 * 3600000;
  assert.equal((await handle(req(form()), e, { fetch: r.fetch, now: later })).status, 429);
});

await t("Resend refusing is 502, with the status only in the log", async () => {
  const r = fakeResend(422);
  const logged = [];
  const orig = console.log;
  console.log = (...a) => logged.push(a.join(" "));
  try {
    const res = await handle(req(form({ body: "секретный текст владельца" })), env(), { fetch: r.fetch, now });
    assert.equal(res.status, 502);
    assert.deepEqual(await res.json(), { error: "mail_failed" });
  } finally {
    console.log = orig;
  }
  assert.deepEqual(logged, ["resend: status 422"]);
});

await t("the desk's own multipart (sample.multipart, written by desk-app's test) is read whole", async () => {
  const { readFile } = await import("node:fs/promises");
  const bytes = await readFile(new URL("./sample.multipart", import.meta.url));
  const r = fakeResend();
  const res = await handle(
    req(bytes, { "content-type": "multipart/form-data; boundary=----strategy-desk-000000000000005d" }),
    env(),
    { fetch: r.fetch, now },
  );
  assert.equal(res.status, 200);
  const m = r.calls[0].body;
  assert.equal(m.subject, "[Strategy Desk] Strategy Desk 0.4.0 · TradingView: порт не ответил");
  assert.match(m.text, /^Что случилось: порт не ответил\.\nСтрока два\./);
  assert.equal(m.reply_to, "trader@example.com");
  assert.match(m.text, /tvfix\.step\.probe/);
  assert.deepEqual(m.attachments.map((a) => a.filename), ["journal.jsonl", "экран.png"]);
  assert.equal(m.attachments[1].content, Buffer.from([137, 80, 78, 71, 13, 10, 26, 10, 0, 255]).toString("base64"));
});

await t("base64 of a large buffer matches Node's", async () => {
  const b = new Uint8Array(200000).map((_, i) => (i * 31) & 255);
  assert.equal(base64(b), Buffer.from(b).toString("base64"));
});

console.log(`\n${passed} passed`);
