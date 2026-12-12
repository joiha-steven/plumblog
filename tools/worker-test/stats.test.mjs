// Analytics collection (docs/ARCHITECTURE.md, Analytics): POST /_pb/hit and feed points, answered by
// crates/worker/js/entry.mjs. Local Analytics Engine writes are a no-op that cannot be read back, so
// the Worker runs a test-only wrapper module (written below, never shipped) that hands the build's
// entry a recording STATS binding which also enforces Analytics Engine's limits, sets `request.cf`
// from a test header, and can shift the clock for the day-change tests.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { startWorker } from "./harness.mjs";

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
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    if (u.pathname === "/__stats/points") return Response.json({ points: points.splice(0), bad: bad.splice(0) });
    if (u.pathname === "/__stats/clock") return (shift = Number(u.searchParams.get("shift"))), new Response("ok");
    const env = { ...this.env, STATS: req.headers.has("x-test-unbound") ? undefined : STATS };
    const cf = JSON.parse(req.headers.get("x-test-cf") ?? "{}");
    return new Entry(this.ctx, env).fetch(new Request(req, { cf }));
  }
  scheduled(e) {
    return new Entry(this.ctx, this.env).scheduled(e);
  }
}
`;

let worker;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-stats-"));
  const main = join(dir, "stats-wrapper.mjs");
  writeFileSync(main, WRAPPER);
  worker = await startWorker({ main });
});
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
];

// The shipped tables, read from the source (entry.mjs imports cloudflare:workers, so Node cannot
// import it), to prove every row has its own case.
const SRC = readFileSync(join(ROOT, "crates/worker/js/entry.mjs"), "utf8");
const table = (name) => new Function(`return [${new RegExp(`export const ${name} = \\[([\\s\\S]*?)\\];`).exec(SRC)[1]}]`)();
const BOTS = table("BOTS");
test("BOT_UAS: each sample names its bot and every BOTS row is used", () => {
  for (const [name, ua] of BOT_UAS) if (name !== "generic crawler") assert.ok(ua.includes(name), name);
  BOTS.forEach((r) => assert.ok(BOT_UAS.some(([, ua]) => r.test(ua)), `no sample for ${r}`));
});
for (const [name, ua] of BOT_UAS) test(`bot dropped: ${name}`, () => dropped(view(), { ua }));

test("Cloudflare-verified bot dropped", () => dropped(view(), { cf: { verifiedBotCategory: "Search Engine Crawler" } }));
test("signed-in editor (session cookie) dropped", () => dropped(view(), { headers: { cookie: "theme=dark; __Host-plumblog_session=abc" } }));
test("cross-site Sec-Fetch-Site dropped", () => dropped(view(), { headers: { "sec-fetch-site": "cross-site" } }));
test("same-site (not same-origin) Sec-Fetch-Site dropped", () => dropped(view(), { headers: { "sec-fetch-site": "same-site" } }));
test("foreign Origin dropped", () => dropped(view(), { headers: { origin: "https://evil.example" } }));
test("no Sec-Fetch-Site and no Origin (old browser) accepted", async () => {
  await accepted(view(), { headers: { "sec-fetch-site": undefined, origin: undefined } });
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
  assert.ok(tables.includes("stats_salt") && tables.includes("stats_daily"));
  for (const t of tables) {
    const rows = worker.query(`SELECT * FROM "${t}"`);
    const text = JSON.stringify(rows, (_, v) => (v instanceof Uint8Array ? Buffer.from(v).toString("latin1") : typeof v === "bigint" ? String(v) : v));
    assert.ok(!text.includes(ip), `IP found in ${t}`);
  }
});

test("utm_medium is stored lowercased", async () => {
  assert.equal((await accepted(view({ s: "?utm_medium=Newsletter" }))).blobs[6], "newsletter");
});

test("feed path answered 404 (a scanner) -> no feed point", async () => {
  await points();
  for (const path of ["/wp/feed.xml", "/xx/rss.xml"]) {
    const r = await fetch(`${worker.url}${path}`, { headers: { "user-agent": "Feedly/1.0 (3 subscribers)" } });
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

test("no STATS binding -> 204, nothing written, logged once", async () => {
  await dropped(view(), { headers: { "x-test-unbound": "1" } });
  await dropped(view(), { headers: { "x-test-unbound": "1" } });
  await logged(/stats\.unbound/);
  assert.equal(worker.log().split("stats.unbound").length - 1, 1, worker.log());
});

// Clock tests last: they move the Worker's day.
const salts = () => worker.query("SELECT day, hex(salt) AS salt FROM stats_salt");
const today = (shiftDays = 0) => new Date(Date.now() + shiftDays * 864e5).toISOString().slice(0, 10);
const clock = async (days) => assert.equal((await fetch(`${worker.url}/__stats/clock?shift=${days * 864e5}`)).status, 200);

test("salt: one row, today's; the next day replaces it; a late request never brings a day back", async () => {
  const ip = freshIp();
  const a = await accepted(view(), { ip });
  const s0 = salts();
  assert.equal(s0.length, 1);
  assert.equal(s0[0].day, today());
  assert.match(s0[0].salt, /^[0-9A-F]{64}$/);

  await clock(1);
  const b = await accepted(view(), { ip });
  const s1 = salts();
  assert.equal(s1.length, 1, "yesterday's salt deleted");
  assert.equal(s1[0].day, today(1));
  assert.notEqual(s1[0].salt, s0[0].salt);
  assert.notEqual(b.indexes[0], a.indexes[0], "a new day, a new hash for the same visitor");
  assert.deepEqual(b.doubles.slice(0, 2), [1, 1]);

  // A request whose clock still says yesterday: dropped, logged, no second salt.
  await clock(0);
  await dropped(view(), { ip });
  assert.deepEqual(salts(), s1);
  await logged(/stats\.hit_failed: Error: no salt for \d{4}-\d\d-\d\d: a later day is stored/);
  await clock(1);
});

test("neither the IP nor the visitor hash was ever logged", () => {
  assert.ok(secret.hash, "the IP test ran");
  assert.ok(!worker.log().includes(secret.ip), "IP in the log");
  assert.ok(!worker.log().includes(secret.hash), "hash in the log");
});
