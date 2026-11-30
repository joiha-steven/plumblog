// The service worker (web/admin/src/sw.ts) and the per-area UI text files (/admin/i18n/<lang>/<area>.js).
// It runs the real sw.ts against a fake Cache Storage and network. It proves: an area file listed
// in a build is precached; a fetch of it goes to the network first, so a key added in a new deploy
// is served on the next load (no hard reload) and the copy is refreshed; the cache of the old
// build, area files included, is deleted when the new build activates; offline it answers from
// the cache. It does not prove the real files are listed or served no-cache: tools/worker-test
// (admin.test.mjs) checks that on the built admin, and scripts/admin-build hashes every file
// under the output (area files too) into BUILD.
import assert from "node:assert/strict";
import { test } from "node:test";
import vm from "node:vm";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const AREA = "/admin/i18n/en/editor.js";
const ASSETS = ["/admin/app.js", "/admin/i18n/en.js", "/admin/i18n/vi.js", AREA, "/admin/i18n/vi/editor.js"];

async function compile(buildId) {
  const out = await build({
    entryPoints: [new URL("web/admin/src/sw.ts", root).pathname],
    bundle: true,
    write: false,
    format: "iife",
    logLevel: "silent",
    define: { BUILD: JSON.stringify(buildId), ASSETS: JSON.stringify(ASSETS) },
  });
  return out.outputFiles[0].text;
}

/** Cache Storage shared by every worker of a test, so one build can replace another's cache. */
function storage() {
  const stores = new Map();
  const open = (name) => {
    if (!stores.has(name)) stores.set(name, new Map());
    const s = stores.get(name);
    return {
      addAll: async (paths) => paths.forEach((p) => s.set(p, new Response(`precached ${p}`))),
      put: async (k, res) => void s.set(k, res),
      match: async (k) => s.get(k)?.clone(),
    };
  };
  return {
    stores,
    caches: { open: async (n) => open(n), keys: async () => [...stores.keys()], delete: async (n) => stores.delete(n) },
  };
}

async function worker(buildId, st, net) {
  const on = {};
  const self = { addEventListener: (t, f) => (on[t] = f), skipWaiting: async () => {}, clients: { claim: async () => {} } };
  vm.runInNewContext(await compile(buildId), { self, caches: st.caches, fetch: net, location: { origin: "https://site.test" }, URL, Response, console });
  const wait = async (type) => {
    let p;
    on[type]({ waitUntil: (x) => (p = x) });
    await p;
  };
  return {
    install: () => wait("install"),
    activate: () => wait("activate"),
    get: async (path) => {
      let p;
      on.fetch({ request: { url: `https://site.test${path}`, method: "GET", mode: "cors" }, respondWith: (x) => (p = x) });
      return p;
    },
  };
}

test("an area file in the build's list is precached at install", async () => {
  const st = storage();
  const w = await worker("b1", st, async () => Response.error());
  await w.install();
  const cache = st.stores.get("plumblog-admin-b1");
  for (const p of [AREA, "/admin/i18n/vi/editor.js", "/admin/i18n/en.js"]) assert.ok(cache.has(p), p);
});

test("a deploy that adds a key: the area file comes from the network, the cache is refreshed, offline serves the new copy", async () => {
  const st = storage();
  const old = await worker("b1", st, async () => Response.error());
  await old.install();
  await old.activate();
  assert.equal(await (await st.caches.open("plumblog-admin-b1")).match(AREA).then((r) => r.text()), `precached ${AREA}`);

  // The new build: its install fills its own cache, its activation drops the old one.
  let online = true;
  const net = async () => {
    if (!online) throw new TypeError("offline");
    return new Response("export default {messages:{new_key:1}}", { status: 200 });
  };
  const fresh = await worker("b2", st, net);
  await fresh.install();
  await fresh.activate();
  assert.deepEqual([...st.stores.keys()], ["plumblog-admin-b2"], "the old build's cache, and its area files, are gone");

  const res = await fresh.get(AREA);
  assert.match(await res.text(), /new_key/, "network first: the new text, not the precached copy");
  online = false;
  assert.match(await (await fresh.get(AREA)).text(), /new_key/, "offline: the refreshed copy");
});

test("offline, an area file that is in the list is served from the cache; one that is not is an error", async () => {
  const st = storage();
  const w = await worker("b1", st, async () => {
    throw new TypeError("offline");
  });
  await w.install();
  assert.equal(await (await w.get(AREA)).text(), `precached ${AREA}`);
  const log = console.error;
  console.error = () => {};
  const missing = await w.get("/admin/i18n/en/unknown.js");
  console.error = log;
  assert.equal(missing.type, "error");
});
