// Rate limits (docs/ARCHITECTURE.md, Rate limits) over HTTP on the real Worker, whose
// tools/wrangler.dev.toml binds the same limits `blog deploy` does (wrangler dev enforces them):
// anonymous search misses per address, API writes per token or user, and the daily upload byte
// cap in D1. Miniflare counts in fixed windows aligned to the minute, so a test that must stay
// inside one window first waits for a fresh one when too little of the current is left. Each
// test uses its own addresses and tokens, so no counter is shared with another test.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, test } from "node:test";

import { r2File, seedSample, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const COOKIE = "__Host-plumblog_session";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSecret = () => `plb_${b64u(randomBytes(32))}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** A core locale string, read from the file the Worker embeds. */
const localeText = (lang, key) => {
  const text = readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8");
  return JSON.parse(new RegExp(`^${key} = (".*")$`, "m").exec(text)[1]);
};

/** Waits for the next minute when fewer than `need` seconds are left in this one. */
async function freshWindow(need) {
  const left = 60_000 - (Date.now() % 60_000);
  if (left < need * 1000) await sleep(left + 250);
}

/** JPEG headers only: an original the upload route accepts. */
function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

const TOK = { a: newSecret(), b: newSecret(), upload: newSecret(), stall: newSecret(), mcp: newSecret(), owner: newSecret(), backfill: newSecret(), race: newSecret(), mixed: newSecret() };
const SESSION = b64u(randomBytes(32));
const WRITER_SESSION = b64u(randomBytes(32));
let w;

before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'rl-olga', 'rl-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
      (102, 'rl-will', 'rl-will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(SESSION))}, 101, ${T}, ${T + DAY}),
      (${sq(sha256hex(WRITER_SESSION))}, 102, ${T}, ${T + DAY});`,
    `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (21, 102, 'bot-a', ${sq(sha256hex(TOK.a))}, 'writer', ${T}, NULL, NULL),
      (22, 102, 'bot-b', ${sq(sha256hex(TOK.b))}, 'writer', ${T}, NULL, NULL),
      (23, 102, 'uploader', ${sq(sha256hex(TOK.upload))}, 'writer', ${T}, NULL, NULL),
      (24, 102, 'staller', ${sq(sha256hex(TOK.stall))}, 'writer', ${T}, NULL, NULL),
      (25, 101, 'owner-bot', ${sq(sha256hex(TOK.mcp))}, 'owner', ${T}, NULL, NULL),
      (26, 101, 'owner-cli', ${sq(sha256hex(TOK.owner))}, 'owner', ${T}, NULL, NULL),
      (27, 102, 'encoder', ${sq(sha256hex(TOK.backfill))}, 'writer', ${T}, NULL, NULL),
      (28, 102, 'racer', ${sq(sha256hex(TOK.race))}, 'writer', ${T}, NULL, NULL),
      (29, 102, 'mixer', ${sq(sha256hex(TOK.mixed))}, 'writer', ${T}, NULL, NULL);`,
  ].join("\n");
  w = await startWorker();
  // The sample posts first: seeding them empties the database.
  await seedSample(w);
  w.exec(seed);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, { bearer, cookie, body, raw, headers = {} } = {}) {
  const h = { origin: w.url, ...headers };
  if (bearer) h.authorization = `Bearer ${bearer}`;
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  let payload = raw;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, headers: res.headers, text, json: text && text.startsWith("{") ? JSON.parse(text) : null };
}

const search = async (q, ip, headers = {}) => {
  const res = await fetch(`${w.url}/search?q=${encodeURIComponent(q)}`, { headers: { "cf-connecting-ip": ip, ...headers } });
  return { status: res.status, headers: res.headers, text: await res.text() };
};

const r2Count = () => {
  const db = new DatabaseSync(r2File(w.state));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    return Number(db.prepare("SELECT COUNT(*) AS n FROM _mf_objects").get().n);
  } finally {
    db.close();
  }
};
const refusals = (code) => w.query(`SELECT COUNT(*) AS n FROM system_log WHERE kind = 'api.limit_refused' AND error_code = '${code}'`)[0].n;

describe("search", () => {
  test("the 31st uncached anonymous search from one address in a minute is 429; others and cache hits are not", async () => {
    await freshWindow(25);
    const logged = w.query("SELECT COUNT(*) AS n FROM system_log")[0].n;
    const ip = "198.51.100.31";
    const first = await search("tea 0", ip);
    assert.equal(first.status, 200);
    // Wait until entry.mjs answers it from cache, asking from another address so nothing of
    // `ip` is counted while it is stored.
    for (let i = 0; i < 50; i++) {
      const r = await search("tea 0", "198.51.100.200");
      if (r.headers.get("x-plumblog-cache") === "hit") break;
      await sleep(100);
    }
    for (let i = 1; i < 30; i++) {
      const r = await search(`tea ${i}`, ip);
      assert.equal(r.status, 200, `search ${i + 1}`);
    }
    const over = await search("tea 30", ip, { "accept-language": "vi-VN,vi;q=0.9" });
    assert.equal(over.status, 429, over.text);
    assert.equal(over.headers.get("retry-after"), "60");
    assert.equal(over.headers.get("cache-control"), "no-store");
    assert.match(over.headers.get("content-type"), /^text\/plain/);
    assert.equal(over.text, localeText("vi", "search_rate_limited"));
    // Without a language the text is English; the refusal is never cached.
    const again = await search("tea 30", ip);
    assert.equal(again.status, 429);
    assert.equal(again.text, localeText("en", "search_rate_limited"));
    assert.notEqual(again.headers.get("x-plumblog-cache"), "hit");
    // A cached query costs nothing and is still answered.
    const cached = await search("tea 0", ip);
    assert.equal(cached.status, 200);
    assert.equal(cached.headers.get("x-plumblog-cache"), "hit");
    // Another address is its own.
    assert.equal((await search("tea 31", "198.51.100.32")).status, 200);
    // Signed in: never limited.
    const res = await fetch(`${w.url}/search?q=tea+32`, { headers: { "cf-connecting-ip": ip, cookie: `${COOKIE}=${SESSION}` } });
    assert.equal(res.status, 200);
    // The Worker log names the request, never the address; the system log has nothing.
    assert.match(w.log(), /search\.rate_limited/);
    assert.doesNotMatch(w.log(), /198\.51\.100\.31/);
    assert.equal(w.query("SELECT COUNT(*) AS n FROM system_log")[0].n, logged, "no system log row");
  });

  test("an IPv6 client is limited by its /64: a new address in it does not get a new count", async () => {
    await freshWindow(25);
    for (let i = 0; i < 30; i++) assert.equal((await search(`kettle ${i}`, `2001:db8:31:7::${(i + 1).toString(16)}`)).status, 200, `search ${i + 1}`);
    const r = await search("kettle 30", "2001:db8:31:7:ffff::1");
    assert.equal(r.status, 429);
    assert.equal(r.headers.get("content-language"), "en");
    assert.equal((await search("kettle 31", "2001:db8:31:8::1")).status, 200, "the next /64 is another client");
  });

  test("a forged cookie or Authorization header is still counted and refused; a real token is not refused", async () => {
    await freshWindow(25);
    const ip = "198.51.100.77";
    const forged = [{ cookie: "x=1" }, { cookie: `${COOKIE}=${b64u(randomBytes(32))}` }, { authorization: `Bearer ${newSecret()}` }];
    for (let i = 0; i < 30; i++) {
      const r = await search(`pot ${i}`, ip, forged[i % forged.length]);
      assert.equal(r.status, 200, `search ${i + 1}`);
    }
    for (const [i, h] of forged.entries()) {
      const r = await search(`pot over ${i}`, ip, h);
      assert.equal(r.status, 429, `forged ${JSON.stringify(Object.keys(h))}: ${r.text}`);
    }
    assert.equal((await search("pot plain", ip)).status, 429);
    assert.equal((await search("pot token", ip, { authorization: `Bearer ${TOK.a}` })).status, 200, "a valid token");
  });
});

describe("writes", () => {
  test("the 301st write from one token in a minute is 429 api.rate_limited, logged once; another token still writes", async () => {
    await freshWindow(30);
    const before = refusals("api.rate_limited");
    // Input errors still count: the limit is checked before the input, so a bad client is held too.
    for (let i = 0; i < 300; i++) {
      const r = await api("POST", "/api/v1/posts", { bearer: TOK.a, body: {} });
      assert.equal(r.status, 400, `write ${i + 1}: ${r.text}`);
    }
    const over = await api("POST", "/api/v1/posts", { bearer: TOK.a, body: { lang: "en", slug: "over", title: "Over", markdown: "x" } });
    assert.equal(over.status, 429, over.text);
    assert.deepEqual(over.json, { error: "api.rate_limited" });
    assert.equal(over.headers.get("retry-after"), "60");
    assert.equal(w.query("SELECT COUNT(*) AS n FROM posts WHERE slug = 'over'")[0].n, 0, "nothing written");
    // A second refusal in the same minute is not a second log row.
    assert.equal((await api("POST", "/api/v1/tags", { bearer: TOK.a, body: { slug: "t", name: "T" } })).status, 429);
    assert.equal(refusals("api.rate_limited"), before + 1);
    const row = w.query("SELECT actor_id, detail FROM system_log WHERE kind = 'api.limit_refused' AND error_code = 'api.rate_limited' ORDER BY id DESC LIMIT 1")[0];
    assert.equal(row.actor_id, 102);
    assert.match(row.detail, /bot-a #21/);
    // Reads are never limited; another token of the same user has its own count.
    assert.equal((await api("GET", "/api/v1/me", { bearer: TOK.a })).status, 200);
    const other = await api("POST", "/api/v1/posts", { bearer: TOK.b, body: { lang: "en", slug: "other", title: "Other", markdown: "x" } });
    assert.equal(other.status, 201, other.text);
  });

  test("an MCP tool call over the limit fails with api.rate_limited", async () => {
    await freshWindow(30);
    const call = (id) =>
      fetch(`${w.url}/mcp`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOK.mcp}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
        body: JSON.stringify({ jsonrpc: "2.0", id, method: "tools/call", params: { name: "tag_create", arguments: {} } }),
      }).then((r) => r.json());
    for (let i = 0; i < 300; i++) assert.doesNotMatch(JSON.stringify(await call(i)), /api\.rate_limited/, `call ${i + 1}`);
    const over = await call(300);
    assert.match(JSON.stringify(over), /api\.rate_limited/);
  });

  // That the body is not read cannot be seen over HTTP here: wrangler dev's proxy takes in the
  // whole request before the Worker runs (an anonymous upload that stalls waits too). The
  // check sits in `v1::check_before_body`, which `api::handle` runs before `read_body`.
  test("an upload refused by the write limit stores nothing", async () => {
    await freshWindow(30);
    for (let i = 0; i < 300; i++) assert.equal((await api("POST", "/api/v1/posts", { bearer: TOK.stall, body: {} })).status, 400);
    const objects = r2Count();
    const q = new URLSearchParams({ name: "held.jpg", mime: "image/jpeg", width: 10, height: 10 });
    const r = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.stall, raw: jpeg(10, 10) });
    assert.equal(r.status, 429, r.text);
    assert.deepEqual(r.json, { error: "api.rate_limited" });
    assert.equal(r.headers.get("retry-after"), "60");
    assert.equal(r2Count(), objects);
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE r2_key LIKE '%held.jpg'")[0].n, 0);
  });
});

describe("daily upload cap", () => {
  const today = () => Math.floor(Date.now() / DAY);
  const upload = (name) =>
    api("POST", `/api/v1/media?${new URLSearchParams({ name, mime: "image/jpeg", width: 10, height: 10 })}`, { bearer: TOK.upload, raw: jpeg(10, 10) });
  const size = jpeg(10, 10).length;
  const cap = 2 * 1024 * 1024 * 1024;

  test("an upload over the cap is 429 media.daily_quota with the numbers, stores nothing, and is logged", async () => {
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, ${cap - size + 1})`);
    const objects = r2Count();
    const before = refusals("media.daily_quota");
    const r = await upload("over.jpg");
    assert.equal(r.status, 429, r.text);
    const day = today();
    assert.deepEqual(r.json, { error: "media.daily_quota", limit_bytes: cap, left_bytes: size - 1, resets_at: (day + 1) * DAY });
    assert.equal(r.headers.get("retry-after"), null, "a day away: no Retry-After");
    assert.equal(r2Count(), objects, "nothing in R2");
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE r2_key LIKE '%over.jpg'")[0].n, 0);
    assert.equal(w.query(`SELECT bytes FROM upload_usage WHERE day = ${day}`)[0].bytes, cap - size + 1, "the counter is unchanged");
    assert.equal(refusals("media.daily_quota"), before + 1);
  });

  test("50 refusals in a row past the cap (a size backfill) write one log row a minute", async () => {
    await freshWindow(30);
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, ${cap})`);
    const before = refusals("media.daily_quota");
    const claims = w.query("SELECT COUNT(*) AS n FROM log_claims WHERE key = 'write:token:27'")[0].n;
    const q = new URLSearchParams({ name: "late.jpg", mime: "image/jpeg", width: 10, height: 10 });
    for (let i = 0; i < 50; i++) {
      const r = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.backfill, raw: jpeg(10, 10) });
      assert.equal(r.status, 429, `refusal ${i + 1}: ${r.text}`);
      assert.equal(r.json.left_bytes, 0);
    }
    assert.equal(refusals("media.daily_quota"), before + 1);
    const row = w.query("SELECT actor_id, detail FROM system_log WHERE kind = 'api.limit_refused' AND error_code = 'media.daily_quota' ORDER BY id DESC LIMIT 1")[0];
    assert.equal(row.actor_id, 102);
    assert.match(row.detail, /encoder #27/);
    assert.match(row.detail, /upload_daily_bytes/);
    // Every refusal is still in the Worker log.
    assert.ok((w.log().match(/media\.daily_quota \d+ bytes/g) ?? []).length >= 50);
    assert.equal(w.query("SELECT COUNT(*) AS n FROM log_claims WHERE key = 'write:token:27'")[0].n, claims + 1, "one claim row");
  });

  test("one log row per caller per minute across codes: a write refusal then a cap refusal log once", async () => {
    await freshWindow(40);
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, ${cap})`);
    const rows = () => w.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'api.limit_refused' AND detail LIKE '%mixer #29%'")[0].n;
    const q = new URLSearchParams({ name: "mixed.jpg", mime: "image/jpeg", width: 10, height: 10 });
    const quota = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.mixed, raw: jpeg(10, 10) });
    assert.equal(quota.json?.error, "media.daily_quota", quota.text);
    for (let i = 0; i < 299; i++) assert.equal((await api("POST", "/api/v1/posts", { bearer: TOK.mixed, body: {} })).status, 400, `write ${i + 2}`);
    const limited = await api("POST", "/api/v1/posts", { bearer: TOK.mixed, body: {} });
    assert.equal(limited.json?.error, "api.rate_limited", limited.text);
    const again = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.mixed, raw: jpeg(10, 10) });
    assert.equal(again.json?.error, "api.rate_limited", again.text);
    assert.equal(rows(), 1, "media.daily_quota then api.rate_limited in one minute: one row");
  });

  test("parallel uploads that together cross the cap: exactly the ones that fit pass, the total stays at the cap", async () => {
    const day = today();
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${day}, ${cap - 3 * size})`);
    const objects = r2Count();
    const q = (i) => new URLSearchParams({ name: `race${i}.jpg`, mime: "image/jpeg", width: 10, height: 10 });
    const all = await Promise.all(Array.from({ length: 8 }, (_, i) => api("POST", `/api/v1/media?${q(i)}`, { bearer: TOK.race, raw: jpeg(10, 10) })));
    const codes = all.map((r) => r.status).sort();
    assert.deepEqual(codes, [201, 201, 201, 429, 429, 429, 429, 429], all.map((r) => r.text).join("\n"));
    for (const r of all.filter((r) => r.status === 429)) assert.equal(r.json.error, "media.daily_quota");
    assert.equal(w.query(`SELECT bytes FROM upload_usage WHERE day = ${day}`)[0].bytes, cap, "never past the cap");
    assert.equal(r2Count() - objects, 3, "three originals stored");
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE r2_key LIKE '%race%.jpg'")[0].n, 3);
  });

  test("an upload that fits is counted; a put R2 refuses gives its bytes back", async () => {
    const day = today();
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${day}, 1000)`);
    const ok = await upload("fits.jpg");
    assert.equal(ok.status, 201, ok.text);
    assert.equal(w.query(`SELECT bytes FROM upload_usage WHERE day = ${day}`)[0].bytes, 1000 + size);
    // A wrong sha256: R2 refuses the put and stores nothing, so the reservation is released.
    const q = new URLSearchParams({ name: "bad.jpg", mime: "image/jpeg", width: 10, height: 10, sha256: "0".repeat(64) });
    const bad = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.upload, raw: jpeg(10, 10) });
    assert.equal(bad.status, 400, bad.text);
    assert.equal(bad.json.field, "sha256");
    assert.equal(w.query(`SELECT bytes FROM upload_usage WHERE day = ${day}`)[0].bytes, 1000 + size, "released");
  });

  test("the cap is an owner setting a session changes and a token cannot; values are checked", async () => {
    // A session write must come from the site's own origin, which the sample sets.
    const row = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
    const headers = row ? { origin: JSON.parse(row.value_json) } : {};
    const put = (as, value) => api("PUT", "/api/v1/settings/upload_daily_bytes", { ...as, headers, body: { value } });
    const del = (as) => api("DELETE", "/api/v1/settings/upload_daily_bytes", { ...as, headers });
    const stored = () => w.query("SELECT COUNT(*) AS n FROM settings WHERE key = 'upload_daily_bytes'")[0].n;
    // Nobody but an owner's session: not a writer's session, not any token, owner's included.
    for (const [who, as] of [["a writer's session", { cookie: WRITER_SESSION }], ["an owner token", { bearer: TOK.owner }], ["a writer token", { bearer: TOK.b }]]) {
      const p = await put(as, 10);
      assert.equal(p.status, 403, `${who} PUT: ${p.text}`);
      assert.equal(stored(), 0, `${who} PUT stored nothing`);
    }
    assert.equal((await put({ cookie: SESSION }, 10 ** 9)).status, 204);
    for (const [who, as] of [["a writer's session", { cookie: WRITER_SESSION }], ["an owner token", { bearer: TOK.owner }], ["a writer token", { bearer: TOK.b }]]) {
      const d = await del(as);
      assert.equal(d.status, 403, `${who} DELETE: ${d.text}`);
      assert.equal(JSON.parse(w.query("SELECT value_json FROM settings WHERE key = 'upload_daily_bytes'")[0].value_json), 10 ** 9, `${who} DELETE changed nothing`);
    }
    const neg = await put({ cookie: SESSION }, -1);
    assert.equal(neg.status, 400, neg.text);
    assert.equal((await put({ cookie: SESSION }, "big")).status, 400);
    assert.equal((await put({ cookie: SESSION }, 2 ** 41)).status, 400);
    assert.equal((await put({ cookie: SESSION }, 0)).status, 204);
    const r = await upload("closed.jpg");
    assert.equal(r.status, 429, r.text);
    assert.equal(r.json.limit_bytes, 0);
    assert.equal(r.json.left_bytes, 0);
    assert.equal((await del({ cookie: SESSION })).status, 204);
    assert.equal((await upload("open.jpg")).status, 201, "back to the default");
    const ref = await api("GET", "/api/v1/reference", { bearer: TOK.owner });
    assert.deepEqual(ref.json.settings, [{ key: "upload_daily_bytes", type: "integer", min: 0, max: 2 ** 40, default: cap }]);
  });
});
