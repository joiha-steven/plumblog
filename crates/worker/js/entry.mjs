// Worker entry: answers /healthz and page and search cache hits itself and loads the wasm Worker
// (./index.js) only for everything else. workers-rs's index.js instantiates the whole wasm at
// import time, which costs a fresh isolate 8-40 ms CPU (Free plan limit: 10 ms). Any doubt
// or failure here hands the request to wasm, which does its own lookup, rendering and logging.
// After a Cache API miss (it is per data centre) it reads the page wasm stored in R2. The key
// formats and the theme and year tag rules duplicate crates/worker pages/cache.rs, theme_runtime.rs and pages/year.rs;
// tools/worker-test/entry.test.mjs and r2pages.test.mjs pin them to the Rust side. Cron runs
// load wasm only when a job has work (`due`, pinned by crongate.test.mjs). Anonymous searches
// are kept under the page key plus `?q=<norm(q)>`, stored by this file after a wasm miss
// (search-cache.test.mjs). Analytics hits (POST /_pb/hit) and feed fetches are counted by
// ./stats.mjs, imported only for them (stats.test.mjs).
// scripts/worker-entry ships this file with whole-line comments stripped.
import { WorkerEntrypoint } from "cloudflare:workers";
import { hasOldToken, hasStatsToken } from "./cf-secrets.mjs";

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
  const seen = env.PLUMBLOG_CONTRACT_TESTS ? ["Wasm", "Stats", "Guides"].filter((m) => globalThis[`__plumblog${m}Loaded`] === true) : [];
  if (!seen.length) return res;
  const out = new Response(res.body, res);
  for (const m of seen) out.headers.set(`x-plumblog-${m.toLowerCase()}`, "loaded");
  return out;
};
const wasm = async () => (await load()).default;
// A CPU kill can interrupt wasm-bindgen's own recovery and leave the instance marked dead: every
// later request in the isolate then throws "Module terminated" (seen on the Free plan after large
// uploads, issue #347). worker-build's shim builds a fresh instance before the next call once this
// flag is set. Only the instance that failed is marked: a late failure from one already replaced
// must not reset the healthy one under other requests. `again` repeats the call, only for GET and
// HEAD: the writes they make are safe to repeat (writes.rs).
const run = async (ctx, env, what, call, again) => {
  const App = await wasm();
  const app = new App(ctx, env);
  const state = globalThis.__worker_init_state;
  const id = state.instanceId;
  try {
    return await call(app);
  } catch (e) {
    if (e?.message !== "Module terminated") throw e;
    const current = state.instanceId === id;
    if (current) state.criticalError = true;
    // The shim rebuilds inside this constructor, so "rebuilt" is only said once it has.
    const fresh = again && new App(ctx, env);
    console.error(`wasm.${!current ? "replaced" : again ? "rebuilt" : "marked_for_rebuild"} ${what}: the instance was left terminated`);
    if (!again) throw e;
    return call(fresh);
  }
};
// Lazy JS modules (docs/ARCHITECTURE.md; crates/worker/src/lazy_js.rs lists each name with the
// only bindings it gets): the wasm calls this after routing and authorizing, with a plain object
// it built (no headers), those bindings and maybe the request body. Each is imported only then.
const LAZY = { guides: () => import("./guides-api.mjs"), update: () => import("./update-api.mjs"), packages: () => import("./packages-api.mjs"), backup: () => import("./backup-api.mjs"), jobs: () => import("./jobs-api.mjs") };
globalThis.__plumblogLazy = (name, input, bindings, body) => LAZY[name]().then((m) => m.handle(input, bindings, body));

// Security headers on every answer, set here so cache and R2 hits carry them as wasm answers
// do. Only where the answer has none: the admin keeps its own CSP and Referrer-Policy. The CSP
// added sets no script or style source, since a theme may ship any script. HSTS only over https
// (wrangler dev is http) and without includeSubDomains, which would bind the owner's other
// hosts. (docs/ARCHITECTURE.md, Reader site.)
const SECURITY = [
  ["x-content-type-options", "nosniff"],
  ["x-frame-options", "DENY"],
  ["referrer-policy", "strict-origin-when-cross-origin"],
];
const HSTS = "max-age=31536000";
const SCRIPT_SRC = "x-plumblog-script-src";
function secure(res, url, env, req) {
  const csp = res.headers.get("content-security-policy");
  // An answer whose CSP names its own frame-ancestors (the admin's draft preview, framed by
  // the editor: 'self') decides framing; X-Frame-Options DENY would override it.
  const framed = csp !== null && /(^|;)\s*frame-ancestors\s/i.test(csp);
  const add = SECURITY.filter(([k]) => !res.headers.has(k) && !(framed && k === "x-frame-options"));
  // The script policy a reader page's render made from its own markup (pages/script_policy.rs),
  // carried by this header through the Cache API and the R2 copy; it joins the CSP and is never sent.
  const scriptSrc = res.headers.get(SCRIPT_SRC);
  if (csp === null) add.push(["content-security-policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'" + (scriptSrc ? `; ${scriptSrc}` : "")]);
  if (url.protocol === "https:" && !res.headers.has("strict-transport-security")) add.push(["strict-transport-security", HSTS]);
  // An admin page shares no window group with any page that does not send this header, the blog's own
  // reader pages included: that is the point, so a reader page must never send it.
  if (url.pathname === "/admin" || url.pathname.startsWith("/admin/")) add.push(["cross-origin-opener-policy", "same-origin"]);
  // The version serving this answer, set over any other value: never stored with a cached copy
  // (`put` runs before this), so a cache or R2 hit names who sent it, not who rendered it.
  // The editor's preview frame (opaque origin, `Origin: null`) reads public search answers (#635); outgoing copy only.
  if (req?.headers.get("origin") === "null" && /^(GET|HEAD)$/.test(req.method) && (url.pathname === "/search" || isLangSearch(url.pathname))) add.push(["access-control-allow-origin", "*"]);
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id === "string") add.push(["x-plumblog-version", id]);
  if (add.length === 0 && scriptSrc === null) return res;
  // Cache API answers have immutable headers; a copy shares the body stream.
  const out = new Response(res.body, res);
  for (const [k, v] of add) out.headers.set(k, v);
  out.headers.delete(SCRIPT_SRC);
  return out;
}

const MARK = "x-plumblog-entry";
// Cloudflare answers Cache API matches with the zone's Browser Cache TTL in Cache-Control
// (4 h: readers kept stale posts), so each stored copy keeps the intended value here too
// (pages::cache::INTENDED). A hit restores it and never shows this header.
const INTENDED = "x-plumblog-cache-control";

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
  !(p.startsWith("/api/") || p === "/mcp" || p.startsWith("/media/") || p.startsWith("/_pkg/") || p === "/admin" || p.startsWith("/admin/") || p === "/healthz" || p === "/search" || isLangSearch(p));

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

/**
 * "" (embedded theme), "-t<16 hex>" (pushed theme with its tag binding), "-p<16 hex>" (theme
 * installed in R2: `site.theme_package` ends in `#<16 hex>`, plumblog_model::package_store::package_tag;
 * it wins over the pushed theme), or null (ask wasm).
 */
function themeTag(env, pkg) {
  if (pkg != null) {
    const m = /#([0-9a-f]{16})$/.exec(pkg);
    return m ? `-p${m[1]}` : null;
  }
  const name = env.PLUMBLOG_THEME;
  if (name === undefined || name === null) return "";
  if (typeof name !== "string") return null;
  if (name.trim() === "") return "";
  const tag = env.PLUMBLOG_THEME_TAG;
  return typeof tag === "string" && /^[0-9a-f]{16}$/.test(tag) ? `-t${tag}` : null;
}

function healthz() {
  // Same content-type as workers-rs's Response::ok; the JS default would differ in spelling.
  const headers = new Headers({ "content-type": "text/plain; charset=utf-8" });
  headers.set(MARK, "js");
  return new Response("ok", { headers });
}

const put = (ctx, key, res) => {
  const copy = new Response(res.clone().body, res), cc = res.headers.get("cache-control");
  if (cc) copy.headers.set(INTENDED, cc);
  ctx.waitUntil(caches.default.put(key, copy).catch((e) => console.warn(`entry: cache store failed: ${e}`)));
};

/** The due time this isolate last sent to wasm to publish, and when (ms). */
let dueTry = [null, 0];

// If-None-Match names `etag`: a listed tag, `W/` ignored (Cloudflare weakens it), never `*` (it would match any path); Rust's etag_matches.
const sameTag = (inm, etag) => inm !== null && inm.split(",").some((t) => t.trim().replace(/^W\//, "") === etag.replace(/^W\//, ""));

// Larger files stay with R2: copying one for the cache would hold it in memory twice.
const MEDIA_EDGE_MAX = 10 * 1024 * 1024;
const notModifiedBy = (req, hit) => {
  const etag = hit.headers.get("etag");
  if (etag === null || !sameTag(req.headers.get("if-none-match"), etag)) return null;
  const res = notModified(etag, hit.headers.get(SCRIPT_SRC));
  for (const [k, v] of [["cache-control", hit.headers.get(INTENDED)], ["content-type", hit.headers.get("content-type")]]) if (v) res.headers.set(k, v);
  return res;
};

// A 304 carries the page's script policy like the 200 did: `secure` joins it to the CSP.
const notModified = (etag, scriptSrc) => new Response(null, { status: 304, headers: { etag, [MARK]: "js", ...(scriptSrc ? { [SCRIPT_SRC]: scriptSrc } : {}) } });

/** When a stored this_year (its JSON) stops being live: zone::settled_until, Dec 29 12:00 UTC. */
const staleAt = (json) => {
  const year = Number.parseInt(json, 10);
  return Number.isSafeInteger(year) ? Date.UTC(year, 11, 29, 12) : null;
};
/** Twin of pages::year::tag_at: "-y" in the page key and ETag while a stored year is live. */
const yearTag = (json, now) => {
  const stale = staleAt(json);
  return stale !== null && now < stale ? "-y" : "";
};

/**
 * The cached or R2-stored page (a 304 when its ETag matches), or null to let wasm handle it.
 * For a search (`q` set) a miss is `[key, theme tag]`, for fetch to store wasm's answer under
 * (the key has the year tag too; the theme tag is checked against the theme wasm served).
 */
async function cached(req, url, env, ctx, q) {
  const row = await env.DB.prepare("SELECT content_version, theme_package, next_due_at, (SELECT value_json FROM settings WHERE key = 'this_year') AS this_year FROM site WHERE id = 1").first();
  const version = row?.content_version;
  if (!Number.isSafeInteger(version) || version < 0) throw new Error(`content_version is ${JSON.stringify(version)}`);
  // A scheduled post is due (site.next_due_at, migration 0039): one request goes to wasm, which
  // publishes it first (pages::due). If that leaves the same time due (a failing publish), pages
  // come from cache until pages::due's RETRY_MS has passed; the cron stays the backstop.
  // A stored this_year past its year (zone::settled_until, Dec 29 12:00 UTC: the daily run that
  // clears it stopped) is due the same way: wasm clears it, and every page shows full dates.
  const now = Date.now(), stale = staleAt(row.this_year);
  const due = row.next_due_at === null ? stale : stale === null ? row.next_due_at : Math.min(row.next_due_at, stale);
  if (due !== null && now >= due && (due !== dueTry[0] || now - dueTry[1] >= 10_000)) {
    dueTry = [due, now];
    return null;
  }
  const theme = themeTag(env, row.theme_package);
  if (theme === null) return null;
  const tag = theme + yearTag(row.this_year, now);
  const id = env.CF_VERSION_METADATA?.id;
  // No tag for installed plugins (site.plugin_packages): their activation bumps content_version.
  const page = `/v${version}${tag}${url.pathname}`;
  const cacheKey = `${url.origin}/__page${typeof id === "string" ? `/${id}` : ""}${page}${q === undefined ? "" : `?q=${encodeURIComponent(q)}`}`;
  const hit = await caches.default.match(cacheKey);
  // A cached redirect has no query in its Location: a request with one goes to wasm, which keeps it.
  if (hit && hit.status >= 300 && hit.status < 400 && url.search !== "") return null;
  if (!hit) return q !== undefined ? [cacheKey, theme] : typeof id === "string" ? stored(req, env, ctx, `pages/${id}${page}`, cacheKey) : null;
  const etag = hit.headers.get("etag");
  if (etag !== null && sameTag(req.headers.get("if-none-match"), etag)) return notModified(etag, hit.headers.get(SCRIPT_SRC));
  return fromCache(hit);
}

// A Cache API copy as an answer: Cloudflare puts the zone's Browser Cache TTL in its Cache-Control, so the intended one comes back.
function fromCache(hit) {
  const headers = new Headers();
  for (const [k, v] of hit.headers) if (k !== "x-plumblog-cache" && k !== "server-timing" && k !== INTENDED) headers.set(k, v);
  const cc = hit.headers.get(INTENDED);
  if (cc) headers.set("cache-control", cc);
  headers.set("x-plumblog-cache", "hit");
  headers.set(MARK, "js");
  return new Response(hit.body, { status: hit.status, headers });
}

// Public media bytes sit in the edge cache under the content version, like pages: deleting or unpublishing an image bumps it, so the old copy is unreachable. Not for a signed-in reader (drafts, uncached), a Range request, or HEAD; mirrored by pages::cache's docs in crates/cache.
async function mediaKey(req, url, env) {
  if (req.method !== "GET" || req.headers.has("cookie") || req.headers.has("authorization") || req.headers.has("range")) return null;
  const v = (await env.DB.prepare("SELECT content_version FROM site WHERE id = 1").first())?.content_version;
  if (!Number.isSafeInteger(v) || v < 0) throw new Error(`content_version is ${JSON.stringify(v)}`);
  return `${url.origin}/__media/${env.CF_VERSION_METADATA?.id ?? "-"}/v${v}${url.pathname}`;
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
    const meta = (await env.MEDIA.head(key))?.customMetadata;
    const etag = meta?.etag;
    if (etag === undefined) return null;
    if (sameTag(inm, etag)) return notModified(etag, meta[SCRIPT_SRC]);
  }
  const obj = await env.MEDIA.get(key);
  if (!obj) return null;
  const m = obj.customMetadata ?? {};
  const res = new Response(obj.body, { headers: { "content-type": obj.httpMetadata?.contentType ?? "" } });
  for (const k of ["etag", "cache-control", "x-plumblog-theme", "x-plumblog-package", SCRIPT_SRC]) if (m[k] !== undefined) res.headers.set(k, m[k]);
  put(ctx, cacheKey, res);
  res.headers.set("x-plumblog-cache", "store");
  res.headers.set(MARK, "js");
  return res;
}

/**
 * A plugin server part is due (plugin_events::cron, its twin): a slot not run this hour (`?2`,
 * the hour's start), an install retry past its backoff, a scheduled post's `post.published`
 * waiting, or the plugin set changed since the last plan (a blog with no server part stores
 * the set it saw, so it never wakes for this; a post or comment write leaves the set alone).
 */
const PLUGINS_DUE =
  "(EXISTS (SELECT 1 FROM plugin_dispatch WHERE hourly_at < ?2 OR (install_next_at > 0 AND install_next_at <= ?1)) " +
  "OR EXISTS (SELECT 1 FROM plugin_pending) " +
  // The plugin set as parts::key builds it; plugins is WITHOUT ROWID, so the scan is in id order.
  "OR (SELECT plugins FROM plugin_dispatch_key WHERE id = 1) IS NOT " +
  "(coalesce(plugin_packages, '') || '|' || coalesce((SELECT group_concat(id || ':' || enabled) FROM plugins), '')))";

/**
 * Why the cron run at `t` must load wasm ([] when nothing is due), mirroring crates/worker:
 * the daily slot (jobs::is_daily; NaN counts as daily), publish_due's and claim_deliveries'
 * due rows (both read the clock, not `t`), the stats rollup window, and pages::prerender's done
 * marker, which it writes only once pre-render and cleanup both finished, and an old updater
 * token next to the one (jobs::old_token; no call). When unsure it names
 * a reason. `c.n` counts
 * its D1 and R2 calls, reserved in the wasm's budget as webhooks::GATE_SUBREQUESTS.
 * The same D1 query reads the weekly backup plugin's switch and state; `c.backup` gets
 * backupDue's verdict. That job is JS (backup-run.mjs), not wasm, and runs only when the wasm
 * does not, so the two budgets never add up.
 */
async function due(t, env, c) {
  const m = Math.floor((t % 864e5) / 6e4);
  if (!(m < 190 || m >= 200)) return ["daily"];
  // The stats rollup's runs (stats::rollup) once `blog stats connect` ran; the wasm checks the
  // plugin and missing days itself (one D1 query). The gate still makes its one query then, so
  // the wasm knows whether a comment notice is due and spends nothing of the rollup's share on it.
  const stats = m >= 20 && m < 90 && hasStatsToken(env);
  // Plugin server parts (plugin_events::cron) run only with a JOBS binding, never in the auto slot.
  const plugins = !!env.JOBS && !(m >= 200 && m < 210);
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id !== "string") throw new Error("no version id");
  c.n++;
  const r = await env.DB.prepare(
    "SELECT content_version v, theme_package tp, EXISTS (SELECT 1 FROM posts WHERE status = 'scheduled' AND published_at <= ?1) p, " +
      "EXISTS (SELECT 1 FROM webhook_deliveries WHERE next_at_ms <= ?1) d, " +
      // A pending comment above an enabled `comment.pending` webhook's cursor (webhooks::notice_job; its plan twin is in comments/plan_tests.rs).
      "EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1 AND (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.pending,%' " +
      "AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id WHERE c.status = 'pending' AND c.id > w.comment_cursor)) " +
      // Or the owner's mail digest is on and due (mail::mail_job; its plan twin is in comments/plan_tests.rs).
      "OR EXISTS (SELECT 1 FROM mail_state m WHERE m.next_at_ms <= ?1 AND (SELECT value_json FROM settings WHERE key = 'mail_comments') = 'true' " +
      // Both addresses stored (a write checks them; a clear deletes the key), so a missing one never wakes the wasm.
      "AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_to') AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_from') " +
      "AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id WHERE c.status = 'pending' AND c.id > m.comment_cursor)) " +
      // Or a reader's subscription waits for its confirmation while replies mail is on, or an
      // unconfirmed one is past its 7 days (mail::subscribe_job; plan twin in comments/plan_tests.rs).
      "OR ((SELECT value_json FROM settings WHERE key = 'mail_replies') = 'true' AND EXISTS (SELECT 1 FROM comment_subscriptions INDEXED BY comment_subscriptions_unsent " +
      "WHERE status = 'pending' AND confirm_sent_at IS NULL)) " +
      "OR EXISTS (SELECT 1 FROM comment_subscriptions WHERE status = 'pending' AND created_at < ?1 - 604800000) " +
      // Or a reply to a subscribed comment waits in its outbox (mail::reply_job; a trigger fills it only while the switch is on).
      // Only below the day's cap (comments/reply_mail.rs DAILY_CAP, repeated here: reply_mail_tests.rs holds the two equal), or the rows would wake it for nothing.
      "OR (EXISTS (SELECT 1 FROM comment_reply_mail INDEXED BY comment_reply_mail_queued WHERE state = 'queued') " +
      "AND (SELECT count(*) FROM comment_reply_mail INDEXED BY comment_reply_mail_sent WHERE state = 'sent' AND done_at > ?1 - 86400000) < 100) " +
      // Or the outbox of comment events has a row (webhooks::events_job; a trigger fills it only while a webhook listens).
      "OR EXISTS (SELECT 1 FROM comment_events) n, (SELECT value_json FROM settings WHERE key = 'this_year') y, " +
      // An automatic package update is switched on (package_updates::auto; its slot is minutes 200-209).
      "EXISTS (SELECT 1 FROM settings WHERE key = 'package_auto_update' AND value_json LIKE '%:%') a, " +
      "(SELECT enabled FROM plugins WHERE id = 'weekly-backup') be, (SELECT json_extract(value_json, '$.phase') || ' ' || " +
      "ifnull(json_extract(value_json, '$.last_ok_at'), '') || ' ' || ifnull(json_extract(value_json, '$.last_error.at'), '') " +
      "FROM settings WHERE key = 'weekly_backup') bs, " +
      (plugins ? PLUGINS_DUE : "0") + " pl FROM site WHERE id = 1",
  ).bind(...(plugins ? [Date.now(), Date.now() - (Date.now() % 36e5)] : [Date.now()])).first();
  if (!Number.isSafeInteger(r?.v) || r.v < 0) throw new Error(`content_version is ${JSON.stringify(r?.v)}`);
  c.comments = !!r.n; // the wasm skips its notice job on "no" (webhooks::gate_says_none)
  c.backup = backupDue(t, m, r.be === 1, r.bs);
  const why = [r.p && "posts", r.d && "deliveries", r.n && "comments", r.a && m >= 200 && m < 210 && "package_auto_update", r.pl && "plugins", hasOldToken(env) && "old_token"].filter(Boolean);
  const theme = themeTag(env, r.tp), tag = theme === null ? null : theme + yearTag(r.y, Date.now());
  if (tag === null) why.push("theme");
  if (stats) return ["stats", ...why];
  if (why.length) return why;
  // pages::cache::bucket_name: test builds may name another bucket.
  const bucket = env[(env.PLUMBLOG_CONTRACT_TESTS && env.PLUMBLOG_TEST_PAGE_BUCKET) || "MEDIA"];
  c.n++;
  return (await bucket.head(`pages/${id}/.done-v${r.v}${tag}`)) ? [] : ["pages"];
}

/**
 * The weekly backup's share of the run at `t` (minute of day `m`): "run" while one is under
 * way, "stop" when under way with the plugin off, "start" when the last good one is 7 UTC days
 * old (or none) and no abandoned one failed the same day, from 03:20 UTC on (after the daily
 * slot), else null. `bs` is "<phase> <last_ok_at> <last_error.at>" (seconds) or null.
 */
function backupDue(t, m, on, bs) {
  const [phase, ok, err] = (bs ?? "").split(" ");
  if (phase === "dump" || phase === "verify") return on ? "run" : "stop";
  const day = Math.floor(t / 864e5), dayOf = (s) => Math.floor(Number(s) / 86400);
  return on && m >= 200 && !(ok && day < dayOf(ok) + 7) && !(err && day <= dayOf(err)) ? "start" : null;
}

// Analytics (docs/ARCHITECTURE.md, Analytics) lives in ./stats.mjs, imported only for POST
// /_pb/hit and feed fetches. If that import fails, nothing is counted and the answer is the same
// (a hit 204, a feed its page): logged once per isolate. Test builds can make it fail on purpose.
// Runs the module's `f` (hit or feed); a failure inside `f` is the caller's to log.
let statsMod, statsFailed, pkgMod;
const lib = { norm, isLangSearch, inLang };
const stats = (req, url, env, f) =>
  (env.PLUMBLOG_CONTRACT_TESTS && req.headers.has("x-test-stats-import-fail") ? Promise.reject(new Error("test: import refused")) : (statsMod ??= import("./stats.mjs")))
    .then((m) => m[f](req, url, env, lib), (e) => (statsFailed || ((statsFailed = 1), console.error(`stats.import_failed: ${e}`)), null));

// One address per site (docs/decisions/2026-12-07-domain-aliases.md): `blog deploy` binds
// PLUMBLOG_ORIGIN_HOST to the custom domain, and PLUMBLOG_DEV_NAME to the Worker's name once
// that domain has served a version. Any other custom host routed here (an alias such as www)
// and `<name>.<sub>.workers.dev` then answer GET and HEAD with a 301 to the same path and
// query on the origin. Never redirected: local hosts, version previews (another workers.dev
// label), /healthz and the theme files `blog deploy` reads from workers.dev, the API and MCP
// (the CLI and other clients call them by name), and other methods (a 301 would turn a POST
// into a GET).
const LOCAL = /^(localhost|127\.0\.0\.1|\[::1\])$|\.localhost$/;
const KEPT = /^\/(healthz$|mcp$|api\/|_theme\/)/;
function toOrigin(req, url, env) {
  const origin = env.PLUMBLOG_ORIGIN_HOST;
  const h = url.hostname;
  if (typeof origin !== "string" || origin === "" || h === origin || LOCAL.test(h)) return null;
  if ((req.method !== "GET" && req.method !== "HEAD") || KEPT.test(url.pathname)) return null;
  if (h.endsWith(".workers.dev")) {
    const name = env.PLUMBLOG_DEV_NAME;
    if (typeof name !== "string" || name === "" || h.split(".").length !== 4 || !h.startsWith(`${name}.`)) return null;
  }
  // A day, not forever: browsers keep a bare 301 for good, and the owner may still move.
  const headers = { location: `https://${origin}${url.pathname}${url.search}`, "cache-control": "public, max-age=86400", [MARK]: "js" };
  return new Response(null, { status: 301, headers });
}

export default class extends WorkerEntrypoint {
  async fetch(req) {
    const url = new URL(req.url);
    const { env, ctx } = this;
    const moved = toOrigin(req, url, env);
    if (moved) return withLoadedMark(secure(moved, url, env), env);
    // Plain http goes to https before anything is answered, so a first visit (the admin's
    // sign-in included) reaches HSTS. Local hosts stay http: wrangler dev has no TLS. The port
    // goes: Cloudflare takes http on 80, 8080, 8880, 2052, 2082, 2086 and 2095, none of them
    // with TLS, so https is always the default 443.
    if (url.protocol === "http:" && !LOCAL.test(url.hostname)) {
      url.protocol = "https:";
      url.port = "";
      return new Response(null, { status: req.method === "GET" || req.method === "HEAD" ? 301 : 308, headers: { location: url.href, [MARK]: "js" } });
    }
    if (req.method === "GET" && url.pathname === "/healthz") return withLoadedMark(secure(healthz(), url, env), env);
    if (url.pathname === "/_pb/hit") {
      let res;
      try {
        res = await stats(req, url, env, "hit");
      } catch (e) {
        // The beacon ignores the answer; the log says why this view was not counted.
        console.error(`stats.hit_failed: ${e}`);
      }
      res ||= new Response(null, { status: 204 });
      res.headers.set(MARK, "js");
      return withLoadedMark(secure(res, url, env), env);
    }
    // A feed fetch is counted once answered, and only a 2xx or 304: a scanner's 404 is no reader.
    // The literal test keeps the stats module away from every other answer.
    // Counted after the answer (waitUntil), so a reader never waits for the stats lookups.
    const out = (res) => {
      if (req.method === "GET" && (res.ok || res.status === 304) && /(feed|rss)\.xml$|feed\.json$/.test(url.pathname)) ctx.waitUntil(stats(req, url, env, "feed"));
      return withLoadedMark(secure(res, url, env, req), env);
    };
    // An installed theme's or plugin's files: no wasm, and the edge cache once seen (packages.mjs).
    if ((req.method === "GET" || req.method === "HEAD") && (url.pathname.startsWith("/_pkg/theme/") || url.pathname.startsWith("/_pkg/plugin/"))) {
      const res = await (pkgMod ??= import("./packages.mjs"))
        .then((m) => m.serveAsset(req, url, env, ctx))
        .catch((e) => (console.error(`packages.asset_failed ${url.pathname}: ${e?.stack ?? e}`), new Response(null, { status: 500 })));
      res.headers.set(MARK, "js");
      return out(res);
    }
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
    let mkey = null;
    if (url.pathname.startsWith("/media/")) {
      try {
        mkey = await mediaKey(req, url, env);
        const hit = mkey && (await caches.default.match(mkey));
        if (hit) return out(notModifiedBy(req, hit) ?? fromCache(hit));
      } catch (e) {
        console.warn(`entry: media cache failed, wasm takes over: ${e}`);
      }
    }
    const res = await run(ctx, env, `${req.method} ${url.pathname}`, (app) => app.fetch(req), req.method === "GET" || req.method === "HEAD");
    // A search wasm marked public (a 200 the store fully answered), rendered by the theme the
    // key names (a pushed or installed theme that failed to load renders the default, untagged).
    const h = res.headers;
    const p = h.get("x-plumblog-package"), t = h.get("x-plumblog-theme");
    if (miss && req.method === "GET" && res.status === 200 && /^public/.test(h.get("cache-control")) && (p ? `-p${p}` : t ? `-t${t}` : "") === miss[1]) put(ctx, miss[0], res);
    if (mkey && res.status === 200 && /^public/.test(h.get("cache-control")) && (n => n > 0 && n <= MEDIA_EDGE_MAX)(Number(h.get("content-length")))) put(ctx, mkey, res);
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
    globalThis.__plumblogCommentsDue = c.comments === undefined ? "" : c.comments ? "yes" : "no";
    if (why.length) return run(this.ctx, this.env, "cron", (app) => app.scheduled(event));
    // A failed import is logged; the next run tries again (the state is in D1).
    if (c.backup) return import("./backup-run.mjs").then((b) => b.backup(this.env, event.scheduledTime, c.n, c.backup), (e) => console.error(`backup.import_failed: ${e}`));
  }
}
