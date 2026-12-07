// One address per site (docs/decisions/2026-12-07-domain-aliases.md): with a custom domain, the
// JS entry answers an alias (www or the apex) and, once the domain served a version, the
// Worker's own workers.dev host with a 301 to the same path and query on the domain. What
// `blog deploy` and other clients call by name is never redirected.
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startWorker } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
// wrangler dev's proxy rewrites Location headers naming the request's host (see edge.test.mjs),
// and a request's URL host is the proxy's: /__raw calls the entry inside the Worker with the URL
// asked for and answers its status and headers as JSON. `env=` drops bindings: `nodev` (the
// domain has not served a version yet, or the owner kept workers.dev), `none` (no domain).
const WRAPPER = `
import Entry from ${JSON.stringify(join(OUT, "entry.mjs"))};
import { WorkerEntrypoint } from "cloudflare:workers";
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    if (u.pathname !== "/__raw") return new Entry(this.ctx, this.env).fetch(req);
    const env = { ...this.env };
    const drop = u.searchParams.get("env");
    if (drop === "nodev" || drop === "none") delete env.PLUMBLOG_DEV_NAME;
    if (drop === "none") delete env.PLUMBLOG_ORIGIN_HOST;
    const res = await new Entry(this.ctx, env).fetch(new Request(u.searchParams.get("url"), { method: u.searchParams.get("method") ?? "GET" }));
    await res.body?.cancel();
    const h = (k) => res.headers.get(k);
    return Response.json({ status: res.status, location: h("location"), cache: h("cache-control"), entry: h("x-plumblog-entry"), hsts: h("strict-transport-security") });
  }
}
`;

const ORIGIN = "blog.example";
const DEV = "plumblog.steven.workers.dev";
let w;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-alias-"));
  const main = join(dir, "alias-wrapper.mjs");
  writeFileSync(main, WRAPPER);
  w = await startWorker({ main, vars: { PLUMBLOG_ORIGIN_HOST: ORIGIN, PLUMBLOG_DEV_NAME: "plumblog" } });
});
after(async () => {
  await w?.stop();
});

/** The entry's own answer to `url`. */
const inside = async (url, { method = "GET", env = "" } = {}) =>
  (await fetch(`${w.url}/__raw?${new URLSearchParams({ url, method, env })}`)).json();

test("an alias answers 301 to the same path and query on the domain", async () => {
  for (const host of [`www.${ORIGIN}`, "old-name.example"]) {
    for (const path of ["/", "/a-post?x=1&y=%20z", "/admin/", "/media/a.jpg", "/feed.xml", "/tag/rust/page/2"]) {
      const r = await inside(`https://${host}${path}`);
      assert.equal(r.status, 301, `${host}${path}`);
      assert.equal(r.location, `https://${ORIGIN}${path}`, `${host}${path}`);
      assert.equal(r.entry, "js", "answered before wasm loads");
      assert.equal(r.cache, "public, max-age=86400", "browsers may learn a later move");
    }
    // HEAD too, and plain http goes straight to the https domain (one hop, not two).
    assert.equal((await inside(`https://${host}/x`, { method: "HEAD" })).status, 301);
    const plain = await inside(`http://${host}/x?q=1`);
    assert.deepEqual([plain.status, plain.location], [301, `https://${ORIGIN}/x?q=1`]);
  }
});

test("the Worker's workers.dev host redirects once bound; previews and other Workers never", async () => {
  assert.deepEqual(
    [(await inside(`https://${DEV}/p?q=1`)).status, (await inside(`https://${DEV}/p?q=1`)).location],
    [301, `https://${ORIGIN}/p?q=1`],
  );
  // Not yet served by the domain, or kept by the owner: workers.dev serves the site.
  assert.equal((await inside(`https://${DEV}/`, { env: "nodev" })).location, null);
  // A version preview (`<id>-<name>.<sub>.workers.dev`) and a lookalike are other hosts.
  for (const host of ["0a1b2c3d-plumblog.steven.workers.dev", "plumblog2.steven.workers.dev", "x.plumblog.steven.workers.dev"]) {
    assert.equal((await inside(`https://${host}/`)).location, null, host);
  }
});

test("the domain itself, local hosts and a site without a domain are answered", async () => {
  for (const url of [`https://${ORIGIN}/healthz`, "http://localhost/healthz", "http://127.0.0.1/healthz", "http://blog.localhost/healthz"]) {
    assert.equal((await inside(url)).status, 200, url);
  }
  assert.equal((await inside(`https://www.${ORIGIN}/healthz`, { env: "none" })).status, 200);
  assert.equal((await inside(`https://${DEV}/healthz`, { env: "none" })).status, 200);
});

test("what deploy and clients call by name is never redirected", async () => {
  for (const host of [`www.${ORIGIN}`, DEV]) {
    // The deploy smoke check (/healthz) and theme fetch (/_theme/) read workers.dev.
    assert.equal((await inside(`https://${host}/healthz`)).status, 200, host);
    for (const path of ["/_theme/paper/theme.json", "/api/v1/site", "/mcp"]) {
      assert.notEqual((await inside(`https://${host}${path}`)).status, 301, `${host}${path}`);
    }
    // Another method keeps its body: a 301 would turn a POST into a GET.
    for (const path of ["/_pb/hit", "/a-post/comments"]) {
      assert.notEqual((await inside(`https://${host}${path}`, { method: "POST" })).status, 301, `${host}${path}`);
    }
  }
});
