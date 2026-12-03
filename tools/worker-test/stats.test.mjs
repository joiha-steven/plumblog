// Analytics collection (docs/ARCHITECTURE.md, Analytics): POST /_pb/hit and feed points, answered by
// crates/worker/js/entry.mjs. Local Analytics Engine writes are a no-op that cannot be read back, so
// the Worker runs a test-only wrapper module (written below, never shipped) that hands the build's
// entry a recording STATS binding which also enforces Analytics Engine's limits, sets `request.cf`
// from a test header, and can shift the clock for the day-change tests.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { quietRoutes, r2File, startWorker } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");

const WRAPPER = `
import Entry from ${JSON.stringify(join(OUT, "entry.mjs"))};
import { WorkerEntrypoint } from "cloudflare:workers";
const points = [];
const bad = [];
let shift = 0;
const now = Date.now;
Date.now = () => now() + shift;
// Analytics Engine limits: 20 blobs, 20 doubles, one index of at most 96 bytes, 16 KB of blobs.
const bytes = (s) => new TextEncoder().encode(s).length;
function check(p) {
  const { indexes, blobs, doubles } = p;
  if (!Array.isArray(indexes) || indexes.length !== 1 || typeof indexes[0] !== "string" || bytes(indexes[0]) > 96) return "index";
  if (!Array.isArray(blobs) || blobs.length > 20 || !blobs.every((b) => typeof b === "string")) return "blobs";
  if (blobs.reduce((n, b) => n + bytes(b), 0) > 16384) return "blob bytes";
  if (!Array.isArray(doubles) || doubles.length > 20 || !doubles.every((d) => typeof d === "number" && Number.isFinite(d))) return "doubles";
}
const STATS = {
  writeDataPoint(p) {
    const why = check(p);
    if (why) {
      bad.push({ why, p });
      throw new Error("writeDataPoint: " + why);
    }
    points.push(structuredClone(p));
  },
};
// Subrequests of one hit, by kind (every D1, R2, Cache API and fetch call; Analytics Engine
// writes apart). Tests send hits one at a time when they read these.
let calls;
const reset = () => (calls = { d1: 0, r2: 0, cache: 0, fetch: 0, ae: 0 });
reset();
// Two hits racing on a corrupt salt: the "hold" hit stops at its ETag-conditioned put until the
// "release" hit (sent once the holder is waiting) has finished, then puts with its stale ETag.
// Flags polled, not shared promises: workerd does not let one request wake another.
let race;
const until = async (f) => {
  for (let i = 0; !f(); i++) {
    if (i > 500) throw new Error("test: race hook timed out");
    await new Promise((ok) => setTimeout(ok, 10));
  }
};
// Counts every method call on a binding; \`fail\` ("1", or a comma list of method names) makes
// those throw instead; \`hold\`: see race.
const counted = (obj, kind, fail, hold) => new Proxy(obj, {
  get(t, k) {
    const v = t[k];
    if (typeof v !== "function") return v;
    return (...a) => {
      if (hold && k === "put" && a[2]?.onlyIf?.etagMatches) {
        return (async () => {
          const mine = calls;
          race.waiting = true;
          await until(() => race.open);
          calls = mine;
          calls[kind]++;
          return v.apply(t, a);
        })();
      }
      calls[kind]++;
      if (fail === "1" || fail?.split(",").includes(k)) throw new Error("test: " + kind + " unavailable");
      return v.apply(t, a);
    };
  },
});
// Moves the clock by this much right after the next salt lookup in the Cache API (a hit whose
// day ends between its start and its salt create).
let shiftAfterCache = 0;
const C = Object.getPrototypeOf(caches.default);
for (const m of ["match", "put", "delete"]) {
  const f = C[m];
  C[m] = function (...a) {
    calls.cache++;
    const r = f.apply(this, a);
    if (m === "match" && shiftAfterCache && String(a[0].url ?? a[0]).includes("/__pb_salt/")) (shift += shiftAfterCache), (shiftAfterCache = 0);
    return r;
  };
}
const realFetch = globalThis.fetch;
globalThis.fetch = (...a) => (calls.fetch++, realFetch(...a));
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");
// The entry counts a feed in ctx.waitUntil, after its answer: the points and a counted
// request's call totals wait for that work, so they see it.
const pending = new Set();
const tracked = (ctx) => new Proxy(ctx, {
  get(t, k) {
    if (k !== "waitUntil") return typeof t[k] === "function" ? t[k].bind(t) : t[k];
    return (p) => {
      const q = Promise.resolve(p).catch(() => {}).finally(() => pending.delete(q));
      pending.add(q);
      t.waitUntil(p);
    };
  },
});
const settled = async () => {
  while (pending.size) await Promise.all([...pending]);
};
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    if (u.pathname === "/__stats/points") return await settled(), Response.json({ points: points.splice(0), bad: bad.splice(0) });
    if (u.pathname === "/__stats/clock") return (shift = Number(u.searchParams.get("shift"))), new Response("ok");
    // An R2 object's bytes as hex (GET), or one written unconditionally from hex (PUT).
    if (u.pathname === "/__stats/r2") {
      const key = u.searchParams.get("key");
      if (req.method === "PUT") return await this.env.MEDIA.put(key, Uint8Array.from((await req.text()).match(/../g), (x) => parseInt(x, 16))), new Response("ok");
      if (req.method === "DELETE") return await this.env.MEDIA.delete(key), new Response("ok");
      const o = await this.env.MEDIA.get(key);
      return o ? new Response(hex(await o.arrayBuffer())) : new Response("", { status: 404 });
    }
    const h = req.headers;
    const stats = { writeDataPoint: (p) => (calls.ae++, STATS.writeDataPoint(p)) };
    const env = { ...this.env, STATS: h.has("x-test-unbound") ? undefined : stats };
    const cf = JSON.parse(h.get("x-test-cf") ?? "{}");
    // Hits only: the wasm side (feeds, pages) gets the real bindings.
    // A feed GET opts in to counting with x-test-count (its render's own calls are counted too).
    if (u.pathname !== "/_pb/hit" && !h.has("x-test-count")) return new Entry(tracked(this.ctx), env).fetch(new Request(req, { cf }));
    env.DB = counted(this.env.DB, "d1", h.has("x-test-d1-fail") ? "1" : null);
    const role = h.get("x-test-race");
    env.MEDIA = counted(this.env.MEDIA, "r2", h.get("x-test-r2-fail"), role === "hold");
    if (role === "hold") race = { waiting: false, open: false };
    if (role === "release") await until(() => race?.waiting);
    shiftAfterCache = Number(h.get("x-test-shift-after-cache") ?? 0);
    reset();
    const res = await new Entry(tracked(this.ctx), env).fetch(new Request(req, { cf }));
    const atAnswer = JSON.stringify(calls);
    await settled();
    const out = new Response(res.body, res);
    out.headers.set("x-test-calls-at-answer", atAnswer);
    out.headers.set("x-test-calls", JSON.stringify(calls));
    if (role === "release") race.open = true;
    return out;
  }
  scheduled(e) {
    return new Entry(this.ctx, this.env).scheduled(e);
  }
}
`;

let worker, main;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-stats-"));
  main = join(dir, "stats-wrapper.mjs");
  writeFileSync(main, WRAPPER);
  worker = await startWorker({ main });
  await statsSwitch(true);
});
/** The stats plugin's R2 marker (what the plugin route writes): present means on. */
async function statsSwitch(on) {
  const r = await fetch(`${worker.url}/__stats/r2?key=plugins/on/stats`, { method: on ? "PUT" : "DELETE", body: on ? "01" : undefined });
  assert.equal(r.status, 200);
}
after(async () => {
  await worker?.stop();
});

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
const DESKTOP = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
let ipN = 0;
/** A fresh visitor address per call, unless a test passes its own. */
const freshIp = () => `198.51.100.${++ipN}`;

/** Sends one hit; `body` is JSON-encoded unless it is already a string. */
async function hit(body, { ip = freshIp(), ua = DESKTOP, headers = {}, cf, method = "POST" } = {}) {
  const h = { "user-agent": ua, "cf-connecting-ip": ip, "content-type": "text/plain;charset=UTF-8", "sec-fetch-site": "same-origin", origin: worker.url, ...headers };
  if (cf) h["x-test-cf"] = JSON.stringify(cf);
  for (const k in h) if (h[k] === undefined) delete h[k];
  const init = { method, headers: h };
  if (method === "POST") init.body = typeof body === "string" ? body : JSON.stringify(body);
  return fetch(`${worker.url}/_pb/hit`, init);
}
/** Points written since the last call; fails on any point that broke Analytics Engine's limits. */
async function points() {
  const r = await (await fetch(`${worker.url}/__stats/points`)).json();
  assert.deepEqual(r.bad, [], "points over Analytics Engine limits");
  return r.points;
}
/** Waits (bounded) for wrangler's output to show `re`: it reaches the pipe after the response. */
async function logged(re, ms = 5_000) {
  const end = Date.now() + ms;
  while (!re.test(worker.log())) {
    if (Date.now() > end) assert.match(worker.log(), re);
    await new Promise((ok) => setTimeout(ok, 50));
  }
}
const view = (extra = {}) => ({ k: "v", p: "/hello-world", l: "en", ...extra });
const hide = (extra = {}) => ({ k: "h", p: "/hello-world", d0: 0, d1: 60, e: 12000, ...extra });
/** One hit that must be dropped: 204 (or `status`) and nothing written. */
async function dropped(body, opts, status = 204) {
  await points();
  const r = await hit(body, opts);
  assert.equal(r.status, status);
  assert.equal(await r.text(), "");
  assert.deepEqual(await points(), []);
}
/** One accepted hit: 204, exactly one point, returned. */
async function accepted(body, opts) {
  await points();
  const r = await hit(body, opts);
  assert.equal(r.status, 204);
  const ps = await points();
  assert.equal(ps.length, 1, "one point");
  return ps[0];
}

test("load hit: every field in its documented position", async () => {
  const p = await accepted(
    view({ p: "/search", l: "vi", r: "https://www.google.com/search?q=x", s: "?q=%20%20Hello%20%20World%20&utm_source=news&utm_medium=cpc&utm_campaign=launch&utm_term=x", z: 1 }),
    { ua: IPHONE, cf: { country: "VN" } },
  );
  assert.match(p.indexes[0], /^[0-9a-f]{32}$/);
  assert.deepEqual(p.blobs, ["view", "/search", "vi", "search", "google.com", "news", "cpc", "launch", "VN", "phone", "ios", "safari", "hello world", ""]);
  assert.deepEqual(p.doubles, [1, 1, 0, 0, 0, 1, 0]);
});

test("load hit: q is kept only on a search path, at most 64 characters", async () => {
  const long = "A".repeat(80);
  const p = await accepted(view({ p: "/vi/search", s: `?q=${long}` }));
  assert.equal(p.blobs[12], "a".repeat(64));
  const q = await accepted(view({ s: "?q=secret" }));
  assert.equal(q.blobs[12], "");
  assert.deepEqual(q.blobs.slice(9, 12), ["computer", "windows", "chrome"]);
});

test("hide hit: path and depth/engaged doubles only, same visitor hash as the load hit", async () => {
  const ip = freshIp();
  const v = await accepted(view(), { ip, cf: { country: "DE" } });
  const h = await accepted(hide({ d0: 25, d1: 100, e: 86400000 }), { ip, cf: { country: "DE" } });
  assert.equal(h.indexes[0], v.indexes[0]);
  assert.deepEqual(h.blobs, ["depth", "/hello-world", "", "", "", "", "", "", "", "", "", "", "", ""]);
  assert.deepEqual(h.doubles, [0, 0, 25, 100, 86400000, 0, 0]);
});

// One sample user agent per bot or tool the design names (docs/ARCHITECTURE.md, Analytics),
// [name, user agent]: BOTS folds most names into its generic row, so the names are kept here.
const BOT_UAS = [
  ["Googlebot", "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"],
  ["bingbot", "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)"],
  ["Applebot", "Mozilla/5.0 (Macintosh) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/13.1 Safari/605.1.15 (Applebot/0.1)"],
  ["YandexBot", "Mozilla/5.0 (compatible; YandexBot/3.0; +http://yandex.com/bots)"],
  ["Baiduspider", "Mozilla/5.0 (compatible; Baiduspider/2.0; +http://www.baidu.com/search/spider.html)"],
  ["DuckDuckBot", "DuckDuckBot/1.1; (+http://duckduckgo.com/duckduckbot.html)"],
  ["GPTBot", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; +https://openai.com/gptbot)"],
  ["ChatGPT-User", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; ChatGPT-User/1.0; +https://openai.com/bot"],
  ["OAI-SearchBot", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; OAI-SearchBot/1.0; +https://openai.com/searchbot"],
  ["ClaudeBot", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; ClaudeBot/1.0; +claudebot@anthropic.com)"],
  ["Claude-User", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; Claude-User/1.0)"],
  ["anthropic-ai", "anthropic-ai"],
  ["PerplexityBot", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; PerplexityBot/1.0; +https://perplexity.ai/perplexitybot)"],
  ["CCBot", "CCBot/2.0 (https://commoncrawl.org/faq/)"],
  ["Bytespider", "Mozilla/5.0 (Linux; Android 5.0) AppleWebKit/537.36 (KHTML, like Gecko) Mobile Safari/537.36 (compatible; Bytespider; spider-feedback@bytedance.com)"],
  ["Amazonbot", "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; Amazonbot/0.1; +https://developer.amazon.com/support/amazonbot)"],
  ["facebookexternalhit", "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)"],
  ["Twitterbot", "Twitterbot/1.0"],
  ["Slackbot", "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)"],
  ["Discordbot", "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)"],
  ["LinkedInBot", "LinkedInBot/1.0 (compatible; Mozilla/5.0; Apache-HttpClient +http://www.linkedin.com)"],
  ["WhatsApp", "WhatsApp/2.23.20.0"],
  ["TelegramBot", "TelegramBot (like TwitterBot)"],
  ["HeadlessChrome", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/131.0.0.0 Safari/537.36"],
  ["Lighthouse", "Mozilla/5.0 (Linux; Android 11; moto g power (2022)) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36 Lighthouse"],
  ["Chrome-Lighthouse", "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome-Lighthouse"],
  ["PageSpeed", "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 PageSpeed"],
  ["PTST", "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 PTST/240101.000000"],
  ["UptimeRobot", "Mozilla/5.0+(compatible; UptimeRobot/2.0; http://www.uptimerobot.com/)"],
  ["Pingdom", "Pingdom.com_bot_version_1.4_(http://www.pingdom.com/)"],
  ["StatusCake", "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 StatusCake"],
  ["generic crawler", "SomeCrawler/1.0 (+https://example.com)"],
  ["curl", "curl/8.7.1"],
  ["python-requests", "python-requests/2.32.3"],
];
// Real readers whose user agent contains "bot", "crawl" or "spider" inside another word.
const READER_UAS = [
  ["CUBOT phone", "Mozilla/5.0 (Linux; Android 13; CUBOT P50 Build/TP1A.220624.014) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36"],
];

// The shipped tables, read from the source (entry.mjs imports cloudflare:workers, so Node cannot
// import it), to prove every row has its own case.
const SRC = readFileSync(join(ROOT, "crates/worker/js/stats.mjs"), "utf8");
const table = (name) => new Function(`return [${new RegExp(`export const ${name} = \\[([\\s\\S]*?)\\];`).exec(SRC)[1]}]`)();
const BOTS = table("BOTS");
test("BOT_UAS: each sample names its bot and every BOTS row is used", () => {
  for (const [name, ua] of BOT_UAS) if (name !== "generic crawler") assert.ok(ua.includes(name), name);
  BOTS.forEach((r) => assert.ok(BOT_UAS.some(([, ua]) => r.test(ua)), `no sample for ${r}`));
});
for (const [name, ua] of BOT_UAS) test(`bot dropped: ${name}`, () => dropped(view(), { ua }));
for (const [name, ua] of READER_UAS) test(`reader accepted: ${name}`, () => accepted(view(), { ua }));

test("Cloudflare-verified bot dropped", () => dropped(view(), { cf: { verifiedBotCategory: "Search Engine Crawler" } }));
test("signed-in editor (session cookie) dropped", () => dropped(view(), { headers: { cookie: "theme=dark; __Host-plumblog_session=abc" } }));
test("cross-site Sec-Fetch-Site dropped", () => dropped(view(), { headers: { "sec-fetch-site": "cross-site" } }));
test("same-site (not same-origin) Sec-Fetch-Site dropped", () => dropped(view(), { headers: { "sec-fetch-site": "same-site" } }));
test("foreign Origin dropped", () => dropped(view(), { headers: { origin: "https://evil.example" } }));
test("Origin: null with Sec-Fetch-Site: same-origin (a no-referrer page) accepted", async () => {
  await accepted(view(), { headers: { origin: "null" } });
});
for (const site of ["cross-site", "same-site", "none", undefined]) {
  test(`Origin: null with Sec-Fetch-Site ${site ?? "missing"} dropped`, () => dropped(view(), { headers: { origin: "null", "sec-fetch-site": site } }));
}
// A forged hit from curl or a script sends neither header (audit 2026-12-03); a browser too old
// for Sec-Fetch-Site still sends Origin on a POST.
test("no Sec-Fetch-Site and no Origin (not a browser) dropped", () => dropped(view(), { headers: { "sec-fetch-site": undefined, origin: undefined } }));
test("Sec-Fetch-Site: none (typed, not sent by a page) dropped", () => dropped(view(), { headers: { "sec-fetch-site": "none", origin: undefined } }));
test("no Sec-Fetch-Site with this site's Origin (old browser) accepted", async () => {
  await accepted(view(), { headers: { "sec-fetch-site": undefined } });
});
test("Sec-Fetch-Site: same-origin without Origin accepted", async () => {
  await accepted(view(), { headers: { origin: undefined } });
});
// The headers above are what a real browser's beacon sends: a page view in Chrome still counts.
test("a real browser's page view is counted", async () => {
  worker.exec("INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1) ON CONFLICT (id) DO UPDATE SET enabled = 1");
  // A page cached before the switch has no beacon.
  worker.exec("UPDATE site SET content_version = content_version + 1 WHERE id = 1");
  await points();
  // Not webdriver and not a headless UA: the beacon skips both, as it should for real bots.
  const browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true, args: ["--disable-blink-features=AutomationControlled"] }));
  try {
    const page = await (await browser.newContext({ userAgent: DESKTOP })).newPage();
    const res = await page.goto(`${worker.url}/`);
    assert.equal(res.status(), 200);
    assert.ok((await res.text()).includes("/_pb/hit"), "the page carries the beacon");
    let ps = [];
    for (const end = Date.now() + 10_000; ps.length === 0 && Date.now() < end; ) {
      await new Promise((ok) => setTimeout(ok, 100));
      ps = await points();
    }
    assert.equal(ps.length, 1, "one view counted");
    assert.deepEqual(ps[0].blobs.slice(0, 2), ["view", "/"]);
  } finally {
    await browser.close();
  }
});

const BAD = {
  "not JSON": "{k:v}",
  "JSON array": "[]",
  "unknown kind": { k: "x", p: "/" },
  "extra key": view({ x: 1 }),
  "missing path": { k: "v", l: "en" },
  "missing lang": { k: "v", p: "/" },
  "path not starting with /": view({ p: "hello" }),
  "path too long": view({ p: "/" + "a".repeat(512) }),
  "lang too long": view({ l: "x".repeat(17) }),
  "z not 1": view({ z: 0 }),
  "load key on hide": hide({ l: "en" }),
  "d1 equal to d0": hide({ d0: 40, d1: 40 }),
  "d1 below d0": hide({ d0: 50, d1: 40 }),
  "d1 over 100": hide({ d1: 101 }),
  "negative d0": hide({ d0: -1 }),
  "fractional depth": hide({ d1: 50.5 }),
  "engaged over a day": hide({ e: 86400001 }),
  "depth as string": hide({ d1: "60" }),
  "__proto__ key": '{"k":"v","p":"/","l":"en","__proto__":{"x":1}}',
};
for (const [name, body] of Object.entries(BAD)) test(`bad body (${name}) -> 400, nothing written`, () => dropped(body, {}, 400));

test("body over 1024 bytes -> 413 (Content-Length and chunked)", async () => {
  const big = JSON.stringify(view({ r: "x".repeat(1100) }));
  await dropped(big, {}, 413);
  await points();
  // Chunked, and the body never ends: no proxy can turn this into a Content-Length, so a 413
  // can only come from the capped read, which stops as soon as 1024 bytes are passed.
  const { hostname, port } = new URL(worker.url);
  const sock = connect(Number(port), hostname);
  const head = await new Promise((ok, fail) => {
    let got = "";
    const timer = setTimeout(() => fail(new Error(`no answer before the body ended; got ${JSON.stringify(got)}`)), 10_000);
    sock.on("error", fail);
    sock.on("data", (d) => {
      got += d;
      if (got.includes("\r\n")) clearTimeout(timer), ok(got);
    });
    sock.write(`POST /_pb/hit HTTP/1.1\r\nHost: ${hostname}:${port}\r\nUser-Agent: ${DESKTOP}\r\nSec-Fetch-Site: same-origin\r\nTransfer-Encoding: chunked\r\n\r\n`);
    sock.write(`${(1100).toString(16)}\r\n${"x".repeat(1100)}\r\n`);
  });
  sock.destroy();
  assert.match(head, /^HTTP\/1\.1 413 /);
  assert.deepEqual(await points(), []);
});

test("other methods -> 405 with Allow: POST", async () => {
  for (const method of ["GET", "PUT"]) {
    const r = await fetch(`${worker.url}/_pb/hit`, { method, body: method === "PUT" ? "{}" : undefined });
    assert.equal(r.status, 405);
    assert.equal(r.headers.get("allow"), "POST");
  }
  assert.deepEqual(await points(), []);
});

// [case, referrer, search, expected channel, expected ref_host]
const CHANNEL_CASES = [
  ["no referrer", "", "", "direct", ""],
  ["own host", null, "", "direct", ""],
  ["ai", "https://chatgpt.com/", "", "ai", "chatgpt.com"],
  ["ai before search (gemini.google.com)", "https://gemini.google.com/app", "", "ai", "gemini.google.com"],
  ["email (webmail)", "https://mail.google.com/mail/u/0/", "", "email", "mail.google.com"],
  ["feed (reader)", "https://feedly.com/i/latest", "", "feed", "feedly.com"],
  ["social", "https://t.co/abc", "", "social", "t.co"],
  ["social (mastodon instance)", "https://mastodon.social/@x", "", "social", "mastodon.social"],
  ["search", "https://www.bing.com/", "", "search", "bing.com"],
  ["search (brave)", "https://search.brave.com/search?q=x", "", "search", "search.brave.com"],
  ["other site", "https://www.example.org/links", "", "other", "example.org"],
  ["utm_medium=newsletter wins over no referrer", "", "?utm_medium=newsletter", "email", ""],
  ["utm_medium=email wins over a referrer", "https://www.google.com/", "?utm_medium=email", "email", "google.com"],
  ["utm_medium=rss", "", "?utm_medium=rss", "feed", ""],
  ["utm_medium=feed", "", "?utm_medium=feed", "feed", ""],
  ["utm_medium=Email (any case)", "", "?utm_medium=Email", "email", ""],
  ["utm_medium=RSS (any case)", "", "?utm_medium=RSS", "feed", ""],
];
for (const [name, r, s, channel, ref] of CHANNEL_CASES) {
  test(`channel: ${name} -> ${channel}`, async () => {
    const p = await accepted(view({ r: r ?? `${worker.url}/other-post`, s }));
    assert.equal(p.blobs[3], channel);
    assert.equal(p.blobs[4], ref);
  });
}
test("CHANNEL_CASES covers every CHANNELS row", () => {
  for (const [value] of table("CHANNELS")) assert.ok(CHANNEL_CASES.some((c) => c[3] === value), `a case for ${value}`);
});

test("same visitor twice -> new_visitor 0; another path -> new_post_visitor 1", async () => {
  const ip = freshIp();
  assert.deepEqual((await accepted(view(), { ip })).doubles.slice(0, 2), [1, 1]);
  assert.deepEqual((await accepted(view(), { ip })).doubles.slice(0, 2), [0, 0]);
  assert.deepEqual((await accepted(view({ p: "/another-post" }), { ip })).doubles.slice(0, 2), [0, 1]);
  // Hide hits never read or set the flags.
  assert.deepEqual((await accepted(hide({ p: "/third-post" }), { ip })).doubles.slice(0, 2), [0, 0]);
  assert.deepEqual((await accepted(view({ p: "/third-post" }), { ip })).doubles.slice(0, 2), [0, 1]);
});

// Checked against the log in the last test, once wrangler's output has caught up.
const secret = { ip: "203.0.113.77", hash: null };
test("the IP is in no D1 table", async () => {
  const { ip } = secret;
  const p = await accepted(view(), { ip });
  secret.hash = p.indexes[0];
  await accepted(hide(), { ip });
  const tables = worker.query("SELECT name FROM sqlite_master WHERE type = 'table'").map((t) => t.name);
  assert.ok(tables.includes("stats_daily"));
  assert.ok(!tables.includes("stats_salt"), "the salt is in R2, not D1");
  for (const t of tables) {
    const rows = worker.query(`SELECT * FROM "${t}"`);
    const text = JSON.stringify(rows, (_, v) => (v instanceof Uint8Array ? Buffer.from(v).toString("latin1") : typeof v === "bigint" ? String(v) : v));
    assert.ok(!text.includes(ip), `IP found in ${t}`);
  }
});

test("utm_medium is stored lowercased", async () => {
  assert.equal((await accepted(view({ s: "?utm_medium=Newsletter" }))).blobs[6], "newsletter");
});

// What a point keeps (docs/ARCHITECTURE.md, Analytics), enforced by the Worker whatever the beacon sends.
test("path: stored without its query or fragment, on load and hide hits", async () => {
  assert.equal((await accepted(view({ p: "/hello-world?email=reader%40example.com#top" }))).blobs[1], "/hello-world");
  assert.equal((await accepted(hide({ p: "/hello-world?token=abc" }))).blobs[1], "/hello-world");
});

test("utm values: lowercased, at most 64 characters each; every other query param dropped", async () => {
  const s = `?utm_source=News_Letter&utm_medium=EMAIL&utm_campaign=${"Ab".repeat(50)}&utm_term=SecretTerm&utm_content=SecretContent&fbclid=SecretClick&email=reader%40example.com&q=SecretQ`;
  const p = await accepted(view({ s }));
  assert.equal(p.blobs[5], "news_letter");
  assert.equal(p.blobs[6], "email");
  assert.equal(p.blobs[7], "ab".repeat(32));
  // Characters, not bytes: a Vietnamese campaign name is cut at 64 letters.
  assert.equal((await accepted(view({ s: `?utm_source=${encodeURIComponent("\u0110".repeat(70))}` }))).blobs[5], "\u0111".repeat(64));
  const text = JSON.stringify(p).toLowerCase();
  for (const leak of ["secretterm", "secretcontent", "secretclick", "reader@example.com", "secretq"]) assert.ok(!text.includes(leak), leak);
});

test("search term: lowercased, at most 64 characters", async () => {
  const p = await accepted(view({ p: "/search", s: `?q=${encodeURIComponent("Ab".repeat(40))}` }));
  assert.equal(p.blobs[12], "ab".repeat(32));
});

test("never the IP, the full user agent, the full referrer or the page URL", async () => {
  const ip = "192.0.2.201";
  const r = "https://www.example.org/private/path?token=abc123";
  const p = await accepted(view({ r, s: "?utm_source=x&session=abc999" }), { ip, ua: IPHONE });
  assert.equal(p.blobs[4], "example.org");
  const text = JSON.stringify(p);
  for (const leak of [ip, IPHONE, "iPhone OS", "/private/path", "abc123", "abc999", "?", worker.url]) assert.ok(!text.includes(leak), leak);
});

test("feed path answered 404 (a scanner) -> no feed point", async () => {
  await points();
  // A language the site does not list has no feed, under by_lang and while off alike (404); the
  // listed ones redirect (301) to the main feed while off, which the redirect does not count.
  worker.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', 1)
    ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, updated_at = 1`);
  try {
    for (const path of ["/wp/feed.xml", "/xx/rss.xml"]) {
      const r = await fetch(`${worker.url}${path}`, { headers: { "user-agent": "Feedly/1.0 (3 subscribers)" } });
      assert.equal(r.status, 404, path);
      await r.arrayBuffer();
    }
  } finally {
    worker.exec("DELETE FROM settings WHERE key = 'multilang'");
  }
  for (const path of ["/wp/feed.xml", "/xx/rss.xml"]) {
    const r = await fetch(`${worker.url}${path}`, { redirect: "manual", headers: { "user-agent": "Feedly/1.0 (3 subscribers)" } });
    assert.equal(r.status, 404, path);
    await r.arrayBuffer();
  }
  assert.deepEqual(await points(), []);
});

test("feed GET -> one feed point with reader and subscribers, no view", async () => {
  await points();
  const ua = "Feedly/1.0 (+http://www.feedly.com/fetcher.html; 42 subscribers; like FeedFetcher-Google)";
  const r = await fetch(`${worker.url}/feed.xml`, { headers: { "user-agent": ua, "x-test-cf": JSON.stringify({ country: "US" }) } });
  assert.equal(r.status, 200);
  await r.arrayBuffer();
  const ps = await points();
  assert.equal(ps.length, 1);
  assert.deepEqual(ps[0], {
    indexes: ["feed:Feedly"],
    blobs: ["feed", "/feed.xml", "", "", "", "", "", "", "US", "", "", "", "", "Feedly"],
    doubles: [0, 0, 0, 0, 0, 0, 42],
  });
  const o = await fetch(`${worker.url}/feed.json`, { headers: { "user-agent": "NetNewsWire (RSS Reader; https://netnewswire.com/)" } });
  await o.arrayBuffer();
  const [nnw] = await points();
  assert.equal(nnw.indexes[0], "feed:NetNewsWire");
  assert.equal(nnw.doubles[6], 0);
  const page = await fetch(`${worker.url}/`, { headers: { "user-agent": ua } });
  await page.arrayBuffer();
  assert.deepEqual(await points(), [], "a page fetch writes nothing");
});

test("feed subscriber count claimed by the user agent is capped at 1,000,000", async () => {
  await points();
  for (const [n, want] of [["999999999", 1e6], ["99999999999999999999999", 1e6], ["1000000", 1e6], ["7", 7]]) {
    const r = await fetch(`${worker.url}/feed.xml`, { headers: { "user-agent": `Feedly/1.0 (${n} subscribers)` } });
    await r.arrayBuffer();
    const [p] = await points();
    assert.equal(p.doubles[6], want, n);
  }
});

test("stats.mjs import failing: a hit is 204 with no point, a feed is served uncounted; logged once", async () => {
  const fail = { "x-test-stats-import-fail": "1" };
  await dropped(view(), { headers: fail });
  await dropped(view(), { headers: fail });
  const r = await fetch(`${worker.url}/feed.xml`, { headers: { ...fail, "user-agent": "Feedly/1.0 (3 subscribers)" } });
  assert.equal(r.status, 200);
  assert.match(await r.text(), /<rss|<feed/);
  assert.deepEqual(await points(), []);
  await logged(/stats\.import_failed: Error: test: import refused/);
  assert.equal(worker.log().split("stats.import_failed").length - 1, 1, "one line per isolate");
  assert.doesNotMatch(worker.log(), /stats\.hit_failed: Error: test: import refused/);
});

test("no STATS binding -> 204, nothing written, logged once", async () => {
  await dropped(view(), { headers: { "x-test-unbound": "1" } });
  await dropped(view(), { headers: { "x-test-unbound": "1" } });
  await logged(/stats\.unbound/);
  assert.equal(worker.log().split("stats.unbound").length - 1, 1, worker.log());
});

// The daily salt: R2 stats/salt/<UTC day>, 32 bytes, behind the Cache API; no D1 on a hit.
// Clock tests last: they move the Worker's day. Each test takes days of its own, so every one
// starts with no salt cached anywhere.
const DAY = 864e5;
let days = 0;
const clock = async (d) => {
  days = d;
  assert.equal((await fetch(`${worker.url}/__stats/clock?shift=${d * DAY}`)).status, 200);
};
const dayOf = (d) => new Date(Date.now() + d * DAY).toISOString().slice(0, 10);
const saltKey = (d = days) => `stats/salt/${dayOf(d)}`;
/** Salt objects in the local R2 bucket, read from miniflare's own files: [{ key, size }]. */
function saltObjects() {
  const f = r2File(worker.state);
  if (!f) return [];
  const db = new DatabaseSync(f, { readOnly: true });
  try {
    return db.prepare("SELECT key, size FROM _mf_objects WHERE key LIKE 'stats/salt/%' ORDER BY key").all().map((r) => ({ key: r.key, size: Number(r.size) }));
  } finally {
    db.close();
  }
}
/** An R2 object's bytes as hex, through the test wrapper; null when absent. */
async function r2Hex(key) {
  const r = await fetch(`${worker.url}/__stats/r2?key=${encodeURIComponent(key)}`);
  return r.status === 404 ? null : r.text();
}
/** What the Worker's index must be: SHA-256(salt, "\n" IP "\n" UA), first 16 bytes. */
const indexFor = (saltHex, ip, ua = DESKTOP) =>
  createHash("sha256").update(Buffer.concat([Buffer.from(saltHex, "hex"), Buffer.from(`\n${ip}\n${ua}`)])).digest().subarray(0, 16).toString("hex");
/** One accepted hit with its subrequest counts (the wrapper's x-test-calls). */
async function withCalls(body, opts) {
  await points();
  const r = await hit(body, opts);
  assert.equal(r.status, 204);
  const ps = await points();
  assert.equal(ps.length, 1, "one point");
  const calls = JSON.parse(r.headers.get("x-test-calls"));
  return { p: ps[0], calls, total: calls.d1 + calls.r2 + calls.cache + calls.fetch + calls.ae };
}

test("salt: one 32-byte R2 object for the day, used by every hit of the day", async () => {
  const ips = Array.from({ length: 6 }, freshIp);
  const ps = [];
  for (const ip of ips) ps.push((await withCalls(view(), { ip })).p);
  assert.deepEqual(saltObjects(), [{ key: saltKey(), size: 32 }]);
  const salt = await r2Hex(saltKey());
  ips.forEach((ip, i) => assert.equal(ps[i].indexes[0], indexFor(salt, ip), ip));
});

test("a hit makes no D1 query: with D1 failing, the first hit of a day still writes its point", async () => {
  await clock(2);
  const first = await withCalls(view(), { headers: { "x-test-d1-fail": "1" } });
  assert.equal(first.calls.d1, 0);
  assert.ok(first.calls.r2 >= 1, "the day's salt came from R2");
  const next = await withCalls(hide(), { headers: { "x-test-d1-fail": "1" } });
  assert.equal(next.calls.d1, 0);
});

test("conditional create: a salt already in R2 is never replaced, the hit uses it; 9 subrequests", async () => {
  await clock(3);
  // Another isolate or colo made the day's salt first: this isolate's put must fail and read it.
  const theirs = "5a17".repeat(16);
  assert.equal((await fetch(`${worker.url}/__stats/r2?key=${saltKey()}`, { method: "PUT", body: theirs })).status, 200);
  const ip = freshIp();
  // Worst case: an isolate's first hit of the day with the "stats on" answer and the salt in
  // neither its memory nor the Cache API (the clock moved a day, past both), a refused put and
  // a get; a new visitor (visitor flag lookup and put, post flag put).
  const worst = await withCalls(view(), { ip });
  assert.equal(worst.p.indexes[0], indexFor(theirs, ip));
  assert.equal(await r2Hex(saltKey()), theirs, "the put did not overwrite");
  // r2: marker head, refused put, get; cache: the one "on" and salt lookup and its put,
  // visitor flag lookup and put, post flag put.
  assert.deepEqual(worst.calls, { d1: 0, r2: 3, cache: 5, fetch: 0, ae: 1 });
  // Steady state: the isolate holds the answer and the salt. Same visitor, another post: the
  // visitor flag lookup (found), post flag lookup and put.
  const again = await withCalls(view({ p: "/another-post" }), { ip });
  assert.equal(again.p.indexes[0], worst.p.indexes[0]);
  assert.deepEqual(again.calls, { d1: 0, r2: 0, cache: 3, fetch: 0, ae: 1 });
  const depth = await withCalls(hide(), { ip });
  assert.deepEqual(depth.calls, { d1: 0, r2: 0, cache: 0, fetch: 0, ae: 1 });
  const rows = { "load hit, worst": [worst, 9], "load hit, same day": [again, 4], "hide hit": [depth, 1] };
  for (const [name, [c, n]] of Object.entries(rows)) {
    console.log(`stats hit subrequests: ${name}: ${c.total} ${JSON.stringify(c.calls)}`);
    assert.equal(c.total, n, name);
    assert.ok(c.total <= 10, `${name}: ${c.total}`);
  }
});

test("two concurrent first hits of a day agree on one salt", async () => {
  await clock(4);
  const ip = freshIp();
  await points();
  const rs = await Promise.all(Array.from({ length: 8 }, () => hit(view(), { ip })));
  rs.forEach((r) => assert.equal(r.status, 204));
  const ps = await points();
  assert.equal(ps.length, 8);
  assert.equal(new Set(ps.map((p) => p.indexes[0])).size, 1, "one index");
  assert.equal(saltObjects().filter((o) => o.key === saltKey()).length, 1);
  assert.equal(ps[0].indexes[0], indexFor(await r2Hex(saltKey()), ip));
});

test("a new UTC day: a new salt and a different index for the same IP and user agent", async () => {
  await clock(5);
  const ip = freshIp();
  const a = (await withCalls(view(), { ip })).p;
  const saltA = await r2Hex(saltKey());
  await clock(6);
  const b = (await withCalls(view(), { ip })).p;
  const saltB = await r2Hex(saltKey());
  assert.notEqual(saltB, saltA);
  assert.notEqual(b.indexes[0], a.indexes[0]);
  assert.equal(b.indexes[0], indexFor(saltB, ip));
  assert.deepEqual(b.doubles.slice(0, 2), [1, 1], "a new visitor again");
  // The new day's first hit deleted the day before's salt.
  assert.deepEqual(saltObjects().map((o) => o.key).slice(-1), [saltKey(6)]);
  assert.equal(await r2Hex(saltKey(5)), null);
});

test("the day's first hit deletes yesterday's salt, in 9 subrequests", async () => {
  await clock(8);
  await withCalls(view());
  assert.notEqual(await r2Hex(saltKey(8)), null);
  await clock(9);
  const first = await withCalls(view());
  assert.equal(await r2Hex(saltKey(8)), null, "yesterday's salt deleted");
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey(9)), [{ key: saltKey(9), size: 32 }]);
  // r2: marker head, winning put, delete; cache: the one "on" and salt lookup and its put,
  // visitor flag lookup and put, post flag put.
  assert.deepEqual(first.calls, { d1: 0, r2: 3, cache: 5, fetch: 0, ae: 1 });
  assert.equal(first.total, 9);
  assert.ok(first.total <= 10);
  console.log(`stats hit subrequests: load hit, day's first (winner): ${first.total} ${JSON.stringify(first.calls)}`);
});

test("a corrupt salt is replaced once (logged) and the day keeps one good salt", async () => {
  await clock(10);
  assert.equal((await fetch(`${worker.url}/__stats/r2?key=${saltKey()}`, { method: "PUT", body: "0102030405" })).status, 200);
  const ip = freshIp();
  const a = await withCalls(view(), { ip });
  const salt = await r2Hex(saltKey());
  assert.equal(salt.length, 64, "32 bytes now in R2");
  assert.equal(a.p.indexes[0], indexFor(salt, ip));
  await logged(/stats\.hit_failed: stats\/salt\/\d{4}-\d\d-\d\d: 5 bytes, replaced/);
  const b = await withCalls(view({ p: "/another-post" }), { ip });
  assert.equal(b.p.indexes[0], a.p.indexes[0]);
  assert.equal(await r2Hex(saltKey()), salt);
});

test("a corrupt salt raced by two hits: the ETag put's loser reads the winner's salt; 9 and 10 subrequests", async () => {
  await clock(14);
  assert.equal((await fetch(`${worker.url}/__stats/r2?key=${saltKey()}`, { method: "PUT", body: "0102" })).status, 200);
  const [ipA, ipB] = [freshIp(), freshIp()];
  await points();
  // A reads the corrupt object, then waits at its ETag put; B replaces it meanwhile.
  const a = hit(view(), { ip: ipA, headers: { "x-test-race": "hold" } });
  const b = await hit(view(), { ip: ipB, headers: { "x-test-race": "release" } });
  const ra = await a;
  assert.equal(b.status, 204);
  assert.equal(ra.status, 204);
  const salt = await r2Hex(saltKey());
  assert.equal(salt.length, 64, "32 bytes in R2");
  const ps = await points();
  assert.deepEqual(ps.map((p) => p.indexes[0]).sort(), [indexFor(salt, ipA), indexFor(salt, ipB)].sort(), "both hits used the winner's salt");
  const cb = JSON.parse(b.headers.get("x-test-calls"));
  const ca = JSON.parse(ra.headers.get("x-test-calls"));
  // Winner (sent once the loser waits, so the isolate already knows stats is on): refused
  // create, get, ETag put; cache: salt lookup (a miss: the loser has not cached) and put,
  // visitor flag lookup and put, post flag put.
  assert.deepEqual(cb, { d1: 0, r2: 3, cache: 5, fetch: 0, ae: 1 });
  // Loser, the day's first hit: marker head, refused create, get, refused ETag put, get again;
  // cache: the one "on" and salt lookup, no put (the winner's entry), the visitor flags' three.
  // The most any hit makes.
  assert.deepEqual(ca, { d1: 0, r2: 5, cache: 4, fetch: 0, ae: 1 });
  const total = (c) => c.d1 + c.r2 + c.cache + c.fetch + c.ae;
  assert.deepEqual([total(cb), total(ca)], [9, 10]);
  assert.ok(total(ca) <= 10);
  console.log(`stats hit subrequests: corrupt salt, ETag put won: 9 ${JSON.stringify(cb)}; lost: 10 ${JSON.stringify(ca)}`);
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [{ key: saltKey(), size: 32 }]);
});

test("a hit whose UTC day ends before it creates the salt: 204, logged, no point, no salt for the old day", async () => {
  await clock(12);
  await points();
  const r = await hit(view(), { headers: { "x-test-shift-after-cache": String(DAY) } });
  days = 13;
  assert.equal(r.status, 204);
  assert.deepEqual(await points(), []);
  assert.equal(await r2Hex(saltKey(12)), null, "day 12's salt not re-created");
  await logged(new RegExp(`stats\\.hit_late: ${dayOf(12)} is over`));
  await clock(13);
  const ip = freshIp();
  const ok = await withCalls(view(), { ip });
  assert.equal(ok.p.indexes[0], indexFor(await r2Hex(saltKey(13)), ip));
});

test("R2 failing: 204, stats.hit_failed logged, no point; the day's next hit makes a good salt", async () => {
  await clock(7);
  // Every salt call fails; the marker head still answers, else the hit stops there as "off"
  // (that case: "R2 head failing" below).
  await dropped(view(), { headers: { "x-test-r2-fail": "put,get,delete" } });
  await logged(/stats\.hit_failed: Error: test: r2 unavailable/);
  assert.equal(await r2Hex(saltKey()), null);
  const ip = freshIp();
  const ok = await withCalls(view(), { ip });
  assert.equal(ok.p.indexes[0], indexFor(await r2Hex(saltKey()), ip));
});

// The stats switch (the R2 marker plugins/on/stats): read before any salt work or write, and
// kept 60 s by the isolate and the Cache API. Each test takes a day of its own, so it starts
// with neither holding an answer.
test("stats off: a hit is 204 with no point and no salt object; a feed fetch writes no point", async () => {
  await statsSwitch(false);
  await clock(20);
  await points();
  const r = await hit(view());
  assert.equal(r.status, 204);
  // The one "on" and salt lookup (nothing for the day yet), the marker head, the entry put;
  // nothing else.
  assert.deepEqual(JSON.parse(r.headers.get("x-test-calls")), { d1: 0, r2: 1, cache: 2, fetch: 0, ae: 0 });
  const f = await fetch(`${worker.url}/feed.xml`, { headers: { "user-agent": "Feedly/1.0 (3 subscribers)" } });
  assert.equal(f.status, 200);
  await f.arrayBuffer();
  assert.deepEqual(await points(), []);
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [], "no salt for the day");
  // Forged hits while off cost nothing more: the isolate holds the answer.
  const again = await hit(view());
  assert.deepEqual(JSON.parse(again.headers.get("x-test-calls")), { d1: 0, r2: 0, cache: 0, fetch: 0, ae: 0 });
});

test("switched on, then off: each is honoured within the 60 s staleness window", async () => {
  await clock(21);
  const at = (ms) => fetch(`${worker.url}/__stats/clock?shift=${21 * DAY + ms}`).then((r) => assert.equal(r.status, 200));
  const counted = async () => {
    await points();
    assert.equal((await hit(view())).status, 204);
    return (await points()).length;
  };
  assert.equal(await counted(), 0, "off");
  await statsSwitch(true);
  await at(59_000);
  assert.equal(await counted(), 0, "on for under a minute: the stale off may still hold");
  await at(61_000);
  assert.equal(await counted(), 1, "on, past the window");
  await statsSwitch(false);
  await at(120_000);
  assert.equal(await counted(), 1, "off for under a minute: the stale on may still hold");
  await at(122_000);
  assert.equal(await counted(), 0, "off, past the window");
  await statsSwitch(true);
  await at(183_000);
  assert.equal(await counted(), 1, "on again");
});

test("R2 head failing: counted as off, nothing written, logged once per isolate", async () => {
  await clock(22);
  const fail = { "x-test-r2-fail": "head" };
  await dropped(view(), { headers: fail });
  await dropped(view(), { headers: fail });
  await logged(/stats\.on_check_failed: Error: test: r2 unavailable/);
  assert.equal(worker.log().split("stats.on_check_failed").length - 1, 1, "one line per isolate");
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [], "no salt work");
  // A failure is not cached: the next hit asks R2 again and counts.
  await withCalls(view());
});

/** A feed GET's subrequests by kind, counted over the render and the stats work together. */
async function feedCalls(headers = {}) {
  const f = await fetch(`${worker.url}/feed.xml`, { headers: { "user-agent": "Feedly/1.0 (3 subscribers)", "x-test-count": "1", ...headers } });
  assert.equal(f.status, 200);
  await f.arrayBuffer();
  return JSON.parse(f.headers.get("x-test-calls"));
}
const minus = (a, b) => Object.fromEntries(Object.keys(a).map((k) => [k, a[k] - b[k]]));

test("feed GET with stats on and no salt for the day: counted, and no salt is created", async () => {
  await clock(23);
  await points();
  // The render's own calls: the same feed with no STATS binding does no stats work at all.
  const base = await feedCalls({ "x-test-unbound": "1" });
  assert.equal((await points()).length, 0);
  // Stats work only: the "on" and salt lookup (nothing for the day yet), the marker head, the
  // entry put (no salt body), the point. No salt put, no D1.
  assert.deepEqual(minus(await feedCalls(), base), { d1: 0, r2: 1, cache: 2, fetch: 0, ae: 1 });
  assert.equal((await points()).length, 1);
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [], "no salt for the day");
  // The answer is held by the isolate now: the next feed adds only its point.
  assert.deepEqual(minus(await feedCalls(), base), { d1: 0, r2: 0, cache: 0, fetch: 0, ae: 1 });
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [], "still no salt");
});

test("flag refresh while the salt is cached: the next hit re-reads the marker, never the salt", async () => {
  await clock(25);
  const at = (ms) => fetch(`${worker.url}/__stats/clock?shift=${25 * DAY + ms}`).then((r) => assert.equal(r.status, 200));
  await withCalls(view());
  const salt = await r2Hex(saltKey());
  assert.equal(salt?.length, 64, "the day has its salt");
  await at(30_000);
  // Flag still fresh: the isolate answers, so only the visitor and post flags touch the cache.
  assert.deepEqual((await withCalls(view())).calls, { d1: 0, r2: 0, cache: 3, fetch: 0, ae: 1 });
  await at(61_000);
  // Flag expired (60 s), salt entry alive: the entry lookup and its put, the marker head, then
  // the flag lookups and puts as above. No salt read, put or delete.
  assert.deepEqual((await withCalls(view())).calls, { d1: 0, r2: 1, cache: 5, fetch: 0, ae: 1 });
  assert.equal(await r2Hex(saltKey()), salt, "the salt is unchanged");
  assert.deepEqual(saltObjects().filter((o) => o.key === saltKey()), [{ key: saltKey(), size: 32 }]);
});

test("a feed is answered before its stats work: the reader never waits for it", async () => {
  await clock(26);
  await points();
  const base = await feedCalls({ "x-test-unbound": "1" });
  const f = await fetch(`${worker.url}/feed.xml`, { headers: { "user-agent": "Feedly/1.0 (3 subscribers)", "x-test-count": "1" } });
  assert.equal(f.status, 200);
  await f.arrayBuffer();
  const total = JSON.parse(f.headers.get("x-test-calls"));
  const atAnswer = JSON.parse(f.headers.get("x-test-calls-at-answer"));
  // The marker head, the entry put and the point come after the answer. The cache lookup may
  // start in the same tick as the answer (it is counted when called, not when done).
  const late = minus(total, atAnswer);
  assert.deepEqual({ ...late, cache: late.cache >= 1 }, { d1: 0, r2: 1, cache: true, fetch: 0, ae: 1 });
  assert.equal(total.cache - base.cache, 2, "the lookup and the put, once each");
  assert.equal((await points()).length, 1);
  // Back to the day the next tests expect (the switch tests' salt, cached).
  await clock(25);
});

test("neither the IP nor the visitor hash was ever logged", () => {
  assert.ok(secret.hash, "the IP test ran");
  assert.ok(!worker.log().includes(secret.ip), "IP in the log");
  assert.ok(!worker.log().includes(secret.hash), "hash in the log");
});

// Last: replaces the Worker. A new isolate on the same state reads the day's salt from the
// colo's Cache API, not R2.
test("a new isolate reads the day's salt from the Cache API, not R2", async () => {
  const ip = freshIp();
  const before = (await withCalls(view(), { ip })).p;
  const { state, url } = worker;
  await worker.stop({ keepState: true });
  // Same port: the Cache API key carries the origin.
  worker = await startWorker({ main, state, port: Number(new URL(url).port) });
  // 30 s back on the same day, so the "on" answer cached before the restart is still fresh
  // however long the restart took (up to 90 s).
  assert.equal((await fetch(`${worker.url}/__stats/clock?shift=${days * DAY - 30_000}`)).status, 200);
  const c = await withCalls(view({ p: "/another-post" }), { ip });
  assert.equal(c.calls.r2, 0, JSON.stringify(c.calls));
  // The one "on" and salt lookup (found: cached, "on" included, by the switch tests' last
  // hit), visitor flag lookup (found), post flag lookup and put.
  assert.deepEqual(c.calls, { d1: 0, r2: 0, cache: 4, fetch: 0, ae: 1 });
  assert.equal(c.p.indexes[0], before.indexes[0]);
});
