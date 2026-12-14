// Rate limits (docs/ARCHITECTURE.md, Rate limits) over HTTP on the real Worker, whose
// tools/wrangler.dev.toml binds the same limits `blog deploy` does (wrangler dev enforces them):
// anonymous search misses per address, API writes per user (all of its tokens and sessions),
// and the daily upload byte cap in D1. Miniflare counts in fixed windows aligned to the minute,
// so a test that must stay inside one window first waits for a fresh one when too little of the
// current is left. Each test that fills a counter writes as its own user, so no counter is
// shared with another test.
import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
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

const TOK = { a: newSecret(), a2: newSecret(), b: newSecret(), upload: newSecret(), stall: newSecret(), mcp: newSecret(), owner: newSecret(), backfill: newSecret(), race: newSecret(), mixed: newSecret(), reader: newSecret(), reader2: newSecret(), reader3: newSecret(), reader4: newSecret() };
const SESSION = b64u(randomBytes(32));
const WRITER_SESSION = b64u(randomBytes(32));
const IAN_SESSION = b64u(randomBytes(32));
let w;

before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'rl-olga', 'rl-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
      (102, 'rl-will', 'rl-will', 'Will', 'writer', NULL, NULL, ${T}, ${T}),
      (110, 'rl-ann', 'rl-ann', 'Ann', 'writer', NULL, NULL, ${T}, ${T}),
      (111, 'rl-sid', 'rl-sid', 'Sid', 'writer', NULL, NULL, ${T}, ${T}),
      (112, 'rl-eve', 'rl-eve', 'Eve', 'writer', NULL, NULL, ${T}, ${T}),
      (113, 'rl-max', 'rl-max', 'Max', 'writer', NULL, NULL, ${T}, ${T}),
      (114, 'rl-meg', 'rl-meg', 'Meg', 'writer', NULL, NULL, ${T}, ${T}),
      (115, 'rl-rae', 'rl-rae', 'Rae', 'writer', NULL, NULL, ${T}, ${T}),
      (116, 'rl-ray', 'rl-ray', 'Ray', 'writer', NULL, NULL, ${T}, ${T}),
      (117, 'rl-ian', 'rl-ian', 'Ian', 'writer', NULL, NULL, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(SESSION))}, 101, ${T}, ${T + DAY}),
      (${sq(sha256hex(WRITER_SESSION))}, 102, ${T}, ${T + DAY}),
      (${sq(sha256hex(IAN_SESSION))}, 117, ${T}, ${T + DAY});`,
    `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (21, 110, 'bot-a', ${sq(sha256hex(TOK.a))}, 'writer', ${T}, NULL, NULL),
      (20, 110, 'bot-a2', ${sq(sha256hex(TOK.a2))}, 'writer', ${T}, NULL, NULL),
      (22, 102, 'bot-b', ${sq(sha256hex(TOK.b))}, 'writer', ${T}, NULL, NULL),
      (23, 102, 'uploader', ${sq(sha256hex(TOK.upload))}, 'writer', ${T}, NULL, NULL),
      (24, 111, 'staller', ${sq(sha256hex(TOK.stall))}, 'writer', ${T}, NULL, NULL),
      (25, 114, 'mcp-bot', ${sq(sha256hex(TOK.mcp))}, 'writer', ${T}, NULL, NULL),
      (26, 101, 'owner-cli', ${sq(sha256hex(TOK.owner))}, 'owner', ${T}, NULL, NULL),
      (27, 112, 'encoder', ${sq(sha256hex(TOK.backfill))}, 'writer', ${T}, NULL, NULL),
      (28, 102, 'racer', ${sq(sha256hex(TOK.race))}, 'writer', ${T}, NULL, NULL),
      (29, 113, 'mixer', ${sq(sha256hex(TOK.mixed))}, 'writer', ${T}, NULL, NULL),
      (30, 115, 'reader', ${sq(sha256hex(TOK.reader))}, 'read', ${T}, NULL, NULL),
      (31, 115, 'reader-2', ${sq(sha256hex(TOK.reader2))}, 'read', ${T}, NULL, NULL),
      (32, 116, 'reader-3', ${sq(sha256hex(TOK.reader3))}, 'read', ${T}, NULL, NULL),
      (33, 117, 'reader-4', ${sq(sha256hex(TOK.reader4))}, 'read', ${T}, NULL, NULL);`,
  ].join("\n");
  w = await startWorker();
  // The sample posts first: seeding them empties the database.
  await seedSample(w);
  w.exec(seed);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, { bearer, cookie, body, raw, headers = {}, on = w } = {}) {
  const h = { origin: on.url, ...headers };
  if (bearer) h.authorization = `Bearer ${bearer}`;
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  let payload = raw;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  sent(on, path);
  const res = await fetch(on.url + path, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, headers: res.headers, text, json: text && text.startsWith("{") ? JSON.parse(text) : null };
}

// A request's Worker log lines arrive together, ending with its `[wrangler:info]` line, once the
// request is wholly done (its waitUntil work too). On a busy machine that can be after a later
// request's lines, so the log read right after a reply can miss lines or hold another request's
// (#275). Counting those closing lines says when every request sent is in.
/** Counts a request sent to `worker`, by kind (`/api/` or `/search`), for `quiet`. */
function sent(worker, path) {
  const kind = /^\/(api|search)\b/.exec(path)?.[1];
  if (kind) worker.sent = { ...worker.sent, [kind]: (worker.sent?.[kind] ?? 0) + 1 };
}
/** Waits (up to 10 s) until every request `sent` to `worker` has all its log lines in. */
async function quiet(worker) {
  const lines = (kind) => (worker.log().match(new RegExp(`\\[wrangler:info\\] [A-Z]+ /${kind}\\b`, "g")) ?? []).length;
  const want = Object.entries(worker.sent ?? {});
  for (let i = 0; i < 200 && want.some(([k, n]) => lines(k) < n); i++) await sleep(50);
  for (const [k, n] of want) assert.equal(lines(k), n, `the Worker log of every /${k} request within 10 s`);
}

const search = async (q, ip, headers = {}) => {
  sent(w, "/search");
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
/**
 * Waits (up to 10 s) until the Worker log since `mark` has `n` matches of `re`, and returns how
 * many it has. Worker log lines can reach us after the reply they belong to (#265).
 */
async function logCount(mark, re, n) {
  const count = () => (w.log().slice(mark).match(re) ?? []).length;
  for (let i = 0; i < 200 && count() < n; i++) await sleep(50);
  return count();
}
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
    sent(w, "/search");
    const res = await fetch(`${w.url}/search?q=tea+32`, { headers: { "cf-connecting-ip": ip, cookie: `${COOKIE}=${SESSION}` } });
    assert.equal(res.status, 200);
    // The Worker log names the request, never the address; the system log has nothing.
    await quiet(w);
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

describe("the Paid plan chosen in the admin, no deploy (#901)", () => {
  // The bindings keep the free numbers wrangler.dev.toml declares; only the stored plan changes.
  const paid = () => w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('cloudflare_plan', '"paid"', ${T})`);
  const unset = () => w.exec("DELETE FROM settings WHERE key = 'cloudflare_plan'");
  after(unset);
  // Past the isolate's memory of the plan (search_limit.rs, PLAN_TTL_MS).
  const forgotten = () => new Promise((done) => setTimeout(done, 10_500));

  test("one address gets 60 uncached searches a minute, the 61st is 429; back on Free the next address gets 30", async () => {
    await forgotten();
    await freshWindow(40);
    paid();
    for (let i = 0; i < 60; i++) assert.equal((await search(`mug ${i}`, "198.51.100.90")).status, 200, `search ${i + 1}`);
    assert.equal((await search("mug 60", "198.51.100.90")).status, 429);
    unset();
    await forgotten();
    await freshWindow(30);
    for (let i = 0; i < 30; i++) assert.equal((await search(`cup ${i}`, "198.51.100.91")).status, 200, `search ${i + 1}`);
    assert.equal((await search("cup 30", "198.51.100.91")).status, 429);
  });

  test("over the free numbers the plan is read at most once in ten seconds per isolate, not on every request", async () => {
    await forgotten();
    await freshWindow(40);
    unset();
    for (let i = 0; i < 30; i++) await search(`pot ${i}`, "198.51.100.92");
    assert.equal((await search("pot 30", "198.51.100.92")).status, 429);
    paid();
    // The plan this isolate read a moment ago still holds.
    assert.equal((await search("pot 31", "198.51.100.92")).status, 429);
  });

  test("one user's tokens get 600 reads a minute, the 601st is 429", async () => {
    await freshWindow(40);
    paid();
    w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (118, 'rl-pia', 'rl-pia', 'Pia', 'writer', NULL, NULL, ${T}, ${T})`);
    const bearer = newSecret();
    w.exec(`INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (34, 118, 'paid-reader', ${sq(sha256hex(bearer))}, 'read', ${T}, NULL, NULL)`);
    for (let i = 0; i < 600; i++) {
      const r = await api("GET", "/api/v1/posts?limit=1", { bearer });
      assert.equal(r.status, 200, `read ${i + 1}: ${r.text}`);
    }
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { bearer })).status, 429);
    unset();
  });
});

describe("token reads (#672)", () => {
  test("the 301st read from one token in a minute is 429 api.rate_limited, for its user's other tokens and MCP reads too; another user's token still reads; writes are not used up", async () => {
    await freshWindow(30);
    for (let i = 0; i < 300; i++) {
      const r = await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader });
      assert.equal(r.status, 200, `read ${i + 1}: ${r.text}`);
    }
    const over = await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader });
    assert.equal(over.status, 429, over.text);
    assert.deepEqual(over.json, { error: "api.rate_limited" });
    // One count per user: a second token buys no more reads, and an MCP read tool shares it.
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader2 })).status, 429);
    const mcp = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { authorization: `Bearer ${TOK.reader2}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "post_list", arguments: { limit: 1 } } }),
    }).then((r) => r.text());
    assert.match(mcp, /api\.rate_limited/);
    // Another user's token reads.
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader3 })).status, 200);
    // Reads are counted apart from writes: this user's write budget is untouched.
    assert.equal(w.query("SELECT COUNT(*) AS n FROM rate_counts WHERE key = 'write:user:115'")[0].n, 0);
  });
});

describe("token reads of /media (#672)", () => {
  test("the 301st /media read with a token in a minute is 429 with Retry-After; a signed-in session is not counted", async () => {
    await freshWindow(30);
    w.exec(`INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) VALUES (950, 'rl-none', 'image/png', 10, 1, 1, ${T})`);
    const read = (headers) => fetch(`${w.url}/media/950`, { headers }).then(async (r) => (await r.arrayBuffer(), r));
    for (let i = 0; i < 300; i++) {
      const r = await read({ authorization: `Bearer ${TOK.reader4}` });
      assert.notEqual(r.status, 429, `read ${i + 1}`);
    }
    const over = await read({ authorization: `Bearer ${TOK.reader4}` });
    assert.equal(over.status, 429);
    assert.equal(over.headers.get("retry-after"), "60");
    // The same count as /api/v1 reads: the user's other route is limited too.
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader4 })).status, 429);
    // The same user signed in is not a token: its session reads while its token is refused.
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { bearer: TOK.reader4 })).status, 429);
    for (let i = 0; i < 3; i++) assert.notEqual((await read({ cookie: `${COOKIE}=${IAN_SESSION}` })).status, 429);
    assert.equal((await api("GET", "/api/v1/posts?limit=1", { cookie: IAN_SESSION })).status, 200);
    // A reader with no credentials is never counted, however many.
    for (let i = 0; i < 310; i++) assert.notEqual((await read({})).status, 429, `anonymous read ${i + 1}`);
  });
});

describe("writes", () => {
  test("the 301st write from one token in a minute is 429 api.rate_limited, logged once; its user's other token too; another user's token still writes", async () => {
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
    assert.equal(row.actor_id, 110);
    assert.match(row.detail, /bot-a #21/);
    // Reads are never limited; the user's other token shares its count (one key per user, so
    // minting tokens buys no more writes).
    assert.equal((await api("GET", "/api/v1/me", { bearer: TOK.a })).status, 200);
    const same = await api("POST", "/api/v1/tags", { bearer: TOK.a2, body: { slug: "t2", name: "T2" } });
    assert.equal(same.status, 429, same.text);
    assert.deepEqual(same.json, { error: "api.rate_limited" });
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

// The Free plan accepts the WRITE_LIMIT binding but never refuses (issue #197), so the D1
// counter (`rate_counts`, LogStore::count_write) is what holds writes there. This Worker runs
// without the bindings (the missing-binding path allows), so only D1 can refuse. Test builds
// log each counter statement's D1 meta: `rate_count <key> minute=.. allowed=.. rows_read=..
// rows_written=..`.
describe("writes on D1 alone (no rate limit binding, as on the Free plan)", () => {
  const FREE = { a: newSecret(), a2: newSecret(), b: newSecret(), broken: newSecret(), owner: newSecret(), day: newSecret(), cost: newSecret(), settle: newSecret(), autosave: newSecret(), s1: newSecret(), s2: newSecret(), burst: newSecret(), which: newSecret() };
  // api::WRITE_ROWS_ESTIMATE: the rows a capped write reserves in its day before it runs.
  const EST = 40;
  const FREE_OWNER_SESSION = b64u(randomBytes(32));
  const FREE_WRITER_SESSION = b64u(randomBytes(32));
  let free;
  before(async () => {
    free = await startWorker({ unbind: ["SEARCH_LIMIT", "WRITE_LIMIT"] });
    await seedSample(free);
    free.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (101, 'rl-olga', 'rl-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (102, 'rl-will', 'rl-will', 'Will', 'writer', NULL, NULL, ${T}, ${T}),
        (201, 'rl-ann', 'rl-ann', 'Ann', 'writer', NULL, NULL, ${T}, ${T}),
        (202, 'rl-bob', 'rl-bob', 'Bob', 'writer', NULL, NULL, ${T}, ${T}),
        (203, 'rl-cal', 'rl-cal', 'Cal', 'writer', NULL, NULL, ${T}, ${T}),
        (204, 'rl-dee', 'rl-dee', 'Dee', 'writer', NULL, NULL, ${T}, ${T}),
        (205, 'rl-eli', 'rl-eli', 'Eli', 'writer', NULL, NULL, ${T}, ${T}),
        (206, 'rl-fay', 'rl-fay', 'Fay', 'writer', NULL, NULL, ${T}, ${T}),
        (207, 'rl-gus', 'rl-gus', 'Gus', 'writer', NULL, NULL, ${T}, ${T}),
        (208, 'rl-hal', 'rl-hal', 'Hal', 'writer', NULL, NULL, ${T}, ${T}),
        (209, 'rl-ivy', 'rl-ivy', 'Ivy', 'writer', NULL, NULL, ${T}, ${T}),
        (210, 'rl-jo', 'rl-jo', 'Jo', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        (${sq(sha256hex(FREE_OWNER_SESSION))}, 101, ${T}, ${T + DAY}),
        (${sq(sha256hex(FREE_WRITER_SESSION))}, 102, ${T}, ${T + DAY});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (31, 201, 'free-a', ${sq(sha256hex(FREE.a))}, 'writer', ${T}, NULL, NULL),
        (39, 201, 'free-a2', ${sq(sha256hex(FREE.a2))}, 'writer', ${T}, NULL, NULL),
        (32, 202, 'free-b', ${sq(sha256hex(FREE.b))}, 'writer', ${T}, NULL, NULL),
        (33, 203, 'free-broken', ${sq(sha256hex(FREE.broken))}, 'writer', ${T}, NULL, NULL),
        (34, 101, 'free-owner-bot', ${sq(sha256hex(FREE.owner))}, 'owner', ${T}, NULL, NULL),
        (35, 204, 'free-day', ${sq(sha256hex(FREE.day))}, 'writer', ${T}, NULL, NULL),
        (36, 205, 'free-cost', ${sq(sha256hex(FREE.cost))}, 'writer', ${T}, NULL, NULL),
        (37, 206, 'free-settle', ${sq(sha256hex(FREE.settle))}, 'writer', ${T}, NULL, NULL),
        (38, 207, 'free-autosave', ${sq(sha256hex(FREE.autosave))}, 'writer', ${T}, NULL, NULL),
        (40, 208, 'free-share-1', ${sq(sha256hex(FREE.s1))}, 'writer', ${T}, NULL, NULL),
        (41, 208, 'free-share-2', ${sq(sha256hex(FREE.s2))}, 'writer', ${T}, NULL, NULL),
        (42, 209, 'free-burst', ${sq(sha256hex(FREE.burst))}, 'writer', ${T}, NULL, NULL),
        (43, 210, 'free-which', ${sq(sha256hex(FREE.which))}, 'writer', ${T}, NULL, NULL);
      INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at, uploaded_by) VALUES
        (901, 'o/901.jpg', 'image/jpeg', 10, 4, 3, ${T}, 102),
        (902, 'o/902.jpg', 'image/jpeg', 10, 4, 3, ${T}, 102),
        (903, 'o/903.jpg', 'image/jpeg', 10, 4, 3, ${T}, 102);`);
  });
  after(async () => {
    await free?.stop();
  });
  const post = (bearer, body = {}) => api("POST", "/api/v1/posts", { bearer, body, on: free });
  /** The counter statements the Worker logged for `key`, oldest first. */
  const counted = (key, log = free.log()) =>
    [...log.matchAll(new RegExp(`rate_count ${key} minute=(\\d+) day=(\\d+) counted=(Allowed|Minute|Day) rows_read=(\\d+) rows_written=(\\d+)`, "g"))].map((m) => ({
      minute: Number(m[1]),
      allowed: m[3] === "Allowed",
      by: m[3],
      read: Number(m[4]),
      written: Number(m[5]),
    }));
  const row = (key) => free.query(`SELECT minute, n FROM rate_counts WHERE key = ${sq(key)}`)[0];
  const today = () => Math.floor(Date.now() / DAY);
  /** A caller at today's cap (the default 25,000 rows), its minute long past. */
  const atCap = (key, day = today(), rows = 25_000) =>
    free.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES (${sq(key)}, 0, 1, ${day}, ${rows})
      ON CONFLICT (key) DO UPDATE SET minute = 0, n = 1, day = ${day}, day_rows = ${rows}`);
  /** A session write must come from the site's own origin, which the sample sets. */
  const site = (as) => {
    if (!as.cookie) return as;
    const r = free.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
    return { ...as, headers: r ? { origin: JSON.parse(r.value_json) } : {} };
  };
  const dayOf = (key) => free.query(`SELECT day, day_rows FROM rate_counts WHERE key = ${sq(key)}`)[0];

  test("the 301st write in a minute is 429 api.rate_limited from D1 alone; a refusal writes no row; its user's other token too; another user's token still writes", async () => {
    await freshWindow(30);
    for (let i = 0; i < 300; i++) {
      const r = await post(FREE.a);
      assert.equal(r.status, 400, `write ${i + 1}: ${r.text}`);
    }
    const over = await post(FREE.a, { lang: "en", slug: "free-over", title: "Over", markdown: "x" });
    assert.equal(over.status, 429, over.text);
    assert.deepEqual(over.json, { error: "api.rate_limited" });
    assert.equal(over.headers.get("retry-after"), "60");
    assert.equal(free.query("SELECT COUNT(*) AS n FROM posts WHERE slug = 'free-over'")[0].n, 0, "nothing written");
    assert.equal((await api("POST", "/api/v1/tags", { bearer: FREE.a, body: { slug: "t", name: "T" }, on: free })).status, 429);
    assert.equal(free.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'api.limit_refused' AND error_code = 'api.rate_limited'")[0].n, 1, "logged once");
    assert.equal(row("write:user:201").n, 300, "refusals left the count at the limit");
    const same = await post(FREE.a2, { lang: "en", slug: "free-same", title: "Same", markdown: "x" });
    assert.equal(same.status, 429, `the user's other token shares the minute: ${same.text}`);
    // The cost, from D1's own meta (local D1; wrangler dev): an allowed write's counter
    // statement writes one row, a refused one none; neither reports a row read (the upsert's
    // key lookup is not counted as a read here).
    await quiet(free);
    const runs = counted("write:user:201");
    assert.equal(runs.length, 303, "one counter statement per write");
    const cost = (allowed) => [...new Set(runs.filter((r) => r.allowed === allowed).map((r) => `read ${r.read} written ${r.written}`))];
    assert.equal(runs.filter((r) => r.allowed).length, 300);
    assert.deepEqual(cost(true), ["read 0 written 1"], "an allowed write");
    assert.deepEqual(cost(false), ["read 0 written 0"], "a refusal");
    assert.equal((await post(FREE.b, { lang: "en", slug: "free-other", title: "Other", markdown: "x" })).status, 201);
  });

  test("the next minute starts fresh, on the same row", async () => {
    await freshWindow(10);
    const key = "write:user:202";
    assert.equal((await post(FREE.b)).status, 400);
    const now = row(key).minute;
    // As if this caller hit the limit a minute ago.
    free.exec(`UPDATE rate_counts SET minute = ${now - 1}, n = 300 WHERE key = ${sq(key)}`);
    assert.equal((await post(FREE.b)).status, 400, "allowed: a new minute");
    assert.deepEqual(row(key), { minute: now, n: 1 });
    // A count stamped a minute ahead (another isolate's clock) is not reset by a late clock.
    free.exec(`UPDATE rate_counts SET minute = ${now + 1}, n = 300 WHERE key = ${sq(key)}`);
    assert.equal((await post(FREE.b)).status, 429);
    assert.deepEqual(row(key), { minute: now + 1, n: 300 });
    assert.equal(free.query("SELECT COUNT(*) AS n FROM rate_counts WHERE key = " + sq(key))[0].n, 1, "one row per caller");
  });

  test("a token at its day's row cap is 429 api.daily_write_limit until 00:00 UTC, writing no row; owner tokens and writer sessions too; the owner's session is not capped", async () => {
    const refusedDay = () => free.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'api.limit_refused' AND error_code = 'api.daily_write_limit'")[0].n;
    const before = refusedDay();
    const tag = (as, slug) => api("POST", "/api/v1/tags", { ...site(as), body: { slug, name: slug }, on: free });
    for (const [who, key, as] of [
      ["an owner token", "write:user:101", { bearer: FREE.owner }],
      ["a writer token", "write:user:204", { bearer: FREE.day }],
      ["a writer session", "write:user:102", { cookie: FREE_WRITER_SESSION }],
    ]) {
      atCap(key);
      await quiet(free);
      const mark = free.log().length;
      const r = await tag(as, `day-${key.replaceAll(":", "-")}`);
      await quiet(free);
      assert.equal(r.status, 429, `${who}: ${r.text}`);
      assert.equal(r.json.error, "api.daily_write_limit", who);
      const reset = (today() + 1) * DAY;
      assert.equal(r.json.resets_at, reset, who);
      const retry = Number(r.headers.get("retry-after"));
      const left = Math.ceil((reset - Date.now()) / 1000);
      assert.ok(retry >= 1 && Math.abs(retry - left) <= 5, `${who}: Retry-After ${retry}, ${left} s to 00:00 UTC`);
      assert.equal(free.query(`SELECT COUNT(*) AS n FROM tags WHERE slug = 'day-${key.replaceAll(":", "-")}'`)[0].n, 0, `${who}: nothing written`);
      assert.deepEqual(dayOf(key), { day: today(), day_rows: 25_000 }, `${who}: the refusal added nothing`);
      assert.deepEqual(counted(key, free.log().slice(mark)).map((c) => [c.by, c.written]), [["Day", 0]], `${who}: the refusal wrote no row`);
      assert.doesNotMatch(free.log().slice(mark), /write_rows /, `${who}: no rows added after a refusal`);
    }
    // One api.limit_refused row per caller and minute: a second refusal adds none.
    assert.equal((await tag({ bearer: FREE.owner }, "day-again")).status, 429);
    assert.ok([3, 4].includes(refusedDay() - before), `one log row per caller (3), or 4 if a minute turned: ${refusedDay() - before}`);
    // The owner's own session: past the cap its own tokens are held at, still writes (its
    // minute is still limited, on a row of its own) and adds nothing to the day.
    atCap("write:user:101");
    const own = await tag({ cookie: FREE_OWNER_SESSION }, "day-owner-session");
    assert.equal(own.status, 201, own.text);
    assert.equal(dayOf("write:user:101").day_rows, 25_000, "the owner's session adds no rows to its day");
    // At its own minute's limit, the owner's session is refused by the minute, never the day.
    const minute = Math.floor(Date.now() / 60_000);
    free.exec(`UPDATE rate_counts SET minute = ${minute + 1}, n = 300 WHERE key = 'write:user:101:session'`);
    const held = await tag({ cookie: FREE_OWNER_SESSION }, "day-owner-full-minute");
    assert.equal(held.status, 429, held.text);
    assert.deepEqual(held.json, { error: "api.rate_limited" });
    assert.equal(held.headers.get("retry-after"), "60");
  });

  test("owner tokens at 300 a minute don't block the owner's browser save", async () => {
    const tag = (as, slug) => api("POST", "/api/v1/tags", { ...site(as), body: { slug, name: slug }, on: free });
    const minute = Math.floor(Date.now() / 60_000);
    // The owner's session starts with an empty minute of its own (an earlier test filled it).
    free.exec("DELETE FROM rate_counts WHERE key = 'write:user:101:session'");
    // The owner's tokens (an MCP agent, an import) filled the user's minute; a stamp one minute
    // ahead keeps it full whatever minute this runs in.
    free.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:101', ${minute + 1}, 300, ${today()}, 0)
      ON CONFLICT (key) DO UPDATE SET minute = excluded.minute, n = 300`);
    try {
      const agent = await tag({ bearer: FREE.owner }, "owner-token-full-minute");
      assert.equal(agent.status, 429, agent.text);
      const save = await tag({ cookie: FREE_OWNER_SESSION }, "owner-session-own-minute");
      assert.equal(save.status, 201, save.text);
    } finally {
      free.exec("DELETE FROM rate_counts WHERE key IN ('write:user:101', 'write:user:101:session')");
    }
  });

  test("the day restarts at 00:00 UTC; a day stamped ahead (another isolate's clock) is not reset by a late one", async () => {
    const key = "write:user:204";
    atCap(key, today() - 1);
    const r = await api("POST", "/api/v1/tags", { bearer: FREE.day, body: { slug: "new-day", name: "New day" }, on: free });
    assert.equal(r.status, 201, r.text);
    const d = dayOf(key);
    assert.equal(d.day, today());
    assert.ok(d.day_rows > 0 && d.day_rows < 50, `a new day counts this write's rows only: ${d.day_rows}`);
    atCap(key, today() + 1);
    const late = await api("POST", "/api/v1/tags", { bearer: FREE.day, body: { slug: "late", name: "Late" }, on: free });
    assert.equal(late.status, 429, late.text);
    assert.equal(late.json.error, "api.daily_write_limit");
  });

  test("a write adds exactly D1's own rows_written to its day: counter + work + the add itself; measured costs", async () => {
    const key = "write:user:205";
    /** Runs one request; returns D1's rows per statement in it and what the day gained. */
    const measure = async (method, path, body) => {
      const before = dayOf(key)?.day_rows ?? 0;
      await quiet(free);
      const mark = free.log().length;
      const r = await api(method, path, { bearer: FREE.cost, body, on: free });
      await quiet(free);
      const log = free.log().slice(mark);
      const stmts = [...log.matchAll(/d1\.rows (\S+) written=(\d+)/g)].map((m) => [m[1], Number(m[2])]);
      const total = stmts.reduce((t, [, n]) => t + n, 0);
      const added = [...log.matchAll(new RegExp(`write_rows ${key} day=\\d+ rows=(\\d+)`, "g"))].map((m) => Number(m[1]));
      return { r, stmts, total, added, gained: dayOf(key).day_rows - before };
    };
    const tags = [];
    for (const slug of ["cost-a", "cost-b", "cost-c"]) {
      const t = await measure("POST", "/api/v1/tags", { slug, name: slug });
      assert.equal(t.r.status, 201, t.r.text);
      assert.deepEqual(t.added, [t.total], "the sum added is D1's total for the request");
      assert.equal(t.gained, t.total, "and the day gained exactly that");
      tags.push(t.r.json.id);
    }
    const md = (word) => `# Draft ${word}\n\nSome text ${word}.\n\n![a](/media/901.avif)\n\n![b](/media/902.avif)\n\n![c](/media/903.avif)\n`;
    const create = await measure("POST", "/api/v1/posts", { lang: "en", slug: "cost-draft", title: "Cost draft", markdown: md("one"), tags });
    assert.equal(create.r.status, 201, create.r.text);
    assert.deepEqual(create.r.json.media_ids, [901, 902, 903]);
    assert.equal(create.gained, create.total);
    assert.deepEqual(create.added, [create.total]);
    const save = await measure("PATCH", `/api/v1/posts/${create.r.json.id}`, { expected_version: create.r.json.version, title: "Cost draft", markdown: md("two") });
    assert.equal(save.r.status, 200, save.r.text);
    assert.equal(save.gained, save.total);
    for (const m of [create, save]) {
      assert.deepEqual(m.stmts.filter(([n]) => n === "count_write" || n === "add_day_rows"), [["count_write", 1], ["add_day_rows", 1]], "the budget's own cost: 2 rows");
    }
    console.log(`measured rows_written: post create (3 tags, 3 images) ${create.total} = ${JSON.stringify(create.stmts)}; draft save (PATCH title+markdown, 3 tags, 3 images) ${save.total} = ${JSON.stringify(save.stmts)}`);
  });

  test("write_daily_rows: an owner session sets it, a token gets 403, out of range is 400; the cap follows it", async () => {
    const put = (as, value) => api("PUT", "/api/v1/settings/write_daily_rows", { ...site(as), body: { value }, on: free });
    // Callers left at the cap by the tests above: a capped write is refused before its handler.
    free.exec("DELETE FROM rate_counts WHERE key IN ('write:user:101', 'write:user:101:session', 'write:user:102', 'write:user:204')");
    for (const [who, as] of [["an owner token", { bearer: FREE.owner }], ["a writer token", { bearer: FREE.day }], ["a writer session", { cookie: FREE_WRITER_SESSION }]]) {
      const r = await put(as, 10);
      assert.equal(r.status, 403, `${who}: ${r.text}`);
    }
    assert.equal(free.query("SELECT COUNT(*) AS n FROM settings WHERE key = 'write_daily_rows'")[0].n, 0);
    for (const bad of [-1, 1_000_001, "many", 1.5]) assert.equal((await put({ cookie: FREE_OWNER_SESSION }, bad)).status, 400, `value ${bad}`);
    assert.equal((await put({ cookie: FREE_OWNER_SESSION }, 100)).status, 204);
    // Writer 204 at the lowered cap of 100 rows: a write first reserves EST rows, so it passes
    // only while EST more still fit.
    atCap("write:user:204", today(), 100 - EST + 1);
    const r = await api("POST", "/api/v1/tags", { bearer: FREE.day, body: { slug: "low-cap", name: "Low" }, on: free });
    assert.equal(r.status, 429, r.text);
    assert.equal(r.json.error, "api.daily_write_limit");
    assert.equal(dayOf("write:user:204").day_rows, 100 - EST + 1, "a refusal reserves nothing");
    atCap("write:user:204", today(), 100 - EST);
    assert.equal((await api("POST", "/api/v1/tags", { bearer: FREE.day, body: { slug: "low-cap", name: "Low" }, on: free })).status, 201, "room for one estimate: one write");
    const after = dayOf("write:user:204").day_rows;
    assert.ok(after > 100 - EST && after <= 100, `the reservation settled to the write's own rows: ${after}`);
    assert.equal((await api("DELETE", "/api/v1/settings/write_daily_rows", { ...site({ cookie: FREE_OWNER_SESSION }), on: free })).status, 204);
    const ref = await api("GET", "/api/v1/reference", { bearer: FREE.owner, on: free });
    assert.deepEqual(ref.json.settings.find((s) => s.key === "write_daily_rows"), { key: "write_daily_rows", type: "integer", min: 0, max: 1_000_000, default: 25_000 });
  });

  // Issue #197 review: tokens are free to mint, so a budget per token is no budget.
  test("two tokens of one writer share one day budget; another writer's token still writes", async () => {
    const put = (value) => api("PUT", "/api/v1/settings/write_daily_rows", { ...site({ cookie: FREE_OWNER_SESSION }), body: { value }, on: free });
    const tag = (bearer, slug) => api("POST", "/api/v1/tags", { bearer, body: { slug, name: slug }, on: free });
    assert.equal((await put(120)).status, 204);
    try {
      let first;
      for (let i = 0; i < 60 && !first; i++) {
        const r = await tag(FREE.s1, `share-${i}`);
        if (r.status === 429) first = r;
        else assert.equal(r.status, 201, `write ${i + 1}: ${r.text}`);
      }
      assert.equal(first?.json?.error, "api.daily_write_limit", "the first token ran out of the day");
      const second = await tag(FREE.s2, "share-second");
      assert.equal(second.status, 429, `the same writer's second token: ${second.text}`);
      assert.equal(second.json.error, "api.daily_write_limit");
      assert.equal(free.query("SELECT COUNT(*) AS n FROM tags WHERE slug = 'share-second'")[0].n, 0, "nothing written");
      assert.equal((await tag(FREE.autosave, "share-other")).status, 201, "another writer has its own budget");
    } finally {
      assert.equal((await api("DELETE", "/api/v1/settings/write_daily_rows", { ...site({ cookie: FREE_OWNER_SESSION }), on: free })).status, 204);
    }
  });

  test("concurrent writes from a caller with room for one estimate: at most one passes, the day never past the cap", async () => {
    const key = "write:user:209";
    // The old per-token key too, so this holds the reservation alone to account.
    for (const k of [key, "write:token:42"]) atCap(k, today(), 25_000 - EST);
    await quiet(free);
    const mark = free.log().length;
    const all = await Promise.all(Array.from({ length: 8 }, (_, i) => api("POST", "/api/v1/tags", { bearer: FREE.burst, body: { slug: `burst-${i}`, name: `Burst ${i}` }, on: free })));
    const codes = all.map((r) => r.status).sort();
    assert.deepEqual(codes, [201, 429, 429, 429, 429, 429, 429, 429], all.map((r) => r.text).join("\n"));
    for (const r of all.filter((r) => r.status === 429)) assert.equal(r.json.error, "api.daily_write_limit");
    await quiet(free);
    const runs = counted(key, free.log().slice(mark));
    assert.deepEqual(runs.filter((c) => !c.allowed).map((c) => c.written), [0, 0, 0, 0, 0, 0, 0], "refusals wrote no row");
    const d = dayOf(key);
    assert.ok(d.day_rows > 25_000 - EST && d.day_rows <= 25_000, `the day holds the one write's own rows: ${d.day_rows}`);
  });

  test("a refused write stays refused when the read of which limit refused fails", async () => {
    const key = "write:user:210";
    const tag = (slug) => api("POST", "/api/v1/tags", { bearer: FREE.which, body: { slug, name: slug }, on: free });
    assert.equal((await tag("which-1")).status, 201);
    // A minute stamped ahead and full refuses the upsert; a text day_rows (SQLite keeps it in an
    // INTEGER column, and 'x' >= 0 passes the CHECK) makes the follow-up read fail to decode.
    // The old per-token key too, so this holds the error handling alone to account.
    const minute = Math.floor(Date.now() / 60_000) + 1;
    free.exec(`UPDATE rate_counts SET minute = ${minute}, n = 300, day_rows = 'x' WHERE key IN (${sq(key)}, 'write:token:43')`);
    try {
      await quiet(free);
      const mark = free.log().length;
      const r = await tag("which-2");
      await quiet(free);
      assert.equal(r.status, 429, r.text);
      assert.deepEqual(r.json, { error: "api.rate_limited" });
      assert.equal(free.query("SELECT COUNT(*) AS n FROM tags WHERE slug = 'which-2'")[0].n, 0, "nothing written");
      const log = free.log().slice(mark);
      assert.match(log, new RegExp(`count_write: ${key} refused, which limit unknown \\(.+\\); answering the minute`), log);
      assert.ok(!log.includes(FREE.which), "the token's secret is not in the log");
    } finally {
      free.exec(`DELETE FROM rate_counts WHERE key IN (${sq(key)}, 'write:token:43')`);
    }
  });

  test("a D1 error in the counter allows the write and says so in the log", async () => {
    free.exec("ALTER TABLE rate_counts RENAME TO rate_counts_away");
    try {
      const r = await post(FREE.broken, { lang: "en", slug: "free-broken", title: "Broken", markdown: "x" });
      await quiet(free);
      assert.equal(r.status, 201, r.text);
      assert.match(free.log(), /write count for write:user:203 failed, allowing: /);
    } finally {
      free.exec("ALTER TABLE rate_counts_away RENAME TO rate_counts");
    }
  });

  test("a D1 error adding a write's rows to its day keeps the write and logs it with the request id and key, no secret", async () => {
    const key = "write:user:206";
    // Fails only settle's UPDATE (day_rows changes, n and minute unchanged). The counter's
    // upsert always changes n or minute, so it still counts.
    free.exec(`CREATE TRIGGER settle_fails BEFORE UPDATE ON rate_counts
      WHEN NEW.n = OLD.n AND NEW.minute = OLD.minute AND NEW.day_rows <> OLD.day_rows
      BEGIN SELECT RAISE(ABORT, 'settle test'); END`);
    try {
      await freshWindow(10);
      // Two writes: the first inserts the counter row, the second takes the upsert's update path.
      for (const n of [1, 2]) {
        const rid = `settle-${n}-${randomBytes(6).toString("hex")}`;
        await quiet(free);
        const mark = free.log().length;
        const r = await api("POST", "/api/v1/tags", { bearer: FREE.settle, body: { slug: `settle-${n}`, name: `Settle ${n}` }, headers: { "cf-ray": rid }, on: free });
        await quiet(free);
        assert.equal(r.status, 201, `write ${n}: ${r.text}`);
        const log = free.log().slice(mark);
        assert.match(log, new RegExp(`\\[${rid}\\] adding \\d+ written rows to ${key}'s day failed, not counted \\(its ${EST}-row reservation stays\\): .*settle test`), `write ${n}: ${log}`);
        assert.ok(!log.includes(FREE.settle), "the token's secret is not in the log");
        assert.ok(!log.includes(sha256hex(FREE.settle)), "nor its hash");
      }
      assert.deepEqual(free.query(`SELECT n, day_rows FROM rate_counts WHERE key = ${sq(key)}`)[0], { n: 2, day_rows: 2 * EST }, "both counted; their reservations stay, settled by neither");
    } finally {
      free.exec("DROP TRIGGER IF EXISTS settle_fails");
    }
  });

  test("a write whose count failed adds all its rows to the day, not rows minus a reservation it never made", async () => {
    const key = "write:user:206";
    const day = Math.floor(Date.now() / DAY);
    free.exec(`DELETE FROM rate_counts WHERE key = ${sq(key)}`);
    free.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES (${sq(key)}, 0, 1, ${day}, 1000)`);
    // Fails only the counter's upsert (a BEFORE INSERT trigger fires before its conflict
    // update); settle's plain UPDATE still runs.
    free.exec(`CREATE TRIGGER count_fails BEFORE INSERT ON rate_counts WHEN NEW.key = ${sq(key)}
      BEGIN SELECT RAISE(ABORT, 'count test'); END`);
    try {
      await quiet(free);
      const mark = free.log().length;
      const r = await api("POST", "/api/v1/tags", { bearer: FREE.settle, body: { slug: "count-fails", name: "Count fails" }, on: free });
      await quiet(free);
      assert.equal(r.status, 201, r.text);
      const log = free.log().slice(mark);
      assert.match(log, new RegExp(`write count for ${key} failed, allowing: .*count test`), log);
      const rows = Number(log.match(new RegExp(`write_rows ${key} day=${day} rows=(\\d+)`))?.[1]);
      assert.ok(rows > 0, log);
      assert.equal(free.query(`SELECT day_rows FROM rate_counts WHERE key = ${sq(key)}`)[0].day_rows, 1000 + rows, "every row the write wrote is counted");
    } finally {
      free.exec("DROP TRIGGER IF EXISTS count_fails");
      free.exec(`DELETE FROM rate_counts WHERE key = ${sq(key)}`);
    }
  });

  test("D1 rows one editor autosave writes (the admin's exact requests), measured", async () => {
    // What web/admin/src/editor/sync.ts sends 3 s after the last keystroke (trailing debounce):
    // the first save of a new post is POST /api/v1/posts {lang, slug, title, markdown, client_id};
    // every later one PATCH /api/v1/posts/{id} {expected_version, title, markdown}.
    const words = "the quiet river runs past old stone walls where morning light finds every window and small boats wait for wind".split(" ");
    const para = (i) => Array.from({ length: 60 }, (_, j) => words[(i * 7 + j) % words.length]).join(" ") + ".";
    const body = (extra = "") =>
      Array.from({ length: 25 }, (_, i) => (i % 5 === 0 ? `## Part ${i / 5 + 1}\n\n` : "") + para(i)).join("\n\n") + extra + "\n";
    const md = body();
    const count = md.split(/\s+/).filter(Boolean).length;
    assert.ok(count >= 1500, `about 1,500 words: ${count}`);
    const title = "A long walk by the river";
    /** One request; D1's rows per statement in it, their sum, and what settle added to the day. */
    const measure = async (as, method, path, b) => {
      await quiet(free);
      const mark = free.log().length;
      const r = await api(method, path, { ...site(as), body: b, on: free });
      await quiet(free);
      const log = free.log().slice(mark);
      const stmts = [...log.matchAll(/d1\.rows (\S+) written=(\d+)/g)].map((m) => [m[1], Number(m[2])]);
      const added = [...log.matchAll(/write_rows \S+ day=\d+ rows=(\d+)/g)].map((m) => Number(m[1]));
      return { r, stmts, total: stmts.reduce((t, [, n]) => t + n, 0), added };
    };
    const owner = site({ cookie: FREE_OWNER_SESSION });
    const tags = [];
    for (const slug of ["river", "walks", "autumn"]) {
      const t = await api("POST", "/api/v1/tags", { ...owner, body: { slug: `as-${slug}`, name: slug }, on: free });
      assert.equal(t.status, 201, t.text);
      tags.push(t.json.id);
    }
    const out = {};
    for (const [who, as] of [["owner session", { cookie: FREE_OWNER_SESSION }], ["writer token", { bearer: FREE.autosave }]]) {
      const slug = `autosave-${who.replace(" ", "-")}`;
      const tiny = await measure(as, "POST", "/api/v1/posts", { lang: "en", slug: `${slug}-tiny`, title: "A", markdown: "", client_id: randomUUID() });
      assert.equal(tiny.r.status, 201, tiny.r.text);
      const create = await measure(as, "POST", "/api/v1/posts", { lang: "en", slug, title, markdown: md, client_id: randomUUID() });
      assert.equal(create.r.status, 201, create.r.text);
      // A save sends tags only when they changed (editor/meta.ts diffFields): set once here, so the measured saves are text-only.
      const tagged = await api("PATCH", `/api/v1/posts/${create.r.json.id}`, { ...site(as), body: { expected_version: create.r.json.version, tags }, on: free });
      assert.equal(tagged.status, 200, tagged.text);
      const sentence = await measure(as, "PATCH", `/api/v1/posts/${tagged.json.id}`, { expected_version: tagged.json.version, title, markdown: body("\n\nAnd then the rain came down over the hills.") });
      assert.equal(sentence.r.status, 200, sentence.r.text);
      const word = await measure(as, "PATCH", `/api/v1/posts/${tagged.json.id}`, { expected_version: sentence.r.json.version, title, markdown: body("\n\nAnd then the snow came down over the hills.") });
      assert.equal(word.r.status, 200, word.r.text);
      out[who] = { tiny, create, sentence, word };
      for (const m of Object.values(out[who])) {
        assert.ok(m.total > 0, `${who}: D1 reported rows written`);
        if (as.bearer) assert.deepEqual(m.added, [m.total], `${who}: settle adds D1's own total`);
      }
      // Measured 2026-11-30: rows follow the schema's rows and indexes, not the text's length
      // (create 26, save 33 for the owner; +1 for settle when capped). A range, so an added
      // index moves it without failing; a cost that grows with the text would.
      const o = out[who];
      assert.equal(o.tiny.total, o.create.total, `${who}: a first save costs the same, title only or ${count} words`);
      assert.equal(o.sentence.total, o.word.total, `${who}: a save costs the same, a sentence or one word`);
      for (const m of Object.values(o)) assert.ok(m.total >= 10 && m.total <= 60, `${who}: ${m.total} rows, expected 10..60`);
    }
    const show = (m) => `${m.total} ${JSON.stringify(m.stmts)}`;
    for (const [who, o] of Object.entries(out)) {
      console.log(
        `autosave rows_written (${who}): first save, title only ${show(o.tiny)}; first save, ${count} words ${show(o.create)}; ` +
          `save after a new sentence (3 tags) ${show(o.sentence)}; save after a one-word edit (3 tags) ${show(o.word)}`,
      );
    }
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
    const claims = w.query("SELECT COUNT(*) AS n FROM log_claims WHERE key = 'write:user:112'")[0].n;
    const q = new URLSearchParams({ name: "late.jpg", mime: "image/jpeg", width: 10, height: 10 });
    const mark = w.log().length;
    for (let i = 0; i < 50; i++) {
      const r = await api("POST", `/api/v1/media?${q}`, { bearer: TOK.backfill, raw: jpeg(10, 10) });
      assert.equal(r.status, 429, `refusal ${i + 1}: ${r.text}`);
      assert.equal(r.json.left_bytes, 0);
    }
    assert.equal(refusals("media.daily_quota"), before + 1);
    const row = w.query("SELECT actor_id, detail FROM system_log WHERE kind = 'api.limit_refused' AND error_code = 'media.daily_quota' ORDER BY id DESC LIMIT 1")[0];
    assert.equal(row.actor_id, 112);
    assert.match(row.detail, /encoder #27/);
    assert.match(row.detail, /upload_daily_bytes/);
    // Every refusal is still in the Worker log.
    assert.equal(await logCount(mark, /media\.daily_quota \d+ bytes/g, 50), 50, "one Worker log line per refusal, within 10 s");
    assert.equal(w.query("SELECT COUNT(*) AS n FROM log_claims WHERE key = 'write:user:112'")[0].n, claims + 1, "one claim row");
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
    assert.deepEqual(ref.json.settings.find((s) => s.key === "upload_daily_bytes"), { key: "upload_daily_bytes", type: "integer", min: 0, max: 2 ** 40, default: cap });
  });
});
