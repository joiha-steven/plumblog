// The JS entry (crates/worker/js/entry.mjs) answers /healthz and page-cache hits before the
// wasm loads. These tests pin it to the Rust side: the same cache key, the same bytes, the
// same ETag, and wasm still serving every miss and every failure. `x-plumblog-entry: js`
// says who answered.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { DatabaseSync } from "node:sqlite";

import { ASSETS_DIR, cacheFile, r2File, seedSample, startWorker, startWorkers } from "./harness.mjs";

const MARK = "x-plumblog-entry";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const get = (w, path, init = {}) => fetch(`${w.url}${path}`, { redirect: "manual", ...init });

/** The response with its body read, so the cache write (waitUntil) has a chance to land. */
async function read(w, path, init) {
  const res = await get(w, path, init);
  return { res, body: await res.text() };
}

/** Polls until the page is a cache hit; the write runs after the response. */
async function hit(w, path) {
  for (let i = 0; i < 30; i++) {
    const r = await read(w, path);
    if (r.res.headers.get("x-plumblog-cache") === "hit") return r;
    await sleep(100);
  }
  assert.fail(`${path} never came from cache`);
}

/** The running version's id (wrangler dev: a new one per start, as per deploy). */
async function versionId(w) {
  const res = await get(w, "/healthz");
  await res.text();
  return res.headers.get("x-plumblog-version");
}

/** Renames Cache API entries from one version id to another, as if they were stored by `to`. */
function moveCacheEntries(w, from, to) {
  const db = new DatabaseSync(cacheFile(w.state));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const n = db.prepare("UPDATE _mf_entries SET key = replace(key, ?, ?) WHERE key LIKE ?").run(`/__page/${from}/`, `/__page/${to}/`, `%/__page/${from}/%`).changes;
    assert.ok(n > 0, `no Cache API entry under ${from}`);
  } finally {
    db.close();
  }
}

/** The first request is a wasm miss; a later one is a hit from the JS entry with the same bytes. */
async function assertMissThenJsHit(w, path) {
  const miss = await read(w, path);
  assert.equal(miss.res.headers.get(MARK), null, `${path}: first request is wasm`);
  assert.equal(miss.res.headers.get("x-plumblog-cache"), "miss", path);
  const h = await hit(w, path);
  assert.equal(h.res.headers.get(MARK), "js", `${path}: hit comes from the entry`);
  assert.equal(h.res.status, miss.res.status, path);
  assert.equal(h.body, miss.body, `${path}: body`);
  for (const name of ["content-type", "cache-control", "etag"]) {
    assert.equal(h.res.headers.get(name), miss.res.headers.get(name), `${path}: ${name}`);
  }
  assert.equal(h.res.headers.get("server-timing"), null, `${path}: a hit reports no render`);
  return h;
}

describe("embedded theme", () => {
  let w;
  before(async () => {
    w = await startWorker();
    await seedSample(w);
  });
  after(async () => {
    await w?.stop();
  });

  test("/healthz is answered by the entry, with the wasm Worker's bytes", async () => {
    const res = await get(w, "/healthz");
    assert.equal(res.status, 200);
    assert.equal(await res.text(), "ok");
    assert.equal(res.headers.get("content-type"), "text/plain; charset=utf-8");
    assert.match(res.headers.get("x-plumblog-version") ?? "", /^[0-9a-f-]{8,}$/i);
    assert.equal(res.headers.get(MARK), "js", "healthz never loads wasm");
  });

  const PATHS = [
    "/",
    "/page/2",
    "/reading-on-screens",
    "/vi/bai-viet-dau-tien",
    "/tag/tools",
    "/vi/tag/life",
    "/feed.xml",
    "/sitemap.xml",
    "/archive/2025",
  ];
  for (const path of PATHS) {
    test(`${path}: wasm miss, then a byte-identical hit from the entry`, async () => {
      await assertMissThenJsHit(w, path);
    });
  }

  test("the Cache API key is <origin>/__page/<version id>/v<content version><path>", async () => {
    const path = "/archive/2025";
    await hit(w, path);
    const id = await versionId(w);
    assert.match(id ?? "", /^[0-9a-f-]{8,}$/i);
    const v = w.query("SELECT content_version FROM site WHERE id = 1")[0].content_version;
    const db = new DatabaseSync(cacheFile(w.state));
    try {
      const keys = db.prepare("SELECT key FROM _mf_entries WHERE key LIKE ?").all(`%${path}`).map((r) => r.key);
      assert.deepEqual(keys, [`${w.url}/__page/${id}/v${v}${path}`]);
    } finally {
      db.close();
    }
  });

  test("the query string is not part of the key", async () => {
    await hit(w, "/reading-on-screens");
    const r = await read(w, "/reading-on-screens?utm_source=x");
    assert.equal(r.res.headers.get(MARK), "js");
    assert.equal(r.res.headers.get("x-plumblog-cache"), "hit");
  });

  test("If-None-Match with the cached ETag gets a 304 from the entry, ETag only", async () => {
    const path = "/reading-on-screens";
    const h = await hit(w, path);
    const etag = h.res.headers.get("etag");
    assert.match(etag, /^W\/"\d+-[\d.]+(-[\w-]+)?"$/);
    const res = await get(w, path, { headers: { "if-none-match": etag } });
    assert.equal(res.status, 304);
    assert.equal(res.headers.get(MARK), "js");
    assert.equal(res.headers.get("etag"), etag);
    assert.equal(await res.text(), "");
    // Only the ETag, as Rust sends: none of the page's own headers.
    for (const name of ["content-type", "cache-control", "x-plumblog-cache", "server-timing"]) {
      assert.equal(res.headers.get(name), null, name);
    }
    // A different ETag is a full response.
    const other = await get(w, path, { headers: { "if-none-match": `"0-0"` } });
    assert.equal(other.status, 200);
    await other.arrayBuffer();
  });

  test("HEAD on a cached page is a hit from the entry with no body", async () => {
    const path = "/tag/tools";
    await hit(w, path);
    const res = await get(w, path, { method: "HEAD" });
    assert.equal(res.status, 200);
    assert.equal(res.headers.get(MARK), "js");
    assert.equal(res.headers.get("x-plumblog-cache"), "hit");
    assert.equal(await res.text(), "");
  });

  test("a content write makes the old ETag stale and the next request a wasm miss", async () => {
    const path = "/reading-on-screens";
    const before = await hit(w, path);
    const old = before.res.headers.get("etag");
    w.exec("UPDATE site SET content_version = content_version + 1");
    const res = await get(w, path, { headers: { "if-none-match": old } });
    assert.equal(res.status, 200, "the old ETag no longer matches");
    assert.equal(res.headers.get(MARK), null);
    assert.equal(res.headers.get("x-plumblog-cache"), "miss");
    assert.notEqual(res.headers.get("etag"), old);
    await res.arrayBuffer();
    const again = await hit(w, path);
    assert.equal(again.res.headers.get(MARK), "js");
    assert.notEqual(again.res.headers.get("etag"), old);
  });

  test("404s are never cached, so never marked", async () => {
    for (const path of ["/no-such-post", "/adminx", "/caf%C3%A9", "/tag/nope"]) {
      for (let i = 0; i < 2; i++) {
        const r = await read(w, path);
        assert.equal(r.res.status, 404, path);
        assert.equal(r.res.headers.get(MARK), null, path);
        await sleep(50);
      }
    }
  });

  test("a reader page's CSP allows exactly its own inline scripts by hash; a cache hit says the same", async () => {
    const hashes = (html) =>
      [...html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/gi)]
        .filter((m) => !/type\s*=\s*["']?(application\/ld\+json)/i.test(m[0].slice(0, m[0].indexOf(">"))) && !/\ssrc\s*=/i.test(m[0].slice(0, m[0].indexOf(">"))))
        .map((m) => `'sha256-${createHash("sha256").update(m[1]).digest("base64")}'`);
    const policy = (res) => /(?:^|; )(script-src [^;]+)/.exec(res.headers.get("content-security-policy") ?? "")?.[1];
    const miss = await read(w, "/?fresh=scriptsrc");
    const p = policy(miss.res);
    assert.ok(p?.startsWith("script-src 'self'"), `miss: ${miss.res.headers.get("content-security-policy")}`);
    const inline = hashes(miss.body);
    assert.ok(inline.length > 0, "the default theme prints an inline script");
    for (const h of inline) assert.ok(p.includes(h), `${h} missing from ${p}`);
    assert.ok(p.includes("'inline-speculation-rules'"), "speculation rules stay allowed");
    const h = await hit(w, "/");
    assert.equal(h.res.headers.get(MARK), "js");
    const again = policy(h.res);
    assert.ok(again?.startsWith("script-src 'self'"), "the cached copy carries the policy");
    for (const x of hashes(h.body)) assert.ok(again.includes(x), `cached: ${x}`);
  });

  test("security headers on wasm answers, cache hits, 304s and 404s; the admin keeps its own", async () => {
    const want = (res, what) => {
      assert.equal(res.headers.get("x-content-type-options"), "nosniff", what);
      assert.equal(res.headers.get("x-frame-options"), "DENY", what);
      assert.equal(res.headers.get("referrer-policy"), "strict-origin-when-cross-origin", what);
      // A page's policy adds a script-src and a frame-src of its own after these (see the next
      // test); the rest has none.
      assert.match(res.headers.get("content-security-policy"), /^frame-ancestors 'none'; object-src 'none'; base-uri 'self'(; script-src [^;]+; frame-src [^;]+)?$/, what);
      assert.equal(res.headers.get("x-plumblog-script-src"), null, `${what}: the carrier header is never sent`);
      // wrangler dev is http: HSTS is for https only.
      assert.equal(res.headers.get("strict-transport-security"), null, what);
    };
    const miss = await read(w, "/page/2?fresh=security");
    want(miss.res, "page");
    const h = await hit(w, "/");
    assert.equal(h.res.headers.get(MARK), "js");
    want(h.res, "cache hit");
    const etag = h.res.headers.get("etag");
    const nm = await get(w, "/", { headers: { "if-none-match": etag } });
    assert.equal(nm.status, 304);
    want(nm, "304");
    const csp = h.res.headers.get("content-security-policy");
    assert.match(csp, /script-src 'self'/);
    assert.equal(nm.headers.get("content-security-policy"), csp, "a 304 carries the page's script policy");
    const nf = await read(w, "/no-such-post");
    assert.equal(nf.res.status, 404);
    want(nf.res, "404");
    const hz = await get(w, "/healthz");
    await hz.text();
    want(hz, "healthz");
    const admin = await get(w, "/admin/");
    await admin.text();
    assert.equal(admin.headers.get("referrer-policy"), "same-origin", "admin's own");
    assert.match(admin.headers.get("content-security-policy") ?? "", /^default-src 'self'; .*frame-ancestors 'none'$/, "admin's own");
    // Its CSP sets frame-ancestors, which decides framing: no X-Frame-Options on top.
    assert.equal(admin.headers.get("x-frame-options"), null);
  });

  test("reader answers name the version that served them: misses, cache hits, 304s, 404s, feeds, search", async () => {
    const id = await versionId(w);
    assert.match(id ?? "", /^[0-9a-f-]{8,}$/i);
    const want = (res, what) => assert.equal(res.headers.get("x-plumblog-version"), id, what);
    const miss = await read(w, "/page/2?fresh=version");
    want(miss.res, "page");
    const h = await hit(w, "/");
    assert.equal(h.res.headers.get(MARK), "js");
    want(h.res, "cache hit");
    const nm = await get(w, "/", { headers: { "if-none-match": h.res.headers.get("etag") } });
    assert.equal(nm.status, 304);
    want(nm, "304");
    for (const path of ["/no-such-post", "/feed.xml", "/search?q=a"]) want((await read(w, path)).res, path);
    want((await hit(w, "/feed.xml")).res, "feed cache hit");
  });

  // Search hits come from the entry since 2026-11-29: search-cache.test.mjs.
  test("admin, API, MCP and writes never come from the entry", async () => {
    await hit(w, "/");
    const reqs = [
      ["/vi/search"],
      ["/admin/"],
      ["/admin"],
      ["/api/v1/site"],
      ["/mcp"],
      ["/", { method: "POST" }],
    ];
    for (const [path, init] of reqs) {
      const res = await get(w, path, init);
      assert.equal(res.headers.get(MARK), null, `${init?.method ?? "GET"} ${path}`);
      await res.arrayBuffer();
    }
  });

  // Proves the fast paths never load wasm: a freshly started isolate (same D1 and cache, so
  // the pages below are already cached) answers /healthz and cached pages with no
  // x-plumblog-wasm marker, then loads wasm on the first miss. A static import of ./index.js
  // would put the marker on every response.
  test("a new isolate answers /healthz and cached pages without loading wasm", async () => {
    const paths = ["/", "/reading-on-screens", "/feed.xml"];
    for (const p of paths) await hit(w, p);
    const oldId = await versionId(w);
    await w.stop({ keepState: true });
    // Same port: the cache key carries the origin.
    w = await startWorker({ state: w.state, port: Number(new URL(w.url).port) });
    // The key carries the version id and a restart is a new version (r2pages.test.mjs proves
    // old entries are then never served); moving them stands in for a new isolate of one version.
    moveCacheEntries(w, oldId, await versionId(w));
    const health = await get(w, "/healthz");
    assert.equal(health.headers.get(MARK), "js");
    assert.equal(health.headers.get("x-plumblog-wasm"), null, "healthz loaded wasm");
    assert.equal(health.headers.get("x-plumblog-stats"), null, "healthz loaded stats.mjs");
    await health.text();
    // The feed comes last: it is the one cache hit that loads the analytics module.
    for (const p of paths) {
      const r = await read(w, p);
      assert.equal(r.res.headers.get(MARK), "js", `${p}: cache survived the restart`);
      assert.equal(r.res.headers.get("x-plumblog-cache"), "hit", p);
      assert.equal(r.res.headers.get("x-plumblog-wasm"), null, `${p} loaded wasm`);
      // The feed imports it after its answer (ctx.waitUntil): checked on a later response.
      if (p !== "/feed.xml") assert.equal(r.res.headers.get("x-plumblog-stats"), null, `${p}: stats.mjs`);
    }
    const miss = await read(w, "/no-such-post");
    assert.equal(miss.res.status, 404);
    assert.equal(miss.res.headers.get("x-plumblog-wasm"), "loaded", "the marker works: a miss loads wasm");
    const after = await get(w, "/healthz");
    assert.equal(after.headers.get("x-plumblog-wasm"), "loaded", "and sticks for the isolate");
    assert.equal(after.headers.get("x-plumblog-stats"), "loaded", "the feed loaded stats.mjs");
    await after.text();
  });

  // The shipped shape (scripts/worker-entry's entry.mjs and stats.mjs, as wrangler runs them):
  // a hit is answered by the imported analytics module, without wasm.
  test("POST /_pb/hit through the shipped entry.mjs and stats.mjs: 204 from JS", async () => {
    const res = await fetch(`${w.url}/_pb/hit`, {
      method: "POST",
      body: JSON.stringify({ k: "v", p: "/reading-on-screens", l: "en" }),
      headers: { "content-type": "text/plain;charset=UTF-8", "sec-fetch-site": "same-origin", origin: w.url, "user-agent": "Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0" },
    });
    assert.equal(res.status, 204);
    assert.equal(res.headers.get(MARK), "js");
    assert.equal(res.headers.get("x-plumblog-stats"), "loaded");
    assert.equal(await res.text(), "");
    assert.doesNotMatch(w.log(), /stats\.(hit_failed|import_failed)/);
  });

  test("a D1 failure in the fast path hands over to wasm, which fails exactly as before", async () => {
    const path = "/reading-on-screens";
    await hit(w, path);
    w.exec("ALTER TABLE site RENAME TO site_gone");
    try {
      const res = await get(w, path);
      await res.text();
      assert.equal(res.status, 500, "the wasm error page, as without the entry");
      assert.equal(res.headers.get(MARK), null);
    } finally {
      w.exec("ALTER TABLE site_gone RENAME TO site");
    }
    // wrangler's log arrives a moment after the response, longer when the machine is busy.
    for (let i = 0; i < 50 && !/entry: cache or R2 fast path failed, wasm takes over/.test(w.log()); i++) await sleep(100);
    assert.match(w.log(), /entry: cache or R2 fast path failed, wasm takes over/);
    assert.equal((await hit(w, path)).res.headers.get(MARK), "js", "recovers once D1 is back");
  });
});

// A pushed theme, as theme.test.mjs builds one: only the cache tag matters here.
describe("pushed theme", () => {
  const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
  const dirs = [];
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
  const spring = join(root, "themes/spring");
  const walk = (d) => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));
  // The spring theme renamed, built as theme.test.mjs builds a pushed theme.json.
  function pushedThemeJson(name) {
    const files = {};
    for (const p of walk(spring).sort()) {
      const rel = relative(spring, p).replaceAll("\\", "/");
      if (/\.(html|css)$/.test(rel) && (!rel.startsWith("assets/") || rel === "assets/fonts/faces.css")) files[rel] = readFileSync(p, "utf8");
    }
    Object.assign(
      files,
      JSON.parse(
        execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", spring], {
          cwd: root,
          encoding: "utf8",
          maxBuffer: 16 * 1024 * 1024,
        }),
      ),
    );
    files["theme.toml.json"] = files["theme.toml.json"].replace('"name":"spring"', `"name":"${name}"`);
    const hash = sha256hex(JSON.stringify(files));
    return { json: JSON.stringify({ api: 2, name, version: "0.2.0", hash, files }), hash };
  }

  function assetsWith(name, json) {
    const dir = mkdtempSync(join(tmpdir(), "plumblog-entry-assets-"));
    dirs.push(dir);
    cpSync(ASSETS_DIR, dir, { recursive: true });
    const at = join(dir, "_theme", name);
    mkdirSync(at, { recursive: true });
    cpSync(join(spring, "assets"), join(at, "assets"), { recursive: true });
    writeFileSync(join(at, "theme.json"), json);
    return dir;
  }

  const workers = {};
  let hash;
  before(async () => {
    const t = pushedThemeJson("paper");
    hash = t.hash;
    const good = assetsWith("paper", t.json);
    const broken = assetsWith("paper", "{not json");
    const setups = {
      tagged: { vars: { PLUMBLOG_THEME: "paper", PLUMBLOG_THEME_TAG: hash.slice(0, 16) }, assets: good },
      untagged: { vars: { PLUMBLOG_THEME: "paper" }, assets: good },
      badtag: { vars: { PLUMBLOG_THEME: "paper", PLUMBLOG_THEME_TAG: hash.slice(0, 16).toUpperCase() }, assets: good },
      broken: { vars: { PLUMBLOG_THEME: "paper", PLUMBLOG_THEME_TAG: hash.slice(0, 16) }, assets: broken },
    };
    // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
    const started = await startWorkers(Object.values(setups));
    Object.keys(setups).forEach((k, i) => (workers[k] = started[i]));
    await Promise.all(Object.values(workers).map(seedSample));
  });
  after(async () => {
    await Promise.all(Object.values(workers).map((w) => w.stop()));
    for (const d of dirs) rmSync(d, { recursive: true, force: true });
  });

  test("with the tag binding, hits come from the entry under the tagged key", async () => {
    const h = await assertMissThenJsHit(workers.tagged, "/reading-on-screens");
    assert.match(h.res.headers.get("etag"), /^W\/"\d+-t[0-9a-f]{16}-[\d.]+(-[\w-]+)?"$/);
    assert.equal(h.res.headers.get("x-plumblog-theme"), hash.slice(0, 16));
    const res = await get(workers.tagged, "/reading-on-screens", { headers: { "if-none-match": h.res.headers.get("etag") } });
    assert.equal(res.status, 304);
    assert.equal(res.headers.get(MARK), "js");
  });

  test("with the tag binding, a miss is stored in R2 under the tagged key and served from it with the theme header", async () => {
    const w = workers.tagged;
    const path = "/tag/tools";
    const miss = await read(w, path);
    assert.equal(miss.res.headers.get("x-plumblog-cache"), "miss");
    const v = w.query("SELECT content_version FROM site WHERE id = 1")[0].content_version;
    const key = `pages/${await versionId(w)}/v${v}-t${hash.slice(0, 16)}${path}`;
    const sql = (file, q, ...args) => {
      const db = new DatabaseSync(file);
      try {
        db.exec("PRAGMA busy_timeout = 5000");
        return db.prepare(q).all(...args);
      } finally {
        db.close();
      }
    };
    let row;
    for (let i = 0; i < 50 && !row; i++) {
      const f = r2File(w.state);
      row = f && sql(f, "SELECT custom_metadata FROM _mf_objects WHERE key = ?", key)[0];
      if (!row) await sleep(100);
    }
    assert.ok(row, `${key} never reached R2`);
    assert.equal(JSON.parse(row.custom_metadata)["x-plumblog-theme"], hash.slice(0, 16));
    // Emptied, as in a data centre that never served it: the entry serves the R2 copy.
    sql(cacheFile(w.state), "DELETE FROM _mf_entries RETURNING key");
    const r = await read(w, path);
    assert.equal(r.res.headers.get("x-plumblog-cache"), "store");
    assert.equal(r.res.headers.get(MARK), "js");
    assert.equal(r.res.headers.get("x-plumblog-theme"), hash.slice(0, 16));
    assert.equal(r.res.headers.get("etag"), miss.res.headers.get("etag"));
    assert.equal(r.body, miss.body);
  });

  for (const k of ["untagged", "badtag"]) {
    test(`${k}: hits still happen, from wasm`, async () => {
      const w = workers[k];
      await read(w, "/");
      const h = await hit(w, "/");
      assert.equal(h.res.status, 200);
      assert.equal(h.res.headers.get(MARK), null);
      assert.equal((await read(w, "/")).res.headers.get(MARK), null);
    });
  }

  test("a broken pushed theme with a tag binding is never served stale: wasm serves, under the default key", async () => {
    const w = workers.broken;
    await read(w, "/");
    const h = await hit(w, "/");
    assert.equal(h.res.headers.get(MARK), null, "the entry looks under -t<tag>, wasm stored under the default key");
    assert.doesNotMatch(h.res.headers.get("etag"), /-t[0-9a-f]{16}-/);
    w.exec("UPDATE site SET content_version = content_version + 1");
    const next = await read(w, "/");
    assert.equal(next.res.headers.get("x-plumblog-cache"), "miss");
    assert.equal(next.res.headers.get(MARK), null);
  });

  // Documented behaviour (ARCHITECTURE, `PLUMBLOG_THEME_TAG`): page keys (Cache API and R2) carry the
  // Worker version id and the theme tag, so a version only reads pages it rendered itself. A new
  // version (here: a restart, which gets a new id) whose theme.json fails to load never serves the
  // earlier version's warm tagged page: wasm renders the default theme, logs it, and the control
  // shows a version with a good theme warming its own keys. (A fresh isolate of the SAME version
  // would find its own warm key and serve it; local runs cannot keep an id across a restart.)
  test("a new version whose theme.json fails to load never reads the earlier version's tagged pages", async () => {
    const t = pushedThemeJson("paper");
    const vars = { PLUMBLOG_THEME: "paper", PLUMBLOG_THEME_TAG: t.hash.slice(0, 16) };
    let w = await startWorker({ vars, assets: assetsWith("paper", t.json) });
    try {
      await seedSample(w);
      await assertMissThenJsHit(w, "/reading-on-screens");
      await w.stop({ keepState: true });
      // Same port: the cache key carries the origin.
      const port = Number(new URL(w.url).port);
      w = await startWorker({ state: w.state, port, vars, assets: assetsWith("paper", "{not json") });
      const res = await get(w, "/reading-on-screens");
      assert.equal(res.status, 200);
      assert.equal(res.headers.get(MARK), null, "wasm answered");
      assert.equal(res.headers.get("x-plumblog-cache"), "miss");
      assert.equal(res.headers.get("x-plumblog-theme"), null, "the default theme, not the pushed one");
      await w.stop({ keepState: true });
      // Control: a version with the good theme starts cold and warms its own tagged keys.
      w = await startWorker({ state: w.state, port, vars, assets: assetsWith("paper", t.json) });
      const h = await assertMissThenJsHit(w, "/reading-on-screens");
      assert.equal(h.res.headers.get("x-plumblog-theme"), t.hash.slice(0, 16));
    } finally {
      await w.stop();
    }
  });
});

// The JS entry alone, against a stand-in for worker-build's index.js: a real CPU kill that leaves
// the instance dead cannot be made on a local Worker (seen on the Free plan, issue #347).
// As the shim does it: the flag is looked at when the next app is constructed, and a rebuild
// moves `instanceId`. `wasm.hold` keeps calls in flight until the test lets them fail.
const STAND_IN = `
  const state = (globalThis.__worker_init_state = { criticalError: false, instanceId: 1 });
  export const wasm = { dead: false, calls: [], builds: 0, error: "Module terminated", hold: null };
  export default class {
    constructor() { if (state.criticalError) { state.criticalError = false; state.instanceId++; wasm.dead = false; wasm.builds++; } }
    async fetch(req) {
      wasm.calls.push(req.method);
      const { dead } = wasm;
      if (wasm.hold) await wasm.hold(new URL(req.url).pathname);
      if (dead) throw new Error(wasm.error);
      return new Response("ok");
    }
  }`;

async function standIn(run) {
  const dir = mkdtempSync(join(tmpdir(), "plumblog-entry-"));
  const source = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "../../crates/worker/js/entry.mjs"), "utf8");
  const stub = "class WorkerEntrypoint { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
  writeFileSync(join(dir, "entry.mjs"), source.replace('import { WorkerEntrypoint } from "cloudflare:workers";', stub));
  cpSync(resolve(dirname(fileURLToPath(import.meta.url)), "../../crates/worker/js/update-cf-token.mjs"), join(dir, "update-cf-token.mjs"));
  writeFileSync(join(dir, "index.js"), STAND_IN);
  const logged = [];
  const { error } = console;
  console.error = (line) => String(line).startsWith("wasm.") && logged.push(String(line).split(":")[0]);
  try {
    const { default: Entry } = await import(join(dir, "entry.mjs"));
    const { wasm } = await import(join(dir, "index.js"));
    const entry = new Entry({ waitUntil() {} }, {});
    const send = (method, path = "/api/auth/params") => entry.fetch(new Request(`https://blog.example${path}`, { method }));
    await run({ wasm, send, logged });
  } finally {
    console.error = error;
    rmSync(dir, { recursive: true, force: true });
  }
}

test("an instance left terminated is rebuilt: a read is answered, a write only the next time", () =>
  standIn(async ({ wasm, send, logged }) => {
    wasm.dead = true;
    assert.equal((await send("GET")).status, 200);
    assert.deepEqual(wasm.calls.splice(0), ["GET", "GET"]);
    assert.deepEqual(logged.splice(0), ["wasm.rebuilt GET /api/auth/params"]);

    wasm.dead = true;
    await assert.rejects(send("POST", "/api/v1/media"), /Module terminated/);
    assert.deepEqual(wasm.calls.splice(0), ["POST"], "a write is never sent twice");
    assert.deepEqual(logged.splice(0), ["wasm.marked_for_rebuild POST /api/v1/media"]);
    assert.equal((await send("POST")).status, 200);

    Object.assign(wasm, { dead: true, error: "boom", builds: 0, calls: [] });
    await assert.rejects(send("GET"), /boom/);
    assert.deepEqual([wasm.calls.length, wasm.builds], [1, 0], "any other failure is left alone");
  }));

test("a late failure from a replaced instance does not reset the new one", () =>
  standIn(async ({ wasm, send, logged }) => {
    const fail = {};
    wasm.hold = (path) => new Promise((done) => (fail[path] ??= done));
    wasm.dead = true;
    const a = send("GET", "/api/a");
    const b = send("GET", "/api/b");
    const flush = () => new Promise((done) => setImmediate(done));
    await flush();
    wasm.hold = null;
    fail["/api/a"]();
    assert.equal((await a).status, 200);
    assert.equal(wasm.builds, 1);
    fail["/api/b"]();
    assert.equal((await b).status, 200);
    await send("GET");
    assert.equal(wasm.builds, 1, "the healthy instance stays");
    assert.deepEqual(logged, ["wasm.rebuilt GET /api/a", "wasm.replaced GET /api/b"]);
  }));
