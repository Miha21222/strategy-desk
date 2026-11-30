// Strategy Desk bug-report relay (Cloudflare Worker).
//
// The desk sends ONE multipart POST to /report; this Worker checks it, counts
// it against a per-IP limit and mails it to the owner through Resend. The
// Resend key lives only here (`wrangler secret put RESEND_API_KEY`); the desk
// carries no secret. Request bodies are never logged.
//
// Contract: docs/rust/CONTRACTS.md «Отчёт об ошибке».

export const LIMITS = {
  totalBytes: 20 * 1024 * 1024,
  files: 6,
  perHour: 5,
  perDay: 20,
  subjectChars: 200,
  bodyChars: 20000,
};

const FROM = "Strategy Desk <onboarding@resend.dev>";
const RESEND_URL = "https://api.resend.com/emails";

function json(status, obj) {
  return new Response(JSON.stringify(obj), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

function emailOk(s) {
  return /^[^\s@,<>]+@[^\s@,<>]+\.[^\s@,<>]+$/.test(s) && s.length <= 254;
}

/** base64 of bytes, in chunks (btoa takes a «binary string»). */
export function base64(bytes) {
  let out = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    out += String.fromCharCode.apply(null, bytes.subarray(i, i + step));
  }
  return btoa(out);
}

/**
 * Per-IP counters in KV: one key per hour and one per day, each expiring on
 * its own. KV is eventually consistent, so a burst may slip one or two past
 * the limit; that is fine for a report form.
 * Returns true when this request may go on (and counts it).
 */
export async function allow(kv, ip, now) {
  const hour = Math.floor(now / 3600000);
  const day = Math.floor(now / 86400000);
  const hk = `h:${ip}:${hour}`;
  const dk = `d:${ip}:${day}`;
  const [h, d] = await Promise.all([kv.get(hk), kv.get(dk)]);
  const hn = Number(h || 0);
  const dn = Number(d || 0);
  if (hn >= LIMITS.perHour || dn >= LIMITS.perDay) return false;
  await Promise.all([
    kv.put(hk, String(hn + 1), { expirationTtl: 3700 }),
    kv.put(dk, String(dn + 1), { expirationTtl: 90000 }),
  ]);
  return true;
}

/** The mail text: the owner's text, then what the desk added. */
function mailText(f) {
  let t = f.body + "\n\n---\n";
  t += `Версия: ${f.version || "?"}\nСистема: ${f.os || "?"}\n`;
  if (f.reply_to) t += `Ответить на: ${f.reply_to}\n`;
  if (f.context) {
    try {
      t += "\nКонтекст (автоисправление):\n" + JSON.stringify(JSON.parse(f.context), null, 2) + "\n";
    } catch {
      t += "\nКонтекст: (не JSON)\n";
    }
  }
  return t;
}

/**
 * The whole request. `deps.fetch` reaches Resend (a stub in the test),
 * `deps.now` is the clock.
 */
export async function handle(request, env, deps = {}) {
  const doFetch = deps.fetch || fetch;
  const now = (deps.now || Date.now)();
  const url = new URL(request.url);
  if (url.pathname !== "/report") return json(404, { error: "not_found" });
  if (request.method !== "POST") return json(405, { error: "method" });
  const version = request.headers.get("x-desk-version") || "";
  if (!version) return json(400, { error: "bad_request" });
  const length = Number(request.headers.get("content-length") || 0);
  if (length > LIMITS.totalBytes) return json(413, { error: "too_large" });
  const ctype = request.headers.get("content-type") || "";
  if (!ctype.startsWith("multipart/form-data")) return json(400, { error: "bad_request" });

  const ip = request.headers.get("cf-connecting-ip") || "unknown";
  if (!(await allow(env.RATE, ip, now))) return json(429, { error: "rate_limited" });

  let form;
  try {
    form = await request.formData();
  } catch {
    return json(400, { error: "bad_request" });
  }
  const text = (k) => {
    const v = form.get(k);
    return typeof v === "string" ? v : "";
  };
  const f = {
    subject: text("subject").replace(/[\r\n]+/g, " ").trim(),
    body: text("body"),
    version: text("version") || version,
    os: text("os"),
    reply_to: text("reply_to").trim(),
    context: text("context"),
  };
  if (!f.subject || !f.body.trim()) return json(400, { error: "bad_request" });
  if (f.subject.length > LIMITS.subjectChars || f.body.length > LIMITS.bodyChars) {
    return json(400, { error: "bad_request" });
  }
  if (f.reply_to && !emailOk(f.reply_to)) return json(400, { error: "bad_request" });

  const files = [];
  let total = 0;
  for (const [, v] of form.entries()) {
    if (typeof v === "string") {
      total += v.length;
      continue;
    }
    files.push(v);
    total += v.size;
  }
  if (files.length > LIMITS.files) return json(400, { error: "bad_request" });
  if (total > LIMITS.totalBytes) return json(413, { error: "too_large" });

  const attachments = [];
  for (const file of files) {
    const bytes = new Uint8Array(await file.arrayBuffer());
    attachments.push({ filename: file.name || "attachment", content: base64(bytes) });
  }
  const mail = {
    from: FROM,
    to: [env.REPORT_TO],
    subject: `[Strategy Desk] ${f.subject}`,
    text: mailText(f),
    attachments,
  };
  if (f.reply_to) mail.reply_to = f.reply_to;

  let resp;
  try {
    resp = await doFetch(RESEND_URL, {
      method: "POST",
      headers: {
        authorization: `Bearer ${env.RESEND_API_KEY}`,
        "content-type": "application/json",
      },
      body: JSON.stringify(mail),
    });
  } catch {
    console.log("resend: network error");
    return json(502, { error: "mail_failed" });
  }
  if (!resp.ok) {
    // The status only: never the request, never Resend's echo of it.
    console.log(`resend: status ${resp.status}`);
    return json(502, { error: "mail_failed" });
  }
  let id = "";
  try {
    id = (await resp.json()).id || "";
  } catch {
    // Sent, the answer was not JSON: no id to give back.
  }
  return json(200, { id });
}

export default {
  fetch(request, env) {
    return handle(request, env);
  },
};
