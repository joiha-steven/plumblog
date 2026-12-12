
const once = new Set();
const warnOnce = (m, e = "") => once.has(m) || (once.add(m), console.warn(m + e));
const pick = (s, rows, d) => (rows.find(([, r]) => r.test(s)) ?? [d])[0];
export const BOTS = [
  /ChatGPT-User|Claude-User|anthropic-ai|facebookexternalhit|WhatsApp|Lighthouse|PageSpeed|PTST|Pingdom|StatusCake|^curl\/|python-requests/,
  /(?:bot|crawler|spider)(?:[/;)-]|$)|\b(?:bot|crawler|spider)\b|slurp|monitor|headless/i,
];
export const CHANNELS = [
  ["ai", /^(chatgpt\.com|chat\.openai\.com|perplexity\.ai|gemini\.google\.com|copilot\.microsoft\.com|claude\.ai|poe\.com|you\.com)$/],
  ["email", /(^|\.)(mail\.google|outlook|mail\.yahoo)\./],
  ["feed", /(^|\.)(feedly|inoreader|newsblur|theoldreader)\./],
  ["social", /^(t\.co|x\.com)$|(^|\.)(facebook|instagram|twitter|linkedin|reddit|news\.ycombinator|threads|bsky|youtube|pinterest|zalo)\.|mastodon|fosstodon/],
  ["search", /(^|\.)(google|bing|duckduckgo|yahoo|yandex|baidu|ecosia|qwant|startpage)\.|^search\.brave\.com$/],
];
const OS = [["ios", /iPhone|iPad|iPod/], ["android", /Android/], ["windows", /Windows/], ["chromeos", /CrOS/], ["macos", /Mac OS X|Macintosh/], ["linux", /Linux/]];
const BROWSERS = [["edge", /Edg/], ["samsung", /SamsungBrowser/], ["firefox", /Firefox|FxiOS/], ["chrome", /Chrome|CriOS/], ["safari", /Safari/]];
const DEVICES = [["tablet", /iPad|Tablet|Android(?!.*Mobi)/], ["phone", /Mobi|iPhone|Android/]];
const FEED_READERS = ["Feedly", "Inoreader", "NewsBlur", "NetNewsWire", "The Old Reader", "Feedbin", "Miniflux", "FreshRSS", "Reeder"];
const FEEDS = "(?:feed|rss)\\.xml|feed\\.json";
const bare = (status = 204) => new Response(null, { status });
const point = (env, index, blobs, doubles) =>
  env.STATS ? env.STATS.writeDataPoint({ indexes: [index], blobs, doubles }) : warnOnce("stats.unbound");
const SUBS_CAP = 1e6;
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
const LOAD = { p: (v) => str(512)(v) && v[0] === "/", l: str(16), r: str(512), s: str(512), z: (v) => v === 1 };
const HIDE = { p: LOAD.p, d0: int(100), d1: int(100), e: int(864e5) };
const valid = (b) => {
  const sh = b?.k === "v" ? LOAD : b?.k === "h" ? HIDE : null;
  return sh !== null && Object.keys(b).every((k) => k === "k" || (Object.hasOwn(sh, k) && sh[k](b[k]))) &&
    Object.keys(sh).every((k) => k in b || "rsz".includes(k)) && !(b.d1 <= b.d0);
};

const day = (t) => new Date(t).toISOString().slice(0, 10);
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
    const late = () => day(Date.now()) > d;
    const read = async () => {
      const o = await R.get(key);
      return [o, new Uint8Array(o ? await o.arrayBuffer() : 0)];
    };
    if (late()) return null;
    if (await R.put(key, mine, { onlyIf: new Headers({ "if-none-match": "*" }) })) {
      s = mine;
      const old = `stats/salt/${day(Date.parse(d) - 864e5)}`;
      await R.delete(old).catch((e) => console.error(`stats.salt_delete_failed: ${old}: ${e}`));
    } else {
      let o;
      [o, s] = await read();
      if (o && s.length !== 32) {
        console.error(`stats.hit_failed: ${key}: ${s.length} bytes, replaced`);
        if (late()) return null;
        if (await R.put(key, mine, { onlyIf: { etagMatches: o.etag } })) s = mine;
        else (s = (await read())[1]), (put = 0);
      }
    }
    if (s.length !== 32) throw new Error(`${key}: ${s.length} bytes`);
  }
  if (put) await cacheFor(ck, s, ttl(now), `${on[1]} ${on[0]}`);
  if (s?.length === 32) salt = [d, s];
  return on[1] && (!hit || s);
}
const ttl = (now) => 86400 - (Math.floor(now / 1000) % 86400);
const cacheFor = async (key, body, ttl, on = "") => {
  try {
    await caches.default.put(key, new Response(body, { headers: { "cache-control": `max-age=${ttl}`, "x-on": on } }));
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
};

async function firstToday(key, ttl, known) {
  try {
    if (!known && (await caches.default.match(key))) return 0;
  } catch (e) {
    warnOnce("stats.cache_failed: ", e);
  }
  await cacheFor(key, "", ttl);
  return 1;
}

export async function hit(req, url, env, { norm, isLangSearch }) {
  if (req.method !== "POST") return new Response(null, { status: 405, headers: { allow: "POST" } });
  const h = req.headers;
  if (Number(h.get("content-length")) > 1024) return bare(413);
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
  if (!(site === "same-origin" ? [null, "null", url.origin].includes(origin) : site === null && origin === url.origin) || /__Host-plumblog_session=/.test(h.get("cookie")) ||
    BOTS.some((r) => r.test(ua)) || req.cf?.verifiedBotCategory) return bare();
  if (!env.STATS) return point(env), bare();
  const now = Date.now();
  const s = await ready(env, url.host, now, 1);
  if (!s) return s ?? console.warn(`stats.hit_late: ${day(now)} is over, not counted`), bare();
  const id = new TextEncoder().encode(`\n${h.get("cf-connecting-ip") ?? ""}\n${ua}`);
  const all = new Uint8Array(s.length + id.length);
  all.set(s);
  all.set(id, s.length);
  const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-256", all)).slice(0, 16)].map((x) => x.toString(16).padStart(2, "0")).join("");
  const p = b.p.split(/[?#]/)[0];
  if (b.k === "h") return point(env, hash, ["depth", p, "", "", "", "", "", "", "", "", "", "", "", ""], [0, 0, b.d0, b.d1, b.e, 0, 0]), bare();
  const key = `https://${url.host}/__pb_uv/${hash}`;
  const nv = await firstToday(key, ttl(now));
  const np = await firstToday(key + p, ttl(now), nv);
  const q = new URLSearchParams(b.s ?? "");
  const cut = (k) => [...(q.get(k) ?? "").toLowerCase()].slice(0, 64).join("");
  let ref = "";
  try {
    ref = new URL(b.r).hostname.replace(/^www\./, "");
  } catch {}
  if (ref === url.hostname.replace(/^www\./, "")) ref = "";
  const medium = cut("utm_medium");
  const channel = /^(email|newsletter)$/.test(medium) ? "email" : /^(rss|feed)$/.test(medium) ? "feed" : ref ? pick(ref, CHANNELS, "other") : "direct";
  const sq = p === "/search" || isLangSearch(p) ? [...norm(q.get("q") ?? "").toLowerCase()].slice(0, 64).join("").trim() : "";
  point(env, hash, ["view", p, b.l, channel, ref, cut("utm_source"), medium, cut("utm_campaign"), req.cf?.country ?? "",
    pick(ua, DEVICES, "computer"), pick(ua, OS, "other"), pick(ua, BROWSERS, "other"), sq, ""], [nv, np, 0, 0, 0, b.z ?? 0, 0]);
  return bare();
}
