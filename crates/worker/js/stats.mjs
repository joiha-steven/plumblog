// Analytics collection (docs/ARCHITECTURE.md, Analytics): POST /_pb/hit and the feed-fetch
// count. A module of its own, `import()`ed by entry.mjs only for those requests, so a fresh
// isolate answering a page or search cache hit never parses it (budget in scripts/check).
// Helpers it shares with entry.mjs come in as the last argument: entry.mjs is the main module,
// so this file never imports it. Tests: tools/worker-test/stats.test.mjs.
// scripts/worker-entry ships this file with whole-line comments stripped.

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
// "bot", "crawler" and "spider" count only as a word or before / ; ) - or the end: a phone
// model such as "CUBOT P50" is a reader.
export const BOTS = [
  /ChatGPT-User|Claude-User|anthropic-ai|facebookexternalhit|WhatsApp|Lighthouse|PageSpeed|PTST|Pingdom|StatusCake|^curl\/|python-requests/,
  /(?:bot|crawler|spider)(?:[/;)-]|$)|\b(?:bot|crawler|spider)\b|slurp|monitor|headless/i,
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
/** An answer with no body: 204 unless `status` says otherwise. */
const bare = (status = 204) => new Response(null, { status });
/** Writes one point unless stats is not set up (no STATS binding: logged once). */
const point = (env, index, blobs, doubles) =>
  env.STATS ? env.STATS.writeDataPoint({ indexes: [index], blobs, doubles }) : warnOnce("stats.unbound");
// A user agent can claim any count: capped (docs/ARCHITECTURE.md, Analytics).
const SUBS_CAP = 1e6;
/** A feed fetch: counted per reader, aggregators included (they are bots), never a visitor. */
export async function feed(req, url, env, { inLang }) {
  if (!new RegExp(`^/(?:${FEEDS})$`).test(url.pathname) && !inLang(url.pathname, FEEDS)) return;
  if (env.STATS && !(await ready(env, url.host, Date.now()))) return;
  const ua = req.headers.get("user-agent") ?? "";
  const flat = (s) => s.toLowerCase().replace(/ /g, "");
  const reader = FEED_READERS.find((n) => flat(ua).includes(flat(n))) ?? "other";
  try {
    point(env, `feed:${reader}`, ["feed", url.pathname, "", "", "", "", "", "", req.cf?.country ?? "", "", "", "", "", reader],
      [0, 0, 0, 0, 0, 0, Math.min(SUBS_CAP, Number(/(\d+) (?:subscribers|readers)/i.exec(ua)?.[1] ?? 0))]);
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

const day = (t) => new Date(t).toISOString().slice(0, 10);
// Whether stats is on, and the day's salt: ONE Cache API entry per colo and UTC day answers both
// (<host>/__pb_salt/<day>, kept until midnight), so a hit stays within 10 subrequests (docs/
// ARCHITECTURE.md, Budgets); this isolate also holds each answer. "On" is the R2 marker
// plugins/on/<id> the plugin route mirrors (plumblog_model::PLUGIN_ON_PREFIX). The entry's
// `x-on` header holds the answer and when it ends, 60 s after its R2 head (in the value, so the
// test clock moves it too), so a toggle is honoured within about a minute; an R2 head failure
// counts as off, logged once, and is not cached. Off, or a feed (`hit` unset): no salt work.
// The salt: 32 random bytes in R2 at stats/salt/<UTC day>, so no hit touches D1; a put that
// succeeds only while the key is absent creates it, so two first hits of a day (any isolate,
// any colo) agree, as the loser reads the winner's.
let on, salt;
async function ready(env, host, now, hit) {
  const d = day(now);
  const memo = on?.[0] > now;
  if (memo && !(on[1] && hit && salt?.[0] !== d)) return on[1] && (!hit || salt[1]);
  const ck = `https://${host}/__pb_salt/${d}`;
  let s, f, put;
  try {
    const r = await caches.default.match(ck);
    if (r) (f = r.headers.get("x-on")?.split(" ")), (s = new Uint8Array(await r.arrayBuffer()));
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
  // The isolate's answer is stale: the entry's while fresh, else R2's (and a put).
  if (!memo)
    try {
      on = f?.[1] > now ? [+f[1], f[0] == "true"] : ((put = 1), [now + 6e4, !!(await env.MEDIA.head("plugins/on/stats"))]);
    } catch (e) {
      return warnOnce("stats.on_check_failed: ", e), false;
    }
  if (on[1] && hit && s?.length !== 32) {
    put = 1;
    const R = env.MEDIA;
    const key = `stats/salt/${d}`;
    const mine = crypto.getRandomValues(new Uint8Array(32));
    // A hit that started before midnight must not create the day's salt once the next day's
    // first hit has deleted it: the day would get a second salt and count visitors twice.
    const late = () => day(Date.now()) > d;
    const read = async () => {
      const o = await R.get(key);
      return [o, new Uint8Array(o ? await o.arrayBuffer() : 0)];
    };
    if (late()) return null;
    if (await R.put(key, mine, { onlyIf: new Headers({ "if-none-match": "*" }) })) {
      s = mine;
      // The day's one winner deletes yesterday's salt, so its life never waits on the nightly
      // run. A failure loses no view: logged, and that run deletes it.
      const old = `stats/salt/${day(Date.parse(d) - 864e5)}`;
      await R.delete(old).catch((e) => console.error(`stats.salt_delete_failed: ${old}: ${e}`));
    } else {
      let o;
      [o, s] = await read();
      // A corrupt salt would lose the whole day: replace it, only if it is still that object,
      // else read whoever replaced it first, and leave the entry to that winner (10
      // subrequests at most, not 11).
      if (o && s.length !== 32) {
        console.error(`stats.hit_failed: ${key}: ${s.length} bytes, replaced`);
        if (late()) return null;
        if (await R.put(key, mine, { onlyIf: { etagMatches: o.etag } })) s = mine;
        else (s = (await read())[1]), (put = 0);
      }
    }
    // Never a point with an index from a bad salt: the hit fails (stats.hit_failed).
    if (s.length !== 32) throw new Error(`${key}: ${s.length} bytes`);
  }
  if (put) await cacheFor(ck, s, ttl(now), `${on[1]} ${on[0]}`);
  if (s?.length === 32) salt = [d, s];
  return on[1] && (!hit || s);
}
/** Seconds to the next UTC midnight. */
const ttl = (now) => 86400 - (Math.floor(now / 1000) % 86400);
const cacheFor = async (key, body, ttl, on = "") => {
  try {
    await caches.default.put(key, new Response(body, { headers: { "cache-control": `max-age=${ttl}`, "x-on": on } }));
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
export async function hit(req, url, env, { norm, isLangSearch }) {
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
  // Only what a browser sends from this site's own page: Sec-Fetch-Site: same-origin, or, from a
  // browser too old to send it, this exact Origin. A client sending neither (curl, a script) is
  // dropped. `Origin: null` comes from a page sent with `Referrer-Policy: no-referrer`; trusted
  // only with same-origin.
  if (!(site === "same-origin" ? [null, "null", url.origin].includes(origin) : site === null && origin === url.origin) || /__Host-plumblog_session=/.test(h.get("cookie")) ||
    BOTS.some((r) => r.test(ua)) || req.cf?.verifiedBotCategory) return bare();
  if (!env.STATS) return point(env), bare();
  // Off (or unknown, false): nothing written and no salt work, so a forged hit costs a site
  // with stats off nothing beyond this check. null: the day ended before its salt was made.
  const now = Date.now();
  const s = await ready(env, url.host, now, 1);
  if (!s) return s ?? console.warn(`stats.hit_late: ${day(now)} is over, not counted`), bare();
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
  const nv = await firstToday(key, ttl(now));
  // A new visitor skips the post flag lookup (one subrequest fewer). If the visitor flag was
  // evicted or its put failed while a post flag stayed, that post counts the visitor again:
  // a known error (docs/ARCHITECTURE.md, Analytics).
  const np = await firstToday(key + p, ttl(now), nv);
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
