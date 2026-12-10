// What a reader gets at the edge (audit 2026-12-03): plain http goes to https, cached pages keep
// their intended Cache-Control, reader pages carry a CSP that blocks plugins and <base>, and
// static files carry nosniff and HSTS from `_headers`.
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import { seedSample, startWorker } from "./harness.mjs";
import { withCache } from "./r2.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
// wrangler dev's proxy rewrites every response header URL naming the request's host to the URL
// the client used (ProxyWorker rewriteUrlRelatedHeaders), so an https Location comes back as
// http. /__edge/raw calls the entry inside the Worker and answers its status and Location as
// JSON, which the proxy leaves alone.
const WRAPPER = `
import Entry from ${JSON.stringify(join(OUT, "entry.mjs"))};
import { WorkerEntrypoint } from "cloudflare:workers";
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    // x-test-wasm: a theme binding the entry cannot read sends the request on to wasm, which
    // then does its own cache lookup (and reads the same binding as the default theme).
    const env = req.headers.has("x-test-wasm") ? { ...this.env, PLUMBLOG_THEME: 7 } : this.env;
    if (u.pathname !== "/__edge/raw") return new Entry(this.ctx, env).fetch(req);
    const res = await new Entry(this.ctx, this.env).fetch(new Request(u.searchParams.get("url"), { method: u.searchParams.get("method") ?? "GET" }));
    return Response.json({ status: res.status, location: res.headers.get("location") });
  }
  scheduled(e) {
    return new Entry(this.ctx, this.env).scheduled(e);
  }
}
`;

let w;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-edge-"));
  const main = join(dir, "edge-wrapper.mjs");
  writeFileSync(main, WRAPPER);
  w = await startWorker({ main });
  await seedSample(w);
});
/** The entry's own answer to `url` (no proxy in between): `{ status, location }`. */
const inside = async (url, method = "GET") => (await fetch(`${w.url}/__edge/raw?${new URLSearchParams({ url, method })}`)).json();
after(async () => {
  await w?.stop();
});

/** One raw request with a chosen Host header (fetch cannot set it). */
function raw(path, { host, method = "GET" } = {}) {
  const { hostname, port } = new URL(w.url);
  return new Promise((ok, fail) => {
    const req = request({ hostname, port, path, method, headers: { host } }, (res) => {
      res.resume();
      res.on("end", () => ok(res));
    });
    req.on("error", fail);
    req.end();
  });
}

test("plain http to a public host answers 301 to https, the path and query kept", async () => {
  for (const path of ["/admin/", "/", "/a-post?x=1", "/healthz"]) {
    assert.deepEqual(await inside(`http://blog.example${path}`), { status: 301, location: `https://blog.example${path}` }, path);
    // Through wrangler dev's proxy too: the redirect is what a real http request gets.
    const res = await raw(path, { host: "blog.example" });
    assert.equal(res.statusCode, 301, path);
    assert.equal(res.headers["x-plumblog-entry"], "js", path);
  }
  // Cloudflare's other http ports have no TLS: https is always the default port.
  for (const port of [8080, 8880, 2052, 2082, 2086, 2095]) {
    assert.deepEqual(await inside(`http://blog.example:${port}/x?y=1`), { status: 301, location: "https://blog.example/x?y=1" }, `${port}`);
  }
});

test("plain http with another method answers 308, so the method is kept", async () => {
  assert.deepEqual(await inside("http://blog.example/api/v1/posts", "POST"), { status: 308, location: "https://blog.example/api/v1/posts" });
  assert.equal((await raw("/api/v1/posts", { host: "blog.example", method: "POST" })).statusCode, 308);
});

test("https is answered, not redirected", async () => {
  assert.deepEqual(await inside("https://blog.example/healthz"), { status: 200, location: null });
});

test("local hosts stay on http (wrangler dev has no TLS)", async () => {
  for (const host of ["localhost", "127.0.0.1", "[::1]", "blog.localhost"]) {
    const res = await raw("/healthz", { host });
    assert.equal(res.statusCode, 200, host);
  }
});

test("reader pages: a CSP that blocks plugins and <base>, framing denied, scripts limited to the page's own", async () => {
  const res = await fetch(`${w.url}/`);
  await res.text();
  assert.equal(res.status, 200);
  const csp = res.headers.get("content-security-policy");
  assert.match(csp, /^frame-ancestors 'none'; object-src 'none'; base-uri 'self'; script-src 'self' /);
  assert.doesNotMatch(csp, /unsafe/);
});

test("static files: nosniff and HSTS from _headers, their own Cache-Control kept", async () => {
  for (const [path, cc] of [
    ["/admin/app.js", "no-cache"],
    ["/admin/sw.js", "no-cache"],
  ]) {
    const res = await fetch(`${w.url}${path}`);
    await res.arrayBuffer();
    assert.equal(res.status, 200, path);
    assert.equal(res.headers.get("x-content-type-options"), "nosniff", path);
    assert.equal(res.headers.get("strict-transport-security"), "max-age=31536000", path);
    assert.equal(res.headers.get("cache-control"), cc, path);
  }
});

/**
 * Rewrites the Cache-Control of every stored copy whose key ends in `suffix` the way Cloudflare
 * answers a Cache API match (the zone's Browser Cache TTL, 4 h on the demo); returns how many.
 */
function edgeRewrite(suffix) {
  return withCache(w, (db) => {
    const rows = db.prepare("SELECT key, metadata FROM _mf_entries").all().filter((r) => r.key.endsWith(suffix));
    for (const r of rows) {
      const m = JSON.parse(r.metadata);
      m.headers = m.headers.map(([k, v]) => [k, k.toLowerCase() === "cache-control" ? v.replace(/max-age=0\b/, "max-age=14400") : v]);
      db.prepare("UPDATE _mf_entries SET metadata = ? WHERE key = ?").run(JSON.stringify(m), r.key);
    }
    return rows.length;
  });
}

for (const [name, path, headers] of [
  ["entry.mjs", "/", {}],
  ["wasm", "/reading-on-screens", { "x-test-wasm": "1" }],
]) test(`a cached page keeps the Cache-Control its first answer had (hit answered by ${name})`, async () => {
  const first = await fetch(`${w.url}${path}`, { headers });
  await first.text();
  assert.equal(first.status, 200);
  const intended = first.headers.get("cache-control");
  assert.match(intended, /max-age=0, must-revalidate/);
  let n = 0;
  for (let i = 0; i < 50 && n === 0; i++) {
    await sleep(100);
    n = edgeRewrite(path);
  }
  assert.ok(n > 0, "the page reached the Cache API");
  const again = await fetch(`${w.url}${path}`, { headers });
  await again.text();
  assert.equal(again.headers.get("x-plumblog-cache"), "hit");
  assert.equal(again.headers.get("x-plumblog-entry"), name === "wasm" ? null : "js", "answered by the side under test");
  assert.equal(again.headers.get("cache-control"), intended);
  assert.equal(again.headers.get("x-plumblog-cache-control"), null, "the stored copy's header stays inside");
});
