// Worker entry: answers /healthz and page and search cache hits itself and loads the wasm Worker
// (./index.js) only for everything else. workers-rs's index.js instantiates the whole wasm at
// import time, which costs a fresh isolate 8-40 ms CPU (Free plan limit: 10 ms). Any doubt
// or failure here hands the request to wasm, which does its own lookup, rendering and logging.
// After a Cache API miss (it is per data centre) it reads the page wasm stored in R2. The key
// formats and the theme tag rule duplicate crates/worker pages/cache.rs and theme_runtime.rs;
// tools/worker-test/entry.test.mjs and r2pages.test.mjs pin them to the Rust side. Cron runs
// load wasm only when a job has work (`due`, pinned by crongate.test.mjs). Anonymous searches
// are kept under the page key plus `?q=<norm(q)>`, stored by this file after a wasm miss
// (search-cache.test.mjs). Analytics hits (POST /_pb/hit) and feed fetches are counted here too
// (stats.test.mjs).
// scripts/worker-entry ships this file with whole-line comments stripped.
import { WorkerEntrypoint } from "cloudflare:workers";

// A failed import is not retried: ES modules cache a failed evaluation, so a retry would get
// the same error. Non-fast-path requests of this isolate fail (the runtime logs why) until
// Cloudflare replaces the isolate; /healthz and cache hits keep working meanwhile.
let app;
// Test builds only (PLUMBLOG_CONTRACT_TESTS): responses say whether index.js has been evaluated
// in this isolate, so entry.test.mjs can prove the fast paths never load wasm. The test build's
// index.js sets the flag itself (`scripts/worker-entry --mark-loaded`), so any way of loading it,
// a static import included, shows.
const load = () => (app ??= import("./index.js"));
const withLoadedMark = (res, env) => {
  if (globalThis.__plumblogWasmLoaded !== true || !env.PLUMBLOG_CONTRACT_TESTS) return res;
  const out = new Response(res.body, res);
  out.headers.set("x-plumblog-wasm", "loaded");
  return out;
};
const wasm = async () => (await load()).default;

// Security headers on every answer, set here so cache and R2 hits carry them as wasm answers
// do. Only where the answer has none: the admin keeps its own CSP and Referrer-Policy. The CSP
// added is frame-ancestors only, since a theme may ship any script. HSTS only over https
// (wrangler dev is http) and without includeSubDomains, which would bind the owner's other
// hosts. (docs/ARCHITECTURE.md, Reader site.)
const SECURITY = [
  ["x-content-type-options", "nosniff"],
  ["x-frame-options", "DENY"],
  ["referrer-policy", "strict-origin-when-cross-origin"],
];
const HSTS = "max-age=31536000";
function secure(res, url) {
  const csp = res.headers.get("content-security-policy");
  // An answer whose CSP names its own frame-ancestors (the admin's draft preview, framed by
  // the editor: 'self') decides framing; X-Frame-Options DENY would override it.
  const framed = csp !== null && /(^|;)\s*frame-ancestors\s/i.test(csp);
  const add = SECURITY.filter(([k]) => !res.headers.has(k) && !(framed && k === "x-frame-options"));
  if (csp === null) add.push(["content-security-policy", "frame-ancestors 'none'"]);
  if (url.protocol === "https:" && !res.headers.has("strict-transport-security")) add.push(["strict-transport-security", HSTS]);
  if (add.length === 0) return res;
  // Cache API answers have immutable headers; a copy shares the body stream.
  const out = new Response(res.body, res);
  for (const [k, v] of add) out.headers.set(k, v);
  return out;
}

const MARK = "x-plumblog-entry";

// What lib.rs routes to pages::serve (media::serve owns /media/) besides search (/search and
// /<lang>/search), which `searchQ` takes.
// First segments the router owns (pages::routes::RESERVED): never a language, so /tag/search is a page. (`/series` and `/author` alone may still be posts: see routes.rs.)
const OWNED = new Set(["page", "tag", "series", "author", "archive", "search", "theme", "plugin", "media", "admin", "api", "healthz"]);
/** Whether `p` is /<lang>/<rest> (`rest` a regex source; the language as the router reads it). */
const inLang = (p, rest) => {
  const m = new RegExp(`^/([a-z]{2,3}(?:-[a-z0-9]{2,8})*)/(?:${rest})$`).exec(p);
  return m !== null && !OWNED.has(m[1]);
};
const isLangSearch = (p) => inLang(p, "search");
const isReaderPath = (p) =>
  !(p.startsWith("/api/") || p === "/mcp" || p.startsWith("/media/") || p === "/admin" || p.startsWith("/admin/") || p === "/healthz" || p === "/search" || isLangSearch(p));

// Rust's pages::search::clean, so a key's variants render the same page: Rust's whitespace
// (White_Space: U+0085 yes, U+FEFF no, unlike \s) as one space, trimmed, 100 code points; case
// kept, as the page echoes it.
const norm = (q) => [...q.replace(/(?:[^\S\ufeff]|\x85)+/g, " ").replace(/^ | $/g, "")].slice(0, 100).join("").replace(/ $/, "");
// The query of a search the cache may answer, else undefined: anonymous only, and
// /<lang>/search only with `q` (without it a post stored as `search` may be served there).
const searchQ = (req, url) => {
  const p = url.pathname;
  const q = url.searchParams.get("q");
  if (req.headers.has("cookie") || req.headers.has("authorization") || !(p === "/search" || (q !== null && isLangSearch(p)))) return;
  return norm(q ?? "");
};

/** "" (embedded theme), "-t<16 hex>" (pushed theme with its tag binding), or null (ask wasm). */
function themeTag(env) {
  const name = env.PLUMBLOG_THEME;
  if (name === undefined || name === null) return "";
  if (typeof name !== "string") return null;
  if (name.trim() === "") return "";
  const tag = env.PLUMBLOG_THEME_TAG;
  return typeof tag === "string" && /^[0-9a-f]{16}$/.test(tag) ? `-t${tag}` : null;
}

function healthz(env) {
  // Same content-type as workers-rs's Response::ok; the JS default would differ in spelling.
  const headers = new Headers({ "content-type": "text/plain; charset=utf-8" });
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id === "string") headers.set("x-plumblog-version", id);
  headers.set(MARK, "js");
  return new Response("ok", { headers });
}

const put = (ctx, key, res) => ctx.waitUntil(caches.default.put(key, res.clone()).catch((e) => console.warn(`entry: cache store failed: ${e}`)));

const notModified = (etag) => new Response(null, { status: 304, headers: { etag, [MARK]: "js" } });

/**
 * The cached or R2-stored page (a 304 when its ETag matches), or null to let wasm handle it.
 * For a search (`q` set) a miss is `[key, tag]`, for fetch to store wasm's answer under.
 */
async function cached(req, url, env, ctx, q) {
  const tag = themeTag(env);
  if (tag === null) return null;
  const row = await env.DB.prepare("SELECT content_version FROM site WHERE id = 1").first();
  const version = row?.content_version;
  if (!Number.isSafeInteger(version) || version < 0) throw new Error(`content_version is ${JSON.stringify(version)}`);
  const id = env.CF_VERSION_METADATA?.id;
  const page = `/v${version}${tag}${url.pathname}`;
  const cacheKey = `${url.origin}/__page${typeof id === "string" ? `/${id}` : ""}${page}${q === undefined ? "" : `?q=${encodeURIComponent(q)}`}`;
  const hit = await caches.default.match(cacheKey);
  // A cached redirect has no query in its Location: a request with one goes to wasm, which keeps it.
  if (hit && hit.status >= 300 && hit.status < 400 && url.search !== "") return null;
  if (!hit) return q !== undefined ? [cacheKey, tag] : typeof id === "string" ? stored(req, env, ctx, `pages/${id}${page}`, cacheKey) : null;
  const etag = hit.headers.get("etag");
  if (etag !== null && req.headers.get("if-none-match") === etag) return notModified(etag);
  const headers = new Headers();
  for (const [k, v] of hit.headers) if (k !== "x-plumblog-cache" && k !== "server-timing") headers.set(k, v);
  headers.set("x-plumblog-cache", "hit");
  headers.set(MARK, "js");
  return new Response(hit.body, { status: hit.status, headers });
}

/**
 * The page from R2 (Rust's pages::cache::store_key), kept in this colo's cache too; null if absent.
 * A revalidation costs one head, not a get. Keys over R2's 1,024 bytes (Rust never stores them)
 * are not looked up: R2 would throw, and any long random path would log a warning.
 */
async function stored(req, env, ctx, key, cacheKey) {
  if (req.method !== "GET" || new TextEncoder().encode(key).length > 1024) return null;
  const inm = req.headers.get("if-none-match");
  if (inm !== null) {
    const etag = (await env.MEDIA.head(key))?.customMetadata?.etag;
    if (etag === undefined) return null;
    if (inm === etag) return notModified(etag);
  }
  const obj = await env.MEDIA.get(key);
  if (!obj) return null;
  const m = obj.customMetadata ?? {};
  const res = new Response(obj.body, { headers: { "content-type": obj.httpMetadata?.contentType ?? "" } });
  for (const k of ["etag", "cache-control", "x-plumblog-theme"]) if (m[k] !== undefined) res.headers.set(k, m[k]);
  put(ctx, cacheKey, res);
  res.headers.set("x-plumblog-cache", "store");
  res.headers.set(MARK, "js");
  return res;
}

/**
 * Why the cron run at `t` must load wasm ([] when nothing is due), mirroring crates/worker:
 * the daily slot (jobs::is_daily; NaN counts as daily), publish_due's and claim_deliveries'
 * due rows (both read the clock, not `t`), and pages::prerender's done marker, which it writes
 * only once pre-render and cleanup both finished. When unsure it names a reason. `c.n` counts
 * its D1 and R2 calls, reserved in the wasm's budget as webhooks::GATE_SUBREQUESTS.
 */
async function due(t, env, c) {
  const m = Math.floor((t % 864e5) / 6e4);
  if (!(m < 190 || m >= 200)) return ["daily"];
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id !== "string") throw new Error("no version id");
  c.n++;
  const r = await env.DB.prepare(
    "SELECT content_version v, EXISTS (SELECT 1 FROM posts WHERE status = 'scheduled' AND published_at <= ?1) p, " +
      "EXISTS (SELECT 1 FROM webhook_deliveries WHERE next_at_ms <= ?1) d FROM site WHERE id = 1",
  ).bind(Date.now()).first();
  if (!Number.isSafeInteger(r?.v) || r.v < 0) throw new Error(`content_version is ${JSON.stringify(r?.v)}`);
  const why = [r.p && "posts", r.d && "deliveries"].filter(Boolean);
  const tag = themeTag(env);
  if (tag === null) why.push("theme");
  if (why.length) return why;
  // pages::cache::bucket_name: test builds may name another bucket.
  const bucket = env[(env.PLUMBLOG_CONTRACT_TESTS && env.PLUMBLOG_TEST_PAGE_BUCKET) || "MEDIA"];
  c.n++;
  return (await bucket.head(`pages/${id}/.done-v${r.v}${tag}`)) ? [] : ["pages"];
}

// --- Analytics collection (docs/ARCHITECTURE.md, Analytics) ---
// Here, not in wasm: two hits per view must not pay a wasm start. One Analytics Engine point
// per accepted hit or feed fetch; the stats reader's fixed SQL names these positions, so never
// reorder them:
//   index1   visitor hash (feed points: "feed:" + reader)
//   blob1 kind (view|depth|feed)  2 path  3 lang  4 channel  5 ref_host  6 utm_source
//   7 utm_medium  8 utm_campaign  9 country  10 device  11 os  12 browser  13 search_q  14 feed_reader
//   double1 new_visitor  2 new_post_visitor  3 depth_prev  4 depth_new  5 engaged_ms
//   6 search_zero  7 feed_subscribers
const once = new Set();
const warnOnce = (m, e = "") => once.has(m) || (once.add(m), console.warn(m + e));
/** The value of the first row of `rows` ([value, regex]) whose regex matches `s`, else `d`. */
const pick = (s, rows, d) => (rows.find(([, r]) => r.test(s)) ?? [d])[0];
// Bot and tool user agents: their hits are dropped. The generic row already covers Googlebot,
// bingbot, Applebot, YandexBot, Baiduspider, DuckDuckBot, GPTBot, OAI-SearchBot, ClaudeBot,
// PerplexityBot, CCBot, Bytespider, Amazonbot, Twitterbot, Slackbot, Discordbot, LinkedInBot,
// TelegramBot, HeadlessChrome and UptimeRobot; stats.test.mjs has a sample UA for every name.
export const BOTS = [
  /ChatGPT-User|Claude-User|anthropic-ai|facebookexternalhit|WhatsApp|Lighthouse|PageSpeed|PTST|Pingdom|StatusCake/,
  /bot|crawl|spider|slurp|monitor|headless/i,
];
// Referrer host (no "www.") to channel, first match wins: AI and webmail come before the
// search engine of the same company (gemini.google.com, mail.google.com). A test per row.
export const CHANNELS = [
  ["ai", /^(chatgpt\.com|chat\.openai\.com|perplexity\.ai|gemini\.google\.com|copilot\.microsoft\.com|claude\.ai|poe\.com|you\.com)$/],
  ["email", /(^|\.)(mail\.google|outlook|mail\.yahoo)\./],
  ["feed", /(^|\.)(feedly|inoreader|newsblur|theoldreader)\./],
  ["social", /^(t\.co|x\.com)$|(^|\.)(facebook|instagram|twitter|linkedin|reddit|news\.ycombinator|threads|bsky|youtube|pinterest|zalo)\.|mastodon|fosstodon/],
  ["search", /(^|\.)(google|bing|duckduckgo|yahoo|yandex|baidu|ecosia|qwant|startpage)\.|^search\.brave\.com$/],
];
// Order matters: iOS and Android UAs also say "Mac OS X" and "Linux", Edge says "Chrome",
// Chrome says "Safari".
const OS = [["ios", /iPhone|iPad|iPod/], ["android", /Android/], ["windows", /Windows/], ["chromeos", /CrOS/], ["macos", /Mac OS X|Macintosh/], ["linux", /Linux/]];
const BROWSERS = [["edge", /Edg/], ["samsung", /SamsungBrowser/], ["firefox", /Firefox|FxiOS/], ["chrome", /Chrome|CriOS/], ["safari", /Safari/]];
const DEVICES = [["tablet", /iPad|Tablet|Android(?!.*Mobi)/], ["phone", /Mobi|iPhone|Android/]];
const FEED_READERS = ["Feedly", "Inoreader", "NewsBlur", "NetNewsWire", "The Old Reader", "Feedbin", "Miniflux", "FreshRSS", "Reeder"];
const FEEDS = "(?:feed|rss)\\.xml|feed\\.json";
const isFeed = (p) => new RegExp(`^/(?:${FEEDS})$`).test(p) || inLang(p, FEEDS);
/** An answer with no body: 204 unless `status` says otherwise. */
const bare = (status = 204) => new Response(null, { status });
/** Writes one point unless stats is not set up (no STATS binding: logged once). */
const point = (env, index, blobs, doubles) =>
  env.STATS ? env.STATS.writeDataPoint({ indexes: [index], blobs, doubles }) : warnOnce("stats.unbound");
/** A feed fetch: counted per reader, aggregators included (they are bots), never a visitor. */
function feed(req, url, env) {
  const ua = req.headers.get("user-agent") ?? "";
  const flat = (s) => s.toLowerCase().replace(/ /g, "");
  const reader = FEED_READERS.find((n) => flat(ua).includes(flat(n))) ?? "other";
  try {
    point(env, `feed:${reader}`, ["feed", url.pathname, "", "", "", "", "", "", req.cf?.country ?? "", "", "", "", "", reader],
      [0, 0, 0, 0, 0, 0, Number(/(\d+) (?:subscribers|readers)/i.exec(ua)?.[1] ?? 0)]);
  } catch (e) {
    console.error(`stats.feed_failed: ${e}`);
  }
}

const str = (n) => (v) => typeof v === "string" && v.length <= n;
const int = (hi) => (v) => Number.isInteger(v) && v >= 0 && v <= hi;
// Hit body shapes besides `k`, which chose the shape; r, s and z are the only optional keys.
const LOAD = { p: (v) => str(512)(v) && v[0] === "/", l: str(16), r: str(512), s: str(512), z: (v) => v === 1 };
const HIDE = { p: LOAD.p, d0: int(100), d1: int(100), e: int(864e5) };
const valid = (b) => {
  const sh = b?.k === "v" ? LOAD : b?.k === "h" ? HIDE : null;
  return sh !== null && Object.keys(b).every((k) => k === "k" || (Object.hasOwn(sh, k) && sh[k](b[k]))) &&
    Object.keys(sh).every((k) => k in b || "rsz".includes(k)) && !(b.d1 <= b.d0);
};

// The day's salt: 32 random bytes in R2 at stats/salt/<UTC day>, so no hit touches D1. Read
// from this isolate's copy, else the colo's Cache API (until the next UTC midnight), else R2,
// where a put that succeeds only while the key is absent creates it: two first hits of a day
// (any isolate, any colo) agree, as the loser reads the winner's. 4 subrequests on an isolate's
// first hit of the day (2 more to replace a corrupt salt, once); none after.
let salt;
async function daySalt(env, host, day, ttl) {
  if (salt?.[0] === day) return salt[1];
  const ck = `https://${host}/__pb_salt/${day}`;
  let s;
  try {
    const r = await caches.default.match(ck);
    if (r) s = new Uint8Array(await r.arrayBuffer());
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
  if (s?.length !== 32) {
    const R = env.MEDIA;
    const key = `stats/salt/${day}`;
    const mine = crypto.getRandomValues(new Uint8Array(32));
    const read = async () => {
      const o = await R.get(key);
      return [o, new Uint8Array(o ? await o.arrayBuffer() : 0)];
    };
    if (await R.put(key, mine, { onlyIf: new Headers({ "if-none-match": "*" }) })) {
      s = mine;
      // The day's one winner deletes yesterday's salt, so its life never waits on the nightly
      // run. A failure loses no view: logged, and that run deletes it.
      const old = `stats/salt/${new Date(Date.parse(day) - 864e5).toISOString().slice(0, 10)}`;
      await R.delete(old).catch((e) => console.error(`stats.salt_delete_failed: ${old}: ${e}`));
    } else {
      let o;
      [o, s] = await read();
      // A corrupt salt would lose the whole day: replace it, only if it is still that object,
      // else read whoever replaced it first.
      if (o && s.length !== 32) {
        console.error(`stats.hit_failed: ${key}: ${s.length} bytes, replaced`);
        s = (await R.put(key, mine, { onlyIf: { etagMatches: o.etag } })) ? mine : (await read())[1];
      }
    }
    // Never a point with an index from a bad salt: the hit fails (stats.hit_failed).
    if (s.length !== 32) throw new Error(`${key}: ${s.length} bytes`);
    await cacheFor(ck, s, ttl);
  }
  salt = [day, s];
  return s;
}
const cacheFor = async (key, body, ttl) => {
  try {
    await caches.default.put(key, new Response(body, { headers: { "cache-control": `max-age=${ttl}` } }));
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
};

/**
 * 1 when the "first view today" flag `key` was absent (now set until midnight), else 0. `known`:
 * the caller knows it is absent (a new visitor has no post flag), so the lookup is skipped.
 */
async function firstToday(key, ttl, known) {
  try {
    if (!known && (await caches.default.match(key))) return 0;
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
  await cacheFor(key, "", ttl);
  return 1;
}

/** POST /_pb/hit: 204 for an accepted or deliberately dropped hit (nothing tells a bot why). */
async function hit(req, url, env) {
  if (req.method !== "POST") return new Response(null, { status: 405, headers: { allow: "POST" } });
  const h = req.headers;
  if (Number(h.get("content-length")) > 1024) return bare(413);
  // Read with a cap: a chunked body has no length to check first.
  const buf = new Uint8Array(1025);
  let n = 0;
  for await (const c of req.body ?? []) {
    if (n + c.length > 1024) return bare(413);
    buf.set(c, n);
    n += c.length;
  }
  let b;
  try {
    b = JSON.parse(new TextDecoder().decode(buf.subarray(0, n)));
  } catch {}
  if (!valid(b)) return bare(400);
  const ua = h.get("user-agent") ?? "";
  const site = h.get("sec-fetch-site");
  const origin = h.get("origin");
  if ((site !== null && site !== "same-origin") || (origin !== null && origin !== url.origin) || /__Host-plumblog_session=/.test(h.get("cookie")) ||
    BOTS.some((r) => r.test(ua)) || req.cf?.verifiedBotCategory) return bare();
  if (!env.STATS) return point(env), bare();
  const now = Date.now();
  const ttl = 86400 - (Math.floor(now / 1000) % 86400);
  const s = await daySalt(env, url.host, new Date(now).toISOString().slice(0, 10), ttl);
  // The IP is only ever an input here: never stored, and the hash is never logged.
  const id = new TextEncoder().encode(`\n${h.get("cf-connecting-ip") ?? ""}\n${ua}`);
  const all = new Uint8Array(s.length + id.length);
  all.set(s);
  all.set(id, s.length);
  const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-256", all)).slice(0, 16)].map((x) => x.toString(16).padStart(2, "0")).join("");
  // What a point keeps (docs/ARCHITECTURE.md, Analytics): the path without a query, the
  // referrer's host, utm_source/medium/campaign and the search term (each lowercased, at most
  // 64 characters); never the IP, the full user agent or a full URL.
  const p = b.p.split(/[?#]/)[0];
  if (b.k === "h") return point(env, hash, ["depth", p, "", "", "", "", "", "", "", "", "", "", "", ""], [0, 0, b.d0, b.d1, b.e, 0, 0]), bare();
  const key = `https://${url.host}/__pb_uv/${hash}`;
  const nv = await firstToday(key, ttl);
  // A new visitor skips the post flag lookup (one subrequest fewer). If the visitor flag was
  // evicted or its put failed while a post flag stayed, that post counts the visitor again:
  // a known error (docs/ARCHITECTURE.md, Analytics).
  const np = await firstToday(key + p, ttl, nv);
  const q = new URLSearchParams(b.s ?? "");
  const cut = (k) => [...(q.get(k) ?? "").toLowerCase()].slice(0, 64).join("");
  let ref = "";
  try {
    ref = new URL(b.r).hostname.replace(/^www\./, "");
  } catch {}
  if (ref === url.hostname.replace(/^www\./, "")) ref = "";
  // A tagged newsletter or feed link usually arrives with no referrer at all. Lowercased, as
  // stored too, so "Email" and "email" are one medium.
  const medium = cut("utm_medium");
  const channel = /^(email|newsletter)$/.test(medium) ? "email" : /^(rss|feed)$/.test(medium) ? "feed" : ref ? pick(ref, CHANNELS, "other") : "direct";
  const sq = p === "/search" || isLangSearch(p) ? [...norm(q.get("q") ?? "").toLowerCase()].slice(0, 64).join("").trim() : "";
  point(env, hash, ["view", p, b.l, channel, ref, cut("utm_source"), medium, cut("utm_campaign"), req.cf?.country ?? "",
    pick(ua, DEVICES, "computer"), pick(ua, OS, "other"), pick(ua, BROWSERS, "other"), sq, ""], [nv, np, 0, 0, 0, b.z ?? 0, 0]);
  return bare();
}

export default class extends WorkerEntrypoint {
  async fetch(req) {
    const url = new URL(req.url);
    const { env, ctx } = this;
    if (req.method === "GET" && url.pathname === "/healthz") return withLoadedMark(secure(healthz(env), url), env);
    if (url.pathname === "/_pb/hit") {
      let res;
      try {
        res = await hit(req, url, env);
      } catch (e) {
        // The beacon ignores the answer; the log says why this view was not counted.
        console.error(`stats.hit_failed: ${e}`);
        res = bare();
      }
      res.headers.set(MARK, "js");
      return withLoadedMark(secure(res, url), env);
    }
    // A feed fetch is counted once answered, and only a 2xx or 304: a scanner's 404 is no reader.
    const out = (res) => {
      if (req.method === "GET" && (res.ok || res.status === 304) && isFeed(url.pathname)) feed(req, url, env);
      return withLoadedMark(secure(res, url), env);
    };
    let q, miss;
    if ((req.method === "GET" || req.method === "HEAD") && (isReaderPath(url.pathname) || (q = searchQ(req, url)) !== undefined)) {
      try {
        const res = await cached(req, url, env, ctx, q);
        if (res instanceof Response) return out(res);
        miss = res;
      } catch (e) {
        console.warn(`entry: cache or R2 fast path failed, wasm takes over: ${e}`);
      }
    }
    const res = await new (await wasm())(ctx, env).fetch(req);
    // A search wasm marked public (a 200 the store fully answered), rendered by the theme the
    // key names (a pushed theme that failed to load renders the default, untagged).
    const h = res.headers;
    if (miss && req.method === "GET" && res.status === 200 && /^public/.test(h.get("cache-control")) && (h.get("x-plumblog-theme") ?? "") === miss[1].slice(2)) put(ctx, miss[0], res);
    return out(res);
  }

  // Cron gate (issue #124): most */10 runs have nothing to do and a cold wasm start costs
  // ~50 ms CPU, so wasm runs only when due() names a reason; a failure is one (logged).
  async scheduled(event) {
    const c = { n: 0 };
    let why;
    try {
      why = await due(event.scheduledTime, this.env, c);
    } catch (e) {
      console.warn(`cron.gate failed, wasm runs the jobs: ${e}`);
      why = ["error"];
    }
    console.log(`cron.gate ${why.length ? `due ${why}` : "idle"} calls=${c.n}`);
    if (why.length) return new (await wasm())(this.ctx, this.env).scheduled(event);
  }
}
