// A failed install changes nothing (issue #456, item 4): whatever goes wrong on the way, the
// version that was serving still serves and no row, key pin or document of the failed one is
// left. Content-named file blobs may stay on purpose: a later try reuses them.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { contentVersion, r2 } from "./r2.mjs";

const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);`,
].join("\n");

let w;
let serving;
after(async () => {
  await w?.stop();
});

async function call(method, path, { body, raw } = {}) {
  const headers = { authorization: `Bearer ${TOKEN}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw) headers["content-type"] = "application/zip";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

const KEY = minisignKey();
const zip = (version, key = KEY, tamper) => packageZip(Buffer.from(JSON.stringify(themeDoc(version))), [], key, tamper);
const post = (bytes) => call("POST", "/packages/zip", { raw: bytes });

/** Documents, not file blobs: what a failed install must not leave behind. */
const docKeys = () => r2(w, (db) => db.prepare("SELECT key FROM _mf_objects WHERE key LIKE 'packages/theme/%' ORDER BY key").all().map((r) => r.key), []);
const snapshot = () => ({
  rows: w.query("SELECT kind, id, version, hash, status, signed FROM packages ORDER BY version").map((r) => ({ ...r })),
  pins: w.query("SELECT kind, id, public_key FROM package_keys").map((r) => ({ ...r })),
  site: w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package,
  content: contentVersion(w),
  docs: docKeys(),
});
const accent = async () => /--c-accent:light-dark\((#[0-9a-f]{6}),/.exec(await (await fetch(w.url + "/")).text())?.[1];

before(async () => {
  w = await startWorker({ seedSql });
  const made = await post(zip("1.0.0"));
  assert.equal(made.status, 201, made.text);
  const on = await call("PUT", "/packages/themes/active", { body: { id: "test/paper", version: "1.0.0" } });
  assert.equal(on.status, 200, on.text);
  serving = { snap: snapshot(), accent: await accent() };
});

/** Runs `go`, expects a refusal (`status`), then proves nothing moved and 1.0.0 still serves. */
async function changesNothing(what, status, go) {
  const r = await go();
  assert.equal(r.status, status, `${what}: ${r.text}`);
  assert.deepEqual(snapshot(), serving.snap, `${what}: nothing written`);
  assert.equal(await accent(), serving.accent, `${what}: the old version still serves`);
  return r;
}

test("a zip that is not a zip, a cut-off zip, a wrong checksum and a failing document change nothing", async () => {
  const good = zip("1.1.0");
  await changesNothing("garbage", 400, () => post(Buffer.from("this is not a zip")));
  await changesNothing("cut off", 400, () => post(good.subarray(0, good.length - 40)));
  await changesNothing("wrong checksum", 400, () => post(zip("1.1.0", KEY, (m) => m.map(([n, b]) => [n, n === "package.json" ? Buffer.from(String(b).replace("1.1.0", "1.1.1")) : b]))));
  const broken = themeDoc("1.2.0", { manifest: (m) => (m.api = { min: 2, max: 3 }) });
  await changesNothing("document that does not load", 400, () => post(packageZip(Buffer.from(JSON.stringify(broken)), [], KEY)));
  await changesNothing("another key", 409, () => post(zip("1.1.0", minisignKey())));
  await changesNothing("unsigned over a pinned id", 409, () => post(zip("1.1.0", null)));
});

test("an error in the middle of the install (the row cannot be written): no row, no pin, no document, and the old version serves", async () => {
  await w.exec("CREATE TRIGGER boom BEFORE INSERT ON packages WHEN NEW.version = '1.3.0' BEGIN SELECT RAISE(ABORT, 'boom'); END;");
  try {
    const r = await changesNothing("row insert fails", 500, () => post(zip("1.3.0")));
    assert.ok(r.json.error, r.text);
  } finally {
    await w.exec("DROP TRIGGER IF EXISTS boom;");
  }
  // The same zip installs once the fault is gone: the failed try left nothing in its way.
  const again = await post(zip("1.3.0"));
  assert.equal(again.status, 201, again.text);
  assert.equal(await accent(), serving.accent, "installing is not activating");
});

test("an error while the key is pinned rolls the row back with it", async () => {
  await w.exec("CREATE TRIGGER boom2 BEFORE INSERT ON package_keys BEGIN SELECT RAISE(ABORT, 'boom'); END;");
  const before = snapshot();
  try {
    const r = await post(zip("1.4.0"));
    assert.equal(r.status, 500, r.text);
  } finally {
    await w.exec("DROP TRIGGER IF EXISTS boom2;");
  }
  assert.deepEqual(snapshot(), before);
  assert.equal(await accent(), serving.accent);
});
