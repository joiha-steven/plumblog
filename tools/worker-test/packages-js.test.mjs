// crates/worker/js/packages.mjs, packages-api.mjs and packages-check.mjs on their own (no Worker needed): the rules it shares with Rust
// (crates/model/tests/package-cases.json, which Rust tests read too) and every route against an
// in-memory D1 (node:sqlite, migration 0033) and R2. packages.test.mjs runs the real Worker.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { handle } from "../../crates/worker/js/packages-api.mjs";
import { checkApi, hashInput, sha256 } from "../../crates/worker/js/packages-check.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { contentType, isSha256, isVersion, packageId, parseAssetPath, serveAsset } from "../../crates/worker/js/packages.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const CASES = JSON.parse(readFileSync(resolve(ROOT, "crates/model/tests/package-cases.json"), "utf8"));
const sha = (b) => createHash("sha256").update(b).digest("hex");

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

/** D1 as the Worker sees it, over node:sqlite with migrations 0033 and 0036. */
function fakeD1() {
  const db = new DatabaseSync(":memory:");
  db.exec("CREATE TABLE site (id INTEGER PRIMARY KEY, content_version INTEGER NOT NULL DEFAULT 0); INSERT INTO site (id) VALUES (1);");
  db.exec(readFileSync(resolve(ROOT, "migrations/0033_packages.sql"), "utf8"));
  db.exec(readFileSync(resolve(ROOT, "migrations/0036_package_keys.sql"), "utf8"));
  const stmt = (sql, args = []) => ({
    bind: (...a) => stmt(sql, a),
    all: async () => ({ results: db.prepare(sql).all(...args) }),
    run: async () => ({ meta: { changes: Number(db.prepare(sql).run(...args).changes) } }),
  });
  return {
    db,
    prepare: (sql) => stmt(sql),
    batch: async (stmts) => {
      db.exec("BEGIN");
      try {
        const out = [];
        for (const s of stmts) out.push(await s.run());
        db.exec("COMMIT");
        return out;
      } catch (e) {
        db.exec("ROLLBACK");
        throw e;
      }
    },
  };
}

/** R2 as a map; `page` keys per list call, to walk the cursor. */
function fakeR2(page = 2) {
  const objects = new Map();
  let puts = 0;
  return {
    objects,
    puts: () => puts,
    gets: [],
    head: async (k) => (objects.has(k) ? { key: k } : null),
    async get(k) {
      this.gets.push(k);
      const o = objects.get(k);
      return o ? { size: o.bytes.length, text: async () => o.bytes.toString(), body: new Blob([o.bytes]).stream() } : null;
    },
    put: async (k, bytes, opts) => {
      puts++;
      objects.set(k, { bytes: Buffer.from(bytes), type: opts?.httpMetadata?.contentType });
    },
    delete: async (k) => {
      objects.delete(k);
    },
    list: async ({ prefix, cursor }) => {
      const keys = [...objects.keys()].filter((k) => k.startsWith(prefix)).sort();
      const from = cursor ? Number(cursor) : 0;
      const truncated = from + page < keys.length;
      return { objects: keys.slice(from, from + page).map((key) => ({ key })), truncated, cursor: truncated ? String(from + page) : undefined };
    },
  };
}

// What crates/worker/src/lazy_js.rs `answer` makes of a module's answer: the route's success
// status, or the error code's status (crates/worker/src/api/mod.rs) with `field` and `extra`.
const OK = { list: 200, blob_put: 204, theme_post: 201, zip_post: 201, activate: 200 };
const STATUS = { "input.invalid": 400, "package.invalid": 400, "store.not_found": 404, "store.conflict": 409, "package.incomplete": 409, "package.key_changed": 409, "api.body_too_large": 413, "store.failed": 500, internal: 500 };
const call = async (b, route, extra = {}, body) => {
  const out = await handle({ route, params: {}, ...extra }, b, body);
  assert.equal(typeof out, "object");
  if (out.error === undefined) {
    assert.deepEqual(Object.keys(out).filter((k) => k !== "body" && k !== "logs"), [], "an answer has body and logs only");
    return { status: OK[route], json: out.body, log: out.logs ?? null };
  }
  assert.ok(out.error in STATUS && typeof out.detail === "string" && out.body === undefined, JSON.stringify(out));
  lines.push(`${out.error}: ${out.detail}`);
  return { status: STATUS[out.error], json: { error: out.error, ...(out.field === undefined ? {} : { field: out.field }), ...out.extra }, log: out.logs ?? null };
};
// Error details, as the wasm would log them.
const lines = [];
const quiet = async (f) => {
  lines.length = 0;
  return [await f(), [...lines]];
};
const putBlob = (b, bytes, s = sha(bytes)) => call(b, "blob_put", { params: { sha: s } }, Buffer.from(bytes));

/** A theme document `test/paper` at `version` with `assets` (`api: null`: none), its hash right unless `hash` is given. */
function doc(version, { assets = {}, api = { min: 1, max: 1 }, text = "a{}", ...over } = {}) {
  const manifest = { name: "paper", id: "test/paper", version, ...(api === null ? {} : { api }) };
  const files = { "theme.toml.json": JSON.stringify(manifest), "style.css": text };
  const d = { id: "test/paper", api: 2, name: "paper", version, files, assets };
  d.hash = sha(hashInput(files, assets));
  return Buffer.from(JSON.stringify({ ...d, ...over }));
}
const install = (b, bytes) => call(b, "theme_post", {}, bytes);
const stream = (bytes, chunk = 1000) =>
  new ReadableStream({
    start(c) {
      for (let i = 0; i < bytes.length; i += chunk) c.enqueue(new Uint8Array(bytes.subarray(i, i + chunk)));
      c.close();
    },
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

test("list: every row in order; an unknown route or a D1 failure is a logged 500", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  assert.deepEqual(await call(b, "list"), { status: 200, json: { packages: [] }, log: null });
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

test("serveAsset: listed files only, the same headers as before, from the edge cache once seen", async () => {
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

// --- Package zips (#456 step B) -----------------------------------------------------------

/** What crates/worker/src/api/v1/packages.rs `zip` does: zip_open on the stream, then zip_post
 * with the document and signer it answered (`between` runs in the gap, as a concurrent request could). */
async function zipInstall(b, zip, between = async () => {}) {
  const open = await handle({ route: "zip_open", params: {} }, b, stream(zip));
  if (open.error !== undefined) {
    lines.push(`${open.error}: ${open.detail}`);
    return { status: STATUS[open.error], json: { error: open.error, ...open.extra } };
  }
  assert.deepEqual(Object.keys(open).sort(), ["document", "signer"]);
  await between();
  return call(b, "zip_post", { json: { signer: open.signer } }, Buffer.from(open.document));
}
const CSS = [Buffer.from("b{}"), Buffer.from("c{}"), Buffer.from("d{}")];
const themeZip = (version, key, css = CSS[0], tamper) => packageZip(doc(version, { assets: { "m.css": sha(css) } }), [css], key, tamper);
const notBlobs = (b) => [...b.MEDIA.objects.keys()].filter((k) => !k.startsWith("packages/blobs/")).sort();
const keys = (b) => b.DB.db.prepare("SELECT kind, id, public_key FROM package_keys").all().map((r) => ({ ...r }));
const versions = (b) => b.DB.db.prepare("SELECT version, signed FROM packages ORDER BY version").all().map((r) => [r.version, r.signed]);

test("zip: a signed zip pins its key; another key, no key or the document route is refused and stores nothing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [mine, theirs] = [minisignKey(), minisignKey()];
  const first = await zipInstall(b, themeZip("1.0.0", mine));
  assert.equal(first.status, 201, JSON.stringify(first.json));
  assert.equal(first.json.signed, true);
  assert.deepEqual(keys(b), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
  assert.ok(b.MEDIA.objects.has(`packages/blobs/${sha(CSS[0])}`));
  const stored = [...b.MEDIA.objects.keys()].sort();
  for (const [what, zip] of [["another key", themeZip("1.0.1", theirs, CSS[1])], ["no key", themeZip("1.0.1", null, CSS[1])]]) {
    const [r, log] = await quiet(() => zipInstall(b, zip));
    assert.deepEqual([r.status, r.json], [409, { error: "package.key_changed" }], what);
    assert.match(log[0], /^package\.key_changed: test\/paper: its key [0-9A-F]{16} signed it before and (key [0-9A-F]{16} signed this upload|this upload is not signed); nothing was stored$/, what);
    assert.deepEqual([...b.MEDIA.objects.keys()].sort(), stored, `${what}: not even its files`);
  }
  await putBlob(b, CSS[1]);
  const [viaDoc] = await quiet(() => install(b, doc("1.0.1", { assets: { "m.css": sha(CSS[1]) } })));
  assert.deepEqual([viaDoc.status, viaDoc.json], [409, { error: "package.key_changed" }]);
  assert.deepEqual(versions(b), [["1.0.0", 1]]);
  const again = await zipInstall(b, themeZip("1.0.1", mine, CSS[1]));
  assert.deepEqual([again.status, again.json.signed], [201, true]);
  assert.deepEqual(keys(b), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

test("zip: an unsigned zip of an unpinned id installs as signed: false, and pins nothing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const r = await zipInstall(b, themeZip("1.0.0", null));
  assert.deepEqual([r.status, r.json.signed, r.json.version], [201, false, "1.0.0"]);
  assert.deepEqual(keys(b), []);
  const list = await call(b, "list");
  assert.deepEqual(list.json.packages.map((p) => [p.version, p.signed]), [["1.0.0", false]]);
  // A repeat of the same zip is the same row, as for a sent document.
  assert.deepEqual((await zipInstall(b, themeZip("1.0.0", null))).status, 201);
  assert.deepEqual(versions(b), [["1.0.0", 0]]);
});

test("zip: a zip that breaks a rule is refused with the rule's name and stores nothing", async () => {
  const key = minisignKey();
  const swap = (name, bytes) => (m) => m.map(([n, b]) => [n, n === name ? bytes : b]);
  const cases = [
    ["a file changed after signing", themeZip("1.0.0", key, CSS[0], swap(sha(CSS[0]), "e{}")), "hash"],
    ["a path trick", themeZip("1.0.0", key, CSS[0], (m) => [...m, ["../evil", "x"]]), "name"],
    ["signed for another version", themeZip("1.0.0", key, CSS[0], swap("SHA256SUMS.minisig", key.sign(Buffer.from(`${sha(doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } }))}  package.json\n${sha(CSS[0])}  ${sha(CSS[0])}\n`), "package:test/paper\tversion:9.9.9"))), "comment"],
    ["a key without a signature", themeZip("1.0.0", key, CSS[0], (m) => m.filter(([n]) => n !== "SHA256SUMS.minisig")), "half_signed"],
    ["not a zip", Buffer.from("PK not really"), "not_zip"],
  ];
  for (const [what, zip, reason] of cases) {
    const b = { DB: fakeD1(), MEDIA: fakeR2() };
    const [r] = await quiet(() => zipInstall(b, zip));
    assert.deepEqual([r.status, r.json], [400, { error: "package.invalid", reason }], what);
    assert.deepEqual([b.MEDIA.objects.size, versions(b), keys(b)], [0, [], []], what);
  }
  // Past the cap: refused while streaming, before the zip is read.
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [big] = await quiet(() => zipInstall(b, Buffer.alloc(25 * 1024 * 1024 + 1)));
  assert.deepEqual([big.status, big.json], [413, { error: "api.body_too_large" }]);
  assert.equal(b.MEDIA.objects.size, 0);
});

test("zip_post: a key pinned while the theme loaded still wins, and the document is not left behind", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [mine, theirs] = [minisignKey(), minisignKey()];
  const pin = () => b.DB.db.prepare("INSERT INTO package_keys (kind, id, key_id, public_key, pinned_at) VALUES ('theme', 'test/paper', 'AAAAAAAAAAAAAAAA', ?, 1)").run(theirs.key);
  const [r] = await quiet(() => zipInstall(b, themeZip("1.0.0", mine), async () => pin()));
  assert.deepEqual([r.status, r.json], [409, { error: "package.key_changed" }]);
  assert.deepEqual([notBlobs(b), versions(b)], [[], []]);
});

test("install: a D1 failure after the document is stored leaves no document behind", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(b, CSS[0]);
  const prepare = b.DB.prepare;
  b.DB.prepare = (sql) => {
    const st = prepare(sql);
    if (!sql.startsWith("INSERT INTO packages")) return st;
    const failing = { bind: () => failing, all: st.all, run: async () => Promise.reject(new Error("D1 is down")) };
    return failing;
  };
  b.DB.batch = async () => Promise.reject(new Error("D1 is down"));
  const [r, log] = await quiet(() => install(b, doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })));
  assert.deepEqual([r.status, r.json], [500, { error: "store.failed" }]);
  assert.match(log[0], /D1 is down/);
  assert.deepEqual([notBlobs(b), versions(b)], [[], []]);
});

test("a pinned id is refused even for a version already installed; a signed copy of unsigned content pins its key", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const mine = minisignKey();
  assert.equal((await zipInstall(b, themeZip("1.0.0", mine))).status, 201);
  const [resent] = await quiet(() => install(b, doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })));
  assert.deepEqual([resent.status, resent.json], [409, { error: "package.key_changed" }], "the same version, unsigned");
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  assert.equal((await zipInstall(c, themeZip("1.0.0", null))).json.signed, false);
  const signed = await zipInstall(c, themeZip("1.0.0", mine));
  assert.deepEqual([signed.status, signed.json.signed], [201, true]);
  assert.deepEqual(keys(c), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

/** `b`'s next batch first runs `before` (another install committing in between). */
function beforeBatch(b, before) {
  const batch = b.DB.batch;
  b.DB.batch = async (stmts) => {
    b.DB.batch = batch;
    before();
    return batch(stmts);
  };
}
const rawRow = (b, hash, signed) =>
  b.DB.db.prepare("INSERT INTO packages (kind, id, version, hash, status, installed_at, signed) VALUES ('theme', 'test/paper', '1.0.0', ?, 'installed', 1, ?)").run(hash, signed);

test("zip_post: an unsigned row that lands first is never pinned beside; the same content is signed with it", async () => {
  const mine = minisignKey();
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [other] = await quiet(() => zipInstall(b, themeZip("1.0.0", mine), async () => beforeBatch(b, () => rawRow(b, "f".repeat(64), 0))));
  assert.deepEqual([other.status, other.json.error], [409, "store.conflict"]);
  assert.deepEqual(keys(b), [], "no key beside an unsigned row of other content");
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  const sameHash = JSON.parse(doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })).hash;
  const same = await zipInstall(c, themeZip("1.0.0", mine), async () => beforeBatch(c, () => rawRow(c, sameHash, 0)));
  assert.deepEqual([same.status, same.json.signed], [201, true]);
  assert.deepEqual(keys(c), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

test("install: two installs of the same content racing never leave a row without its document", async () => {
  const body = doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } });
  const docKeys = (b) => notBlobs(b).filter((k) => k.endsWith(".json"));
  // This install's batch fails; the other one commits its row while this one deletes.
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(b, CSS[0]);
  b.DB.batch = async () => Promise.reject(new Error("D1 is down"));
  const del = b.MEDIA.delete;
  b.MEDIA.delete = async (k) => {
    await del(k);
    rawRow(b, JSON.parse(body).hash, 0);
  };
  const [lost] = await quiet(() => install(b, body));
  assert.equal(lost.status, 500);
  assert.deepEqual([versions(b), docKeys(b).length], [[["1.0.0", 0]], 1], "the row came: the document is back");
  // This install commits; the other one's delete lands after the commit.
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(c, CSS[0]);
  const batch = c.DB.batch;
  c.DB.batch = async (stmts) => {
    const out = await batch(stmts);
    for (const k of docKeys(c)) c.MEDIA.objects.delete(k);
    return out;
  };
  const won = await install(c, body);
  assert.equal(won.status, 201);
  assert.equal(docKeys(c).length, 1, "the winner puts its document back");
});
