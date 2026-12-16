import { WorkerEntrypoint } from "cloudflare:workers";
import { hasOldToken, hasStatsToken } from "./cf-secrets.mjs";

let app;
const load = () => (app ??= import("./index.js"));
const withLoadedMark = (res, env) => {
  const seen = env.PLUMBLOG_CONTRACT_TESTS ? ["Wasm", "Stats", "Guides"].filter((m) => globalThis[`__plumblog${m}Loaded`] === true) : [];
  if (!seen.length) return res;
  const out = new Response(res.body, res);
  for (const m of seen) out.headers.set(`x-plumblog-${m.toLowerCase()}`, "loaded");
  return out;
};
const wasm = async () => (await load()).default;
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
    const fresh = again && new App(ctx, env);
    console.error(`wasm.${!current ? "replaced" : again ? "rebuilt" : "marked_for_rebuild"} ${what}: the instance was left terminated`);
    if (!again) throw e;
    return call(fresh);
  }
};
const LAZY = { guides: () => import("./guides-api.mjs"), update: () => import("./update-api.mjs"), packages: () => import("./packages-api.mjs"), backup: () => import("./backup-api.mjs"), jobs: () => import("./jobs-api.mjs") };
globalThis.__plumblogLazy = (name, input, bindings, body) => LAZY[name]().then((m) => m.handle(input, bindings, body));

const SECURITY = [
  ["x-content-type-options", "nosniff"],
  ["x-frame-options", "DENY"],
  ["referrer-policy", "strict-origin-when-cross-origin"],
];
const HSTS = "max-age=31536000";
const SCRIPT_SRC = "x-plumblog-script-src";
function secure(res, url, env, req) {
  const csp = res.headers.get("content-security-policy");
  const framed = csp !== null && /(^|;)\s*frame-ancestors\s/i.test(csp);
  const add = SECURITY.filter(([k]) => !res.headers.has(k) && !(framed && k === "x-frame-options"));
  const scriptSrc = res.headers.get(SCRIPT_SRC);
  if (csp === null) add.push(["content-security-policy", "frame-ancestors 'none'; object-src 'none'; base-uri 'self'" + (scriptSrc ? `; ${scriptSrc}` : "")]);
  if (url.protocol === "https:" && !res.headers.has("strict-transport-security")) add.push(["strict-transport-security", HSTS]);
  if (req?.headers.get("origin") === "null" && /^(GET|HEAD)$/.test(req.method) && (url.pathname === "/search" || isLangSearch(url.pathname))) add.push(["access-control-allow-origin", "*"]);
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id === "string") add.push(["x-plumblog-version", id]);
  if (add.length === 0 && scriptSrc === null) return res;
  const out = new Response(res.body, res);
  for (const [k, v] of add) out.headers.set(k, v);
  out.headers.delete(SCRIPT_SRC);
  return out;
}

const MARK = "x-plumblog-entry";
const INTENDED = "x-plumblog-cache-control";

const OWNED = new Set(["page", "tag", "series", "author", "archive", "search", "theme", "plugin", "media", "admin", "api", "healthz"]);
const inLang = (p, rest) => {
  const m = new RegExp(`^/([a-z]{2,3}(?:-[a-z0-9]{2,8})*)/(?:${rest})$`).exec(p);
  return m !== null && !OWNED.has(m[1]);
};
const isLangSearch = (p) => inLang(p, "search");
const isReaderPath = (p) =>
  !(p.startsWith("/api/") || p === "/mcp" || p.startsWith("/media/") || p.startsWith("/_pkg/") || p === "/admin" || p.startsWith("/admin/") || p === "/healthz" || p === "/search" || isLangSearch(p));

const norm = (q) => [...q.replace(/(?:[^\S\ufeff]|\x85)+/g, " ").replace(/^ | $/g, "")].slice(0, 100).join("").replace(/ $/, "");
const searchQ = (req, url) => {
  const p = url.pathname;
  const q = url.searchParams.get("q");
  if (req.headers.has("cookie") || req.headers.has("authorization") || !(p === "/search" || (q !== null && isLangSearch(p)))) return;
  return norm(q ?? "");
};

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
  const headers = new Headers({ "content-type": "text/plain; charset=utf-8" });
  headers.set(MARK, "js");
  return new Response("ok", { headers });
}

const put = (ctx, key, res) => {
  const copy = new Response(res.clone().body, res), cc = res.headers.get("cache-control");
  if (cc) copy.headers.set(INTENDED, cc);
  ctx.waitUntil(caches.default.put(key, copy).catch((e) => console.warn(`entry: cache store failed: ${e}`)));
};

let dueTry = [null, 0];

const sameTag = (inm, etag) => inm !== null && inm.split(",").some((t) => t.trim().replace(/^W\//, "") === etag.replace(/^W\//, ""));

const MEDIA_EDGE_MAX = 10 * 1024 * 1024;
const notModifiedBy = (req, hit) => {
  const etag = hit.headers.get("etag");
  if (etag === null || !sameTag(req.headers.get("if-none-match"), etag)) return null;
  const res = notModified(etag, hit.headers.get(SCRIPT_SRC));
  for (const [k, v] of [["cache-control", hit.headers.get(INTENDED)], ["content-type", hit.headers.get("content-type")]]) if (v) res.headers.set(k, v);
  return res;
};

const notModified = (etag, scriptSrc) => new Response(null, { status: 304, headers: { etag, [MARK]: "js", ...(scriptSrc ? { [SCRIPT_SRC]: scriptSrc } : {}) } });

const staleAt = (json) => {
  const year = Number.parseInt(json, 10);
  return Number.isSafeInteger(year) ? Date.UTC(year, 11, 29, 12) : null;
};
const yearTag = (json, now) => {
  const stale = staleAt(json);
  return stale !== null && now < stale ? "-y" : "";
};

async function cached(req, url, env, ctx, q) {
  const row = await env.DB.prepare("SELECT content_version, theme_package, next_due_at, (SELECT value_json FROM settings WHERE key = 'this_year') AS this_year FROM site WHERE id = 1").first();
  const version = row?.content_version;
  if (!Number.isSafeInteger(version) || version < 0) throw new Error(`content_version is ${JSON.stringify(version)}`);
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
  const page = `/v${version}${tag}${url.pathname}`;
  const cacheKey = `${url.origin}/__page${typeof id === "string" ? `/${id}` : ""}${page}${q === undefined ? "" : `?q=${encodeURIComponent(q)}`}`;
  const hit = await caches.default.match(cacheKey);
  if (hit && hit.status >= 300 && hit.status < 400 && url.search !== "") return null;
  if (!hit) return q !== undefined ? [cacheKey, theme] : typeof id === "string" ? stored(req, env, ctx, `pages/${id}${page}`, cacheKey) : null;
  const etag = hit.headers.get("etag");
  if (etag !== null && sameTag(req.headers.get("if-none-match"), etag)) return notModified(etag, hit.headers.get(SCRIPT_SRC));
  return fromCache(hit);
}

function fromCache(hit) {
  const headers = new Headers();
  for (const [k, v] of hit.headers) if (k !== "x-plumblog-cache" && k !== "server-timing" && k !== INTENDED) headers.set(k, v);
  const cc = hit.headers.get(INTENDED);
  if (cc) headers.set("cache-control", cc);
  headers.set("x-plumblog-cache", "hit");
  headers.set(MARK, "js");
  return new Response(hit.body, { status: hit.status, headers });
}

async function mediaKey(req, url, env) {
  if (req.method !== "GET" || req.headers.has("cookie") || req.headers.has("authorization") || req.headers.has("range")) return null;
  const v = (await env.DB.prepare("SELECT content_version FROM site WHERE id = 1").first())?.content_version;
  if (!Number.isSafeInteger(v) || v < 0) throw new Error(`content_version is ${JSON.stringify(v)}`);
  return `${url.origin}/__media/${env.CF_VERSION_METADATA?.id ?? "-"}/v${v}${url.pathname}`;
}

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

const PLUGINS_DUE =
  "(EXISTS (SELECT 1 FROM plugin_dispatch WHERE hourly_at < ?2 OR (install_next_at > 0 AND install_next_at <= ?1)) " +
  "OR EXISTS (SELECT 1 FROM plugin_pending) " +
  "OR (SELECT plugins FROM plugin_dispatch_key WHERE id = 1) IS NOT " +
  "(coalesce(plugin_packages, '') || '|' || coalesce((SELECT group_concat(id || ':' || enabled) FROM plugins), '')))";

async function due(t, env, c) {
  const m = Math.floor((t % 864e5) / 6e4);
  if (!(m < 190 || m >= 200)) return ["daily"];
  const stats = m >= 20 && m < 90 && hasStatsToken(env);
  const plugins = !!env.JOBS && !(m >= 200 && m < 210);
  const id = env.CF_VERSION_METADATA?.id;
  if (typeof id !== "string") throw new Error("no version id");
  c.n++;
  const r = await env.DB.prepare(
    "SELECT content_version v, theme_package tp, EXISTS (SELECT 1 FROM posts WHERE status = 'scheduled' AND published_at <= ?1) p, " +
      "EXISTS (SELECT 1 FROM webhook_deliveries WHERE next_at_ms <= ?1) d, " +
      "EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1 AND (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.pending,%' " +
      "AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id WHERE c.status = 'pending' AND c.id > w.comment_cursor)) " +
      "OR EXISTS (SELECT 1 FROM mail_state m WHERE m.next_at_ms <= ?1 AND (SELECT value_json FROM settings WHERE key = 'mail_comments') = 'true' " +
      "AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_to') AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_from') " +
      "AND EXISTS (SELECT 1 FROM comments c INDEXED BY comments_pending_id WHERE c.status = 'pending' AND c.id > m.comment_cursor)) " +
      "OR ((SELECT value_json FROM settings WHERE key = 'mail_replies') = 'true' AND EXISTS (SELECT 1 FROM comment_subscriptions INDEXED BY comment_subscriptions_unsent " +
      "WHERE status = 'pending' AND confirm_sent_at IS NULL)) " +
      "OR EXISTS (SELECT 1 FROM comment_subscriptions WHERE status = 'pending' AND created_at < ?1 - 604800000) " +
      "OR (EXISTS (SELECT 1 FROM comment_reply_mail INDEXED BY comment_reply_mail_queued WHERE state = 'queued') " +
      "AND (SELECT count(*) FROM comment_reply_mail INDEXED BY comment_reply_mail_sent WHERE state = 'sent' AND done_at > ?1 - 86400000) < 100) " +
      "OR EXISTS (SELECT 1 FROM comment_events) n, (SELECT value_json FROM settings WHERE key = 'this_year') y, " +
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
  const bucket = env[(env.PLUMBLOG_CONTRACT_TESTS && env.PLUMBLOG_TEST_PAGE_BUCKET) || "MEDIA"];
  c.n++;
  return (await bucket.head(`pages/${id}/.done-v${r.v}${tag}`)) ? [] : ["pages"];
}

function backupDue(t, m, on, bs) {
  const [phase, ok, err] = (bs ?? "").split(" ");
  if (phase === "dump" || phase === "verify") return on ? "run" : "stop";
  const day = Math.floor(t / 864e5), dayOf = (s) => Math.floor(Number(s) / 86400);
  return on && m >= 200 && !(ok && day < dayOf(ok) + 7) && !(err && day <= dayOf(err)) ? "start" : null;
}

let statsMod, statsFailed, pkgMod;
const lib = { norm, isLangSearch, inLang };
const stats = (req, url, env, f) =>
  (env.PLUMBLOG_CONTRACT_TESTS && req.headers.has("x-test-stats-import-fail") ? Promise.reject(new Error("test: import refused")) : (statsMod ??= import("./stats.mjs")))
    .then((m) => m[f](req, url, env, lib), (e) => (statsFailed || ((statsFailed = 1), console.error(`stats.import_failed: ${e}`)), null));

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
  const headers = { location: `https://${origin}${url.pathname}${url.search}`, "cache-control": "public, max-age=86400", [MARK]: "js" };
  return new Response(null, { status: 301, headers });
}

export default class extends WorkerEntrypoint {
  async fetch(req) {
    const url = new URL(req.url);
    const { env, ctx } = this;
    const moved = toOrigin(req, url, env);
    if (moved) return withLoadedMark(secure(moved, url, env), env);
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
        console.error(`stats.hit_failed: ${e}`);
      }
      res ||= new Response(null, { status: 204 });
      res.headers.set(MARK, "js");
      return withLoadedMark(secure(res, url, env), env);
    }
    const out = (res) => {
      if (req.method === "GET" && (res.ok || res.status === 304) && /(feed|rss)\.xml$|feed\.json$/.test(url.pathname)) ctx.waitUntil(stats(req, url, env, "feed"));
      return withLoadedMark(secure(res, url, env, req), env);
    };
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
    const h = res.headers;
    const p = h.get("x-plumblog-package"), t = h.get("x-plumblog-theme");
    if (miss && req.method === "GET" && res.status === 200 && /^public/.test(h.get("cache-control")) && (p ? `-p${p}` : t ? `-t${t}` : "") === miss[1]) put(ctx, miss[0], res);
    if (mkey && res.status === 200 && /^public/.test(h.get("cache-control")) && (n => n > 0 && n <= MEDIA_EDGE_MAX)(Number(h.get("content-length")))) put(ctx, mkey, res);
    return out(res);
  }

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
    if (c.backup) return import("./backup-run.mjs").then((b) => b.backup(this.env, event.scheduledTime, c.n, c.backup), (e) => console.error(`backup.import_failed: ${e}`));
  }
}
