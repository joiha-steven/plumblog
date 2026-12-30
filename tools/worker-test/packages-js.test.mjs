// crates/worker/js/packages.mjs, packages-api.mjs and packages-check.mjs on their own (no Worker needed): the rules it shares with Rust
// (crates/model/tests/package-cases.json, which Rust tests read too) and every route against an
// in-memory D1 (node:sqlite, migration 0033) and R2. packages.test.mjs runs the real Worker.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { checkApi, hashInput, sha256 } from "../../crates/worker/js/packages-check.mjs";
import { handle } from "../../crates/worker/js/packages-api.mjs";
import { contentType, isSha256, isVersion, packageId, parseAssetPath, serveAsset } from "../../crates/worker/js/packages.mjs";
import { call, doc, fakeD1, fakeR2, install, lines, putBlob, quiet, sha, stream } from "./package-bench.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const CASES = JSON.parse(readFileSync(resolve(ROOT, "crates/model/tests/package-cases.json"), "utf8"));

test("shared cases: ids, versions, sha256, api ranges and the hash input agree with Rust", async () => {
  for (const s of CASES.ids.valid) assert.ok(packageId(s), s);
  for (const s of CASES.ids.invalid) assert.equal(packageId(s), null, JSON.stringify(s));
  for (const s of CASES.versions.valid) assert.ok(isVersion(s), s);
  for (const s of CASES.versions.invalid) assert.ok(!isVersion(s), JSON.stringify(s));
  for (const s of CASES.sha256.valid) assert.ok(isSha256(s), s);
  for (const s of CASES.sha256.invalid) assert.ok(!isSha256(s), s);
  assert.equal(checkApi(undefined), null);
  for (const v of CASES.api.valid) assert.equal(checkApi(v), null, JSON.stringify(v));
  for (const v of CASES.api.invalid) assert.ok(checkApi(v), JSON.stringify(v));
  // The same code and values as Rust's `Problem` Display (contract.rs).
  assert.equal(checkApi({ min: 2, max: 3 }, "plugin.toml"), 'api.out_of_range file="plugin.toml" min="2" max="3" api="1"');
  assert.equal(checkApi({ min: 3, max: 2 }), 'api.bad_range file="theme.toml" min="3" max="2" api="1"');
  assert.equal(checkApi(1), 'api.malformed file="theme.toml" got="1"');
  for (const c of CASES.asset_paths.valid) {
    const got = parseAssetPath(c.path);
    assert.deepEqual(got && [got.kind, got.docKey, got.file], [c.kind, c.doc_key, c.file], c.path);
  }
  for (const p of CASES.asset_paths.invalid) assert.equal(parseAssetPath(p), null, p);
  for (const [p, t] of CASES.content_types.cases) assert.equal(contentType(p), t, p);
  for (const c of CASES.hash) {
    const input = hashInput(c.files, c.assets);
    assert.equal(new TextDecoder().decode(input), c.input);
    assert.equal(await sha256(input), c.hash);
    assert.equal(sha(Buffer.from(c.input)), c.hash);
  }
});

test("blob_put: stored only when the body hashes to its name, once, under the cap", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [bad] = await quiet(() => call(b, "blob_put", { params: { sha: "F".repeat(64) } }, Buffer.from("x")));
  assert.deepEqual([bad.status, bad.json], [400, { error: "input.invalid", field: "sha" }]);
  const [wrong] = await quiet(() => putBlob(b, "not what the name says", "f".repeat(64)));
  assert.deepEqual([wrong.status, wrong.json], [400, { error: "package.invalid" }]);
  assert.equal(b.MEDIA.objects.size, 0);
  const ok = await call(b, "blob_put", { params: { sha: sha("hello") } }, stream(Buffer.from("hello"), 2));
  assert.equal(ok.status, 204);
  assert.deepEqual(b.MEDIA.objects.get(`packages/blobs/${sha("hello")}`), { bytes: Buffer.from("hello"), type: "application/octet-stream" });
  assert.equal((await putBlob(b, "hello")).status, 204);
  assert.equal(b.MEDIA.puts(), 1, "bytes already stored are not written again");
  const big = Buffer.alloc(26214401);
  const [over, lines] = await quiet(() => call(b, "blob_put", { params: { sha: sha(big) } }, stream(big, 1 << 20)));
  assert.deepEqual([over.status, over.json], [413, { error: "api.body_too_large" }]);
  assert.match(lines.join("\n"), /api.body_too_large: body of \d+ bytes > 26214400/);
});

test("theme_post: refusals store nothing; missing files are named; the bytes are stored as sent", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const files = ["one", "two", "three"];
  const assets = Object.fromEntries(files.map((f) => [`${f}.css`, sha(f)]));
  const refused = [
    doc("1.0.0", { hash: "a".repeat(64) }),
    doc("1.0.0", { id: "test/ink" }),
    doc("1.0.0", { id: "Test/paper" }),
    doc("1.0.0", { api: { min: 2, max: 3 } }),
    doc("1.0.0", { api: null }),
    doc("1.0", {}),
    doc("1.0.0", { api: 3 }),
    Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), doc("1.0.0")]),
    Buffer.from([0xff, 0xfe]),
    doc("1.0.0", { text: "x".repeat(262144) }),
    Buffer.from(doc("1.0.0").toString().replace('"a{}"', '"a{}\\ud800"')),
    doc("1.0.0", { assets: { "../x.css": sha("x") } }),
  ];
  for (const body of refused) {
    const [r] = await quiet(() => install(b, body));
    assert.equal(r.status, 400, body.toString().slice(0, 200));
    assert.equal(r.json.error, "package.invalid");
  }
  const [big] = await quiet(() => install(b, Buffer.alloc(263169, 32)));
  assert.equal(big.status, 413);
  for (const f of files.slice(1)) await putBlob(b, f);
  const missing = await install(b, doc("1.0.0", { assets }));
  assert.deepEqual([missing.status, missing.json], [409, { error: "package.incomplete", missing: [sha("one")] }]);
  assert.deepEqual(b.DB.db.prepare("SELECT * FROM packages").all(), []);
  assert.deepEqual([...b.MEDIA.objects.keys()].filter((k) => !k.startsWith("packages/blobs/")), []);

  await putBlob(b, "one");
  const body = doc("1.0.0", { assets });
  const r = await install(b, body);
  assert.equal(r.status, 201);
  const hash = JSON.parse(body).hash;
  assert.deepEqual({ ...r.json, installed_at: 0 }, { kind: "theme", id: "test/paper", version: "1.0.0", hash, status: "installed", installed_at: 0, signed: false });
  assert.deepEqual(r.log, [{ kind: "theme.changed", subject: `test/paper@1.0.0#${hash.slice(0, 16)}`, fields: [["action", "install"]] }]);
  const stored = b.MEDIA.objects.get(`packages/theme/test/paper/1.0.0-${hash.slice(0, 16)}.json`);
  assert.deepEqual(stored, { bytes: body, type: "application/json" });
  const again = await install(b, body);
  assert.deepEqual([again.status, again.json, again.log], [201, r.json, null]);
  const [changed] = await quiet(() => install(b, doc("1.0.0", { text: "b{}" })));
  assert.deepEqual([changed.status, changed.json], [409, { error: "store.conflict" }]);
});

test("theme_post: a concurrent install of the same version decides by its row", async () => {
  for (const [theirs, want] of [["a{}", 201], ["b{}", 409]]) {
    const b = { DB: fakeD1(), MEDIA: fakeR2() };
    const other = JSON.parse(doc("1.0.0", { text: theirs }));
    // The other install's row lands between this one's check and its insert.
    const prepare = b.DB.prepare;
    b.DB.prepare = (sql) => {
      if (sql.startsWith("INSERT")) {
        b.DB.db.prepare("INSERT INTO packages (kind, id, version, hash, status, installed_at) VALUES ('theme', 'test/paper', '1.0.0', ?, 'installed', 1)").run(other.hash);
        b.DB.prepare = prepare;
      }
      return prepare(sql);
    };
    const [r] = await quiet(() => install(b, doc("1.0.0")));
    assert.equal(r.status, want);
    assert.equal(r.log, null);
    assert.equal(b.DB.db.prepare("SELECT count(*) AS n FROM packages").get().n, 1);
  }
});

test("activate: statuses, site row and content version move together; a repeat changes nothing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [a, bb] = [doc("1.0.0"), doc("2.0.0", { text: "b{}" })];
  for (const d of [a, bb]) assert.equal((await install(b, d)).status, 201);
  const tag = (d) => JSON.parse(d).hash.slice(0, 16);
  const state = () => ({
    site: { ...b.DB.db.prepare("SELECT theme_package, content_version FROM site").get() },
    rows: Object.fromEntries(b.DB.db.prepare("SELECT version, status FROM packages ORDER BY version").all().map((r) => [r.version, r.status])),
  });
  const act = (j) => call(b, "activate", { json: j });

  const r = await act({ id: "test/paper", version: "1.0.0" });
  assert.equal(r.status, 200);
  const listed = r.json.packages.map((p) => [p.version, p.status]).sort();
  assert.deepEqual(listed, [["1.0.0", "active"], ["2.0.0", "installed"]]);
  assert.deepEqual(r.log, [{ kind: "theme.changed", subject: `test/paper@1.0.0#${tag(a)}`, fields: [["action", "activate"]] }]);
  assert.deepEqual(state(), { site: { theme_package: `test/paper@1.0.0#${tag(a)}`, content_version: 1 }, rows: { "1.0.0": "active", "2.0.0": "installed" } });
  await act({ id: "test/paper", version: "1.0.0" });
  assert.equal(state().site.content_version, 1, "a repeat changes nothing");
  await act({ id: "test/paper", version: "2.0.0", default: false });
  assert.deepEqual(state(), { site: { theme_package: `test/paper@2.0.0#${tag(bb)}`, content_version: 2 }, rows: { "1.0.0": "previous", "2.0.0": "active" } });
  await act({ id: "test/paper", version: "1.0.0" });
  assert.deepEqual(state(), { site: { theme_package: `test/paper@1.0.0#${tag(a)}`, content_version: 3 }, rows: { "1.0.0": "active", "2.0.0": "previous" } });
  const d = await act({ default: true });
  assert.equal(d.log[0].subject, "default");
  assert.deepEqual(state(), { site: { theme_package: null, content_version: 4 }, rows: { "1.0.0": "previous", "2.0.0": "installed" } });
  await act({ default: true });
  assert.equal(state().site.content_version, 4);

  const [gone] = await quiet(() => act({ id: "test/paper", version: "9.0.0" }));
  assert.deepEqual([gone.status, gone.json], [404, { error: "store.not_found" }]);
  for (const j of [{}, { id: "test/paper" }, { default: true, id: "test/paper" }, { default: true, id: "test/paper", version: "1.0.0" }, { default: false }]) {
    const [bad] = await quiet(() => act(j));
    assert.deepEqual([bad.status, bad.json], [400, { error: "input.invalid", field: "id" }], JSON.stringify(j));
  }
  assert.equal(state().site.content_version, 4);
});

test("update_revert: back to the replaced version only while the site still names the failing update", async () => {
  const docs = [doc("1.0.0"), doc("2.0.0", { text: "b{}" }), doc("3.0.0", { text: "c{}" }), doc("0.9.0", { text: "d{}" })];
  const ref = (i) => `test/paper@${JSON.parse(docs[i]).version}#${JSON.parse(docs[i]).hash.slice(0, 16)}`;
  /**
   * 0.9.0 and then 1.0.0 were active (0.9.0 the rollback version), the update 2.0.0 became active (1.0.0 previous,
   * 0.9.0 pushed out to installed); 3.0.0 is installed. `old` is what the wasm passes back: the version the update pushed out.
   */
  async function updated({ withOld = true } = {}) {
    const b = { DB: fakeD1(), MEDIA: fakeR2() };
    for (const d of docs) assert.equal((await install(b, d)).status, 201);
    for (const v of ["0.9.0", "1.0.0", "2.0.0"]) assert.equal((await call(b, "activate", { json: { id: "test/paper", version: v } })).status, 200);
    const state = () => ({
      site: { ...b.DB.db.prepare("SELECT theme_package, content_version FROM site").get() },
      rows: Object.fromEntries(b.DB.db.prepare("SELECT version, status FROM packages ORDER BY version").all().map((r) => [r.version, r.status])),
    });
    const old = withOld ? { pushed_id: "test/paper", pushed_version: "0.9.0" } : {};
    const revert = () => handle({ route: "update_revert", params: {}, json: { id: "test/paper", from: "1.0.0", failing: ref(1), ...old } }, b);
    return { b, state, revert };
  }

  const s = await updated();
  const done = await s.revert();
  assert.equal(done.reverted, true);
  // The broken 2.0.0 is plain `installed`, and the rollback slot holds what it held before the update (0.9.0).
  const rows = { "0.9.0": "previous", "1.0.0": "active", "2.0.0": "installed", "3.0.0": "installed" };
  assert.deepEqual(done.body.packages.map((p) => [p.version, p.status]).sort(), Object.entries(rows));
  assert.deepEqual(s.state(), { site: { theme_package: ref(0), content_version: 4 }, rows });
  const again = await s.revert();
  assert.equal(again.reverted, false, "a repeat changes nothing");
  assert.deepEqual(s.state(), { site: { theme_package: ref(0), content_version: 4 }, rows });
  // The broken version can be removed again (it is no one's rollback version).
  assert.equal((await call(s.b, "remove", { params: { kind: "theme", author: "test", name: "paper", version: "2.0.0" } })).status, 200);

  // No rollback version before the update: none after the revert either.
  const n = await updated({ withOld: false });
  assert.equal((await n.revert()).reverted, true);
  assert.deepEqual(n.state().rows, { "0.9.0": "installed", "1.0.0": "active", "2.0.0": "installed", "3.0.0": "installed" });

  // The owner switched to 3.0.0 between the update and its revert: their choice stands, nothing moves.
  const o = await updated();
  assert.equal((await call(o.b, "activate", { json: { id: "test/paper", version: "3.0.0" } })).status, 200);
  const before = o.state();
  const skipped = await o.revert();
  assert.equal(skipped.reverted, false);
  assert.deepEqual(o.state(), before);
  assert.equal(before.site.theme_package, ref(2));

  const gone = await handle({ route: "update_revert", params: {}, json: { id: "test/paper", from: "9.0.0", failing: ref(1) } }, o.b);
  assert.equal(gone.error, "package.revert_failed");
  assert.deepEqual(o.state(), before);
});

test("list: every row in order; an unknown route or a D1 failure is a logged 500", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  assert.deepEqual(await call(b, "list"), { status: 200, json: { theme_api: { min: 2, max: 3 }, packages: [] }, log: null });
  await install(b, doc("1.0.0"));
  await install(b, doc("1.1.0", { text: "c{}" }));
  const l = await call(b, "list");
  assert.deepEqual(l.json.packages.map((p) => Object.keys(p).join()), ["kind,id,version,hash,status,installed_at,signed", "kind,id,version,hash,status,installed_at,signed"]);
  const [unknown, lines] = await quiet(() => call(b, "nope"));
  assert.deepEqual([unknown.status, unknown.json], [500, { error: "internal" }]);
  const broken = { DB: { prepare: () => ({ bind: () => ({ all: async () => { throw new Error("D1 down"); } }) }) }, MEDIA: fakeR2() };
  const [down, more] = await quiet(() => call(broken, "list"));
  assert.deepEqual([down.status, down.json], [500, { error: "store.failed" }]);
  assert.match([...lines, ...more].join("\n"), /internal: packages: unknown route[\s\S]*store\.failed: packages: D1 down/);
});

test("serveAsset: listed files only, the same headers as before plus CORS for the opaque preview frame, from the edge cache once seen", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const css = "body{}";
  await putBlob(b, css);
  const body = doc("1.0.0", { assets: { "fonts/a b.css": sha(css) } });
  assert.equal((await install(b, body)).status, 201);
  const h16 = JSON.parse(body).hash.slice(0, 16);
  const store = new Map();
  const waits = [];
  globalThis.caches = { default: { match: async (k) => store.get(k)?.clone(), put: async (k, r) => void store.set(k, new Response(await r.arrayBuffer(), r)) } };
  const ctx = { waitUntil: (p) => waits.push(p) };
  const env = { MEDIA: b.MEDIA };
  const fetchAsset = async (path, headers = {}, method = "GET") => {
    const url = new URL(`https://blog.test/_pkg/theme/test/paper/${path}?v=1`);
    const r = await serveAsset(new Request(url, { method, headers }), url, env, ctx);
    await Promise.all(waits.splice(0));
    return r;
  };
  try {
    const r = await fetchAsset(`1.0.0-${h16}/fonts/a%20b.css`);
    assert.equal(r.status, 200);
    assert.equal(await r.text(), css);
    assert.deepEqual(Object.fromEntries(r.headers), {
      // Public files: the editor's preview frame has an opaque origin and fetches fonts with `Origin: null`.
      "access-control-allow-origin": "*",
      "cache-control": "public, max-age=31536000, immutable",
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; sandbox",
      "content-type": "text/css",
      etag: `"${sha(css)}"`,
      "x-content-type-options": "nosniff",
    });
    assert.deepEqual([...store.keys()], [`https://blog.test/_pkg/theme/test/paper/1.0.0-${h16}/fonts/a%20b.css`], "keyed without the query");
    const reads = b.MEDIA.gets.length;
    const again = await fetchAsset(`1.0.0-${h16}/fonts/a%20b.css`);
    assert.deepEqual([again.status, await again.text(), b.MEDIA.gets.length], [200, css, reads], "a cache hit reads nothing from R2");
    const cond = await fetchAsset(`1.0.0-${h16}/fonts/a%20b.css`, { "if-none-match": `"${sha(css)}"` });
    assert.equal(cond.status, 304);
    const head = await fetchAsset(`1.0.0-${h16}/fonts/a%20b.css`, {}, "HEAD");
    assert.deepEqual([head.status, head.body], [200, null]);
    for (const p of [`1.0.0-${h16}/other.css`, `1.0.0-${h16}/theme.toml.json`, `1.0.0-${h16}/%2e%2e/fonts/a%20b.css`, `1.0.0-${"0".repeat(16)}/fonts/a%20b.css`, `2.0.0-${h16}/fonts/a%20b.css`]) {
      assert.equal((await fetchAsset(p)).status, 404, p);
    }
    // The document is read once per isolate, not once per file (two of these were missing).
    assert.equal(b.MEDIA.gets.filter((k) => k.startsWith("packages/theme/")).length, 3, b.MEDIA.gets.join());
  } finally {
    delete globalThis.caches;
  }
});

test("serveAsset: a file cached before the CORS header existed comes back with it", async () => {
  const h16 = "0123456789abcdef";
  const key = `https://blog.test/_pkg/theme/test/paper/1.0.0-${h16}/a.css`;
  const old = new Response("a{}", { headers: { "content-type": "text/css", etag: '"x"', "cache-control": "max-age=60" } });
  globalThis.caches = { default: { match: async (k) => (k === key ? old.clone() : undefined), put: async () => {} } };
  try {
    const url = new URL(key);
    const res = await serveAsset(new Request(url), url, { MEDIA: fakeR2() }, { waitUntil() {} });
    assert.equal(res.status, 200);
    assert.equal(res.headers.get("access-control-allow-origin"), "*");
    assert.equal(res.headers.get("cache-control"), "public, max-age=31536000, immutable");
  } finally {
    delete globalThis.caches;
  }
});

test("serveAsset: a plugin's files are served like a theme's, never one kind under the other's path", async () => {
  const MEDIA = fakeR2();
  const css = "p{}";
  const hash = sha("plugin doc");
  const h16 = hash.slice(0, 16);
  await MEDIA.put(`packages/blobs/${sha(css)}`, css);
  await MEDIA.put(`packages/plugin/test/ga/1.0.0-${h16}.json`, JSON.stringify({ kind: "plugin", hash, assets: { "a.css": sha(css) } }));
  const get = async (kind, path) => {
    const url = new URL(`https://blog.test/_pkg/${kind}/test/ga/${path}`);
    return serveAsset(new Request(url), url, { MEDIA }, { waitUntil() {} });
  };
  const ok = await get("plugin", `1.0.0-${h16}/a.css`);
  assert.deepEqual([ok.status, await ok.text(), ok.headers.get("x-content-type-options"), ok.headers.get("etag")], [200, css, "nosniff", `"${sha(css)}"`]);
  assert.equal((await get("plugin", `1.0.0-${h16}/b.css`)).status, 404, "unlisted file");
  assert.equal((await get("theme", `1.0.0-${h16}/a.css`)).status, 404, "a plugin's hash under the theme path");
  assert.equal((await get("widget", `1.0.0-${h16}/a.css`)).status, 404);
});

test("the asset path never loads the admin code", () => {
  const assets = readFileSync(resolve(ROOT, "crates/worker/js/packages.mjs"), "utf8");
  assert.doesNotMatch(assets, /^\s*import\b/m, "packages.mjs imports nothing");
  const api = readFileSync(resolve(ROOT, "crates/worker/js/packages-api.mjs"), "utf8");
  assert.match(api, /^import \{[^}]*\} from "\.\/packages\.mjs";$/m);
});

test("remove: a failed file delete keeps the row removed, is logged, and an older leftover goes on a later remove", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [css, css3] = [Buffer.from("x{}"), Buffer.from("y{}")];
  for (const c of [css, css3]) assert.equal((await putBlob(b, c)).status, 204);
  const docs = [doc("1.0.0", { assets: { "x.css": sha(css) } }), doc("2.0.0", { text: "b{}" }), doc("3.0.0", { assets: { "y.css": sha(css3) } })];
  for (const d of docs) assert.equal((await install(b, d)).status, 201);
  assert.equal((await call(b, "activate", { json: { id: "test/paper", version: "2.0.0" } })).status, 200);
  const blobKey = (c) => `packages/blobs/${sha(c)}`;
  const del = b.MEDIA.delete;
  b.MEDIA.delete = async (k) => {
    if ([k].flat().some((x) => x.startsWith("packages/blobs/"))) throw new Error("R2 down");
    return del(k);
  };
  const warned = [];
  const warn = console.warn;
  console.warn = (s) => warned.push(String(s));
  const rm = (v) => call(b, "remove", { params: { kind: "theme", author: "test", name: "paper", version: v } });
  try {
    const r = await rm("1.0.0");
    assert.equal(r.status, 200, JSON.stringify(r.json));
    assert.deepEqual(r.json.packages.map((p) => p.version).sort(), ["2.0.0", "3.0.0"], "the row stays removed");
    assert.deepEqual(r.log[0].fields, [["action", "remove"], ["left", "files"]], "the system log says files may be left");
    assert.ok(warned.some((s) => s.startsWith("package.blob_orphan") && s.includes(sha(css))), warned.join("\n"));
    assert.ok(b.MEDIA.objects.has(blobKey(css)), "the file is still there");

    // Later: R2 is back and the leftover is over an hour old; the next remove takes it with its own.
    b.MEDIA.delete = del;
    const list = b.MEDIA.list;
    b.MEDIA.list = async (o) => {
      const r = await list(o);
      return { ...r, objects: r.objects.map((x) => ({ ...x, uploaded: new Date(0) })) };
    };
    const r2 = await rm("3.0.0");
    assert.equal(r2.status, 200, JSON.stringify(r2.json));
    assert.deepEqual(r2.log[0].fields, [["action", "remove"]]);
    assert.ok(!b.MEDIA.objects.has(blobKey(css)), "the earlier leftover is deleted");
    assert.ok(!b.MEDIA.objects.has(blobKey(css3)), "and this version's own file");
  } finally {
    console.warn = warn;
  }
});
