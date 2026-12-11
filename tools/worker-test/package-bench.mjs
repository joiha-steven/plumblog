// The packages admin module's test bench (packages-js.test.mjs, packages-zip-js.test.mjs): an
// in-memory D1 (node:sqlite with the package migrations) and R2, the route call as the wasm makes
// it, and theme documents and zips to install.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

import { handle } from "../../crates/worker/js/packages-api.mjs";
import { hashInput } from "../../crates/worker/js/packages-check.mjs";
import { packageZip } from "./package-zip.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const sha = (b) => createHash("sha256").update(b).digest("hex");

/** D1 as the Worker sees it, over node:sqlite with migrations 0033, 0036 and 0040. */
export function fakeD1() {
  const db = new DatabaseSync(":memory:");
  db.exec("CREATE TABLE site (id INTEGER PRIMARY KEY, content_version INTEGER NOT NULL DEFAULT 0); INSERT INTO site (id) VALUES (1);");
  db.exec(readFileSync(resolve(ROOT, "migrations/0033_packages.sql"), "utf8"));
  db.exec(readFileSync(resolve(ROOT, "migrations/0036_package_keys.sql"), "utf8"));
  db.exec(readFileSync(resolve(ROOT, "migrations/0040_package_stopped.sql"), "utf8"));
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
export function fakeR2(page = 2) {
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
      return o ? { size: o.bytes.length, text: async () => o.bytes.toString(), arrayBuffer: async () => new Uint8Array(o.bytes).buffer, body: new Blob([o.bytes]).stream() } : null;
    },
    put: async (k, bytes, opts) => {
      puts++;
      objects.set(k, { bytes: Buffer.from(bytes), type: opts?.httpMetadata?.contentType });
    },
    // R2 takes one key or a list of up to 1,000.
    delete: async (k) => {
      for (const x of [k].flat()) objects.delete(x);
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
export const OK = { list: 200, blob_put: 204, theme_post: 201, zip_post: 201, activate: 200, plugin_activate: 200, remove: 200 };
export const STATUS = { "input.invalid": 400, "package.invalid": 400, "store.not_found": 404, "store.conflict": 409, "package.incomplete": 409, "package.key_changed": 409, "package.in_use": 409, "api.body_too_large": 413, "store.failed": 500, internal: 500 };
export const call = async (b, route, extra = {}, body) => {
  const out = await handle({ route, params: {}, ...extra }, b, body);
  assert.equal(typeof out, "object");
  if (out.error === undefined) {
    assert.deepEqual(Object.keys(out).filter((k) => k !== "body" && k !== "logs" && !(route === "activate" && /^(activated|from_|pushed_)/.test(k))), [], "an answer has body and logs only (activate also says what a Use replaced)");
    return { status: OK[route], json: out.body, log: out.logs ?? null };
  }
  assert.ok(out.error in STATUS && typeof out.detail === "string" && out.body === undefined, JSON.stringify(out));
  lines.push(`${out.error}: ${out.detail}`);
  return { status: STATUS[out.error], json: { error: out.error, ...(out.field === undefined ? {} : { field: out.field }), ...out.extra }, log: out.logs ?? null };
};
// Error details, as the wasm would log them.
export const lines = [];
export const quiet = async (f) => {
  lines.length = 0;
  return [await f(), [...lines]];
};
export const putBlob = (b, bytes, s = sha(bytes)) => call(b, "blob_put", { params: { sha: s } }, Buffer.from(bytes));

/** A theme document `test/paper` at `version` with `assets` (`api: null`: none), its hash right unless `hash` is given. */
export function doc(version, { assets = {}, api = { min: 1, max: 1 }, text = "a{}", ...over } = {}) {
  const manifest = { name: "paper", id: "test/paper", version, ...(api === null ? {} : { api }) };
  const files = { "theme.toml.json": JSON.stringify(manifest), "style.css": text };
  const d = { id: "test/paper", api: 2, name: "paper", version, files, assets };
  d.hash = sha(hashInput(files, assets));
  return Buffer.from(JSON.stringify({ ...d, ...over }));
}
export const install = (b, bytes) => call(b, "theme_post", {}, bytes);
export const stream = (bytes, chunk = 1000) =>
  new ReadableStream({
    start(c) {
      for (let i = 0; i < bytes.length; i += chunk) c.enqueue(new Uint8Array(bytes.subarray(i, i + chunk)));
      c.close();
    },
  });

/** What crates/worker/src/api/v1/packages.rs `zip` does: zip_open on the stream, then zip_post
 * with the kind, document and signer it answered (`between` runs in the gap, as a concurrent request could). */
export async function zipInstall(b, zip, between = async () => {}) {
  const open = await handle({ route: "zip_open", params: {} }, b, stream(zip));
  if (open.error !== undefined) {
    lines.push(`${open.error}: ${open.detail}`);
    return { status: STATUS[open.error], json: { error: open.error, ...open.extra } };
  }
  assert.deepEqual(Object.keys(open).sort(), ["document", "kind", "signer"]);
  await between();
  return call(b, "zip_post", { json: { signer: open.signer, kind: open.kind } }, Buffer.from(open.document));
}
export const CSS = [Buffer.from("b{}"), Buffer.from("c{}"), Buffer.from("d{}")];
export const themeZip = (version, key, css = CSS[0], tamper) => packageZip(doc(version, { assets: { "m.css": sha(css) } }), [css], key, tamper);
export const notBlobs = (b) => [...b.MEDIA.objects.keys()].filter((k) => !k.startsWith("packages/blobs/")).sort();
export const keys = (b) => b.DB.db.prepare("SELECT kind, id, public_key FROM package_keys").all().map((r) => ({ ...r }));
export const versions = (b) => b.DB.db.prepare("SELECT version, signed FROM packages ORDER BY version").all().map((r) => [r.version, r.signed]);
