// The admin updater's run route (#457), steps verify_sums to upload_assets, on the real Worker
// (free plan) against a fake GitHub and Cloudflare API (fake-update.mjs) with releases signed by
// a test minisign key: what start refuses (replays, min_from, bad signatures, a bad token),
// one step per request up to the bookmark boundary, R2 checking the blob's SHA-256, asset
// batches of at most 5, the lease against concurrent requests, cancel, the external calls per
// request, and the token in no answer, log row, Worker output or stored file.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { d1Sql, r2File, startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");
// A Cloudflare token as the owner pastes it (test value, accepted only by the fake).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const PUBLIC_KEYS = ["id", "version", "from_version", "step", "index", "total", "status", "detail", "error", "bookmark", "migrated", "previous_version_id", "can_cancel", "can_roll_back", "can_dismiss", "can_abandon", "probe"];
// 12 assets: the fake asks for them in buckets of 7, so the free plan sends 5, 2, then 5.
const ASSETS = Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`/upd/f${String(i).padStart(2, "0")}.css`, `.f${i}{color:#${i}${i}${i}}\n`]));

const key = makeKey();
const otherKey = makeKey();
let fake, w, running, next;
const answers = [];
let maxExternal = 0;

before(async () => {
  fake = await startFake();
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub } });
  const s = await call("GET", "/update");
  running = s.json.running;
  next = bump(running.version, 1);
  fake.state.cf.token = CF_TOKEN;
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

/** One API call; records the answer and the external calls (fake GitHub + Cloudflare) it made. */
async function call(method, path, body) {
  const n = fake.calls.length;
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: w.url };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  const r = { status: res.status, json: text ? JSON.parse(text) : null, text, external: fake.calls.length - n };
  maxExternal = Math.max(maxExternal, r.external);
  answers.push(r);
  return r;
}
const run = (body) => call("POST", "/update/run", body);
const step = () => run({ action: "next", token: CF_TOKEN });
const refused = (r, status, code) => assert.deepEqual([r.status, r.json?.error], [status, code], r.text);

/** R2 objects under the updater's prefix: `{ key: { size, checksums } }`. */
function r2Objects() {
  const db = new DatabaseSync(r2File(w.state), { readOnly: true });
  const rows = db.prepare("SELECT key, blob_id, size, checksums FROM _mf_objects WHERE key LIKE '_plumblog/update/%'").all();
  db.close();
  return Object.fromEntries(rows.map((r) => [r.key, { size: r.size, checksums: JSON.parse(r.checksums), blobId: r.blob_id }]));
}
/** An R2 object's bytes, from miniflare's blob file. */
function r2Bytes(blobId) {
  const f = filesUnder(w.state).find((p) => basename(p) === blobId);
  assert.ok(f, `blob ${blobId}`);
  return readFileSync(f);
}
function filesUnder(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? filesUnder(join(dir, e.name)) : [join(dir, e.name)]));
}
const storedRun = () => JSON.parse(r2Bytes(r2Objects()["_plumblog/update/run.json"].blobId).toString());

test("next and cancel without a run: run_missing", async () => {
  refused(await step(), 409, "update.run_missing");
  refused(await run({ action: "cancel" }), 409, "update.run_missing");
  refused(await run({ action: "rollback", token: CF_TOKEN }), 409, "update.run_missing");
  refused(await run({ action: "start", token: CF_TOKEN }), 400, "input.invalid");
});

test("start refuses replays of older signed releases, min_from, bad signatures and a bad token", async () => {
  const older = bump(running.version, -1);
  fake.state.release = makeRelease(key, older);
  for (const v of [older, running.version]) {
    const r = await run({ action: "start", version: v, token: CF_TOKEN });
    refused(r, 409, "update.older_release");
    assert.equal(r.external, 0, "refused before any call");
  }
  fake.state.release = makeRelease(key, next);
  refused(await run({ action: "start", version: next }), 400, "update.token_missing");
  refused(await run({ action: "start", version: next, token: `cfut_${randomBytes(24).toString("hex")}` }), 400, "update.token_rejected");
  fake.state.release = makeRelease(key, next, { minFrom: next });
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 409, "update.min_from");
  for (const release of [
    makeRelease(key, next, { signWith: otherKey }),
    makeRelease(key, next, { tamper: true }),
    // A genuinely signed list of an older version under the newer tag.
    makeRelease(key, next, { comment: `timestamp:1\tfile:SHA256SUMS\tversion:${older}` }),
  ]) {
    fake.state.release = release;
    refused(await run({ action: "start", version: next, token: CF_TOKEN }), 502, "update.signature_invalid");
  }
  fake.state.release = makeRelease(key, next, { pack: false });
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 502, "update.pack_invalid");
  assert.equal(r2Objects()["_plumblog/update/run.json"], undefined, "no run stored by a refused start");
});

test("free plan: start, then one step per request up to the bookmark; assets in batches of 5", async () => {
  const release = makeRelease(key, next, { assets: ASSETS });
  fake.state.release = release;
  fake.state.cf.uploads = [];
  const started = await run({ action: "start", version: next, token: CF_TOKEN });
  assert.equal(started.status, 200, started.text);
  assert.deepEqual(Object.keys(started.json), PUBLIC_KEYS);
  assert.deepEqual([started.json.step, started.json.status, started.json.version, started.json.from_version], ["verify_sums", "running", next, running.version]);
  assert.equal(started.json.previous_version_id, running.version_id);
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 409, "update.run_busy");

  const steps = [];
  for (let i = 0; i < 12; i++) {
    const r = await step();
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(Object.keys(r.json), PUBLIC_KEYS);
    assert.equal(r.json.error, null, r.text);
    steps.push([r.json.step, r.json.detail.files_done ?? null]);
    if (r.json.step === "bookmark") break;
  }
  assert.deepEqual(steps, [["fetch_index", null], ["fetch_blob", null], ["assets_session", null], ["upload_assets", 0], ["upload_assets", 5], ["upload_assets", 7], ["bookmark", null]]);

  // Batches: never two buckets in one request, at most 5 files, every file once, ?base64=true.
  const uploads = fake.state.cf.uploads;
  assert.deepEqual(uploads.map((u) => u.hashes.length), [5, 2, 5]);
  const index = JSON.parse(release.files[`plumblog-update-v${next}.json`]);
  assert.deepEqual(uploads.flatMap((u) => u.hashes).sort(), index.assets.files.map((f) => f.hash).sort());
  for (const u of uploads) for (const p of u.parts) {
    const f = index.assets.files.find((a) => a.hash === p.name);
    assert.equal(p.data, Buffer.from(ASSETS[f.path]).toString("base64"), f.path);
  }
  const uploadCalls = fake.calls.filter((c) => c.path.endsWith("/workers/assets/upload"));
  assert.ok(uploadCalls.every((c) => c.query === "?base64=true" && c.headers.authorization.startsWith("Bearer session-")), JSON.stringify(uploadCalls.map((c) => c.query)));
  assert.ok(uploadCalls.every((c) => Number(c.headers["content-length"]) === Buffer.byteLength(c.body)), "exact length");

  // R2 holds the blob as signed (R2 checked its SHA-256) and the index; run.json keeps the
  // completion JWT and the bindings for the next part, and no token.
  const objs = r2Objects();
  const r = storedRun();
  const blob = objs[`_plumblog/update/staged/${r.id}/blob`];
  assert.equal(blob.size, index.blob.size);
  assert.equal(sha(r2Bytes(blob.blobId)), index.blob.sha256);
  assert.ok(objs[`_plumblog/update/staged/${r.id}/index.json`]);
  assert.match(r.completion_jwt, /^completion-/);
  assert.deepEqual(r.bindings, fake.state.cf.bindings);
  assert.deepEqual(r.buckets, []);
  const log = d1Sql(w.state, "SELECT kind, detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.start") && l.detail.includes(next)), JSON.stringify(log));
});

test("cancel deletes the staged files and keeps run.json as cancelled", async () => {
  const id = storedRun().id;
  const r = await run({ action: "cancel" });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual([r.json.status, r.json.step, r.json.id], ["cancelled", "bookmark", id]);
  const keys = Object.keys(r2Objects());
  assert.deepEqual(keys.filter((k) => k.includes("/staged/")), [], JSON.stringify(keys));
  assert.ok(keys.includes("_plumblog/update/run.json") && keys.includes("_plumblog/update/latest.json"), JSON.stringify(keys));
  assert.equal(storedRun().status, "cancelled");
  assert.equal(storedRun().completion_jwt, undefined, "secrets dropped with the run");
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.cancelled")), JSON.stringify(log));
  refused(await run({ action: "cancel" }), 409, "update.run_missing");
});

test("two next requests at once: one moves the run, the other is run_busy", async () => {
  fake.state.release = makeRelease(key, next, { assets: ASSETS });
  assert.equal((await run({ action: "start", version: next, token: CF_TOKEN })).status, 200);
  fake.state.delay = 300;
  const both = await Promise.all([step(), step()]);
  fake.state.delay = 0;
  assert.deepEqual(both.map((r) => r.status).sort(), [200, 409], both.map((r) => r.text).join(" | "));
  assert.equal(both.find((r) => r.status === 409).json.error, "update.run_busy");
  assert.equal(storedRun().step, "fetch_index", "moved exactly one step");
  assert.equal((await run({ action: "cancel" })).status, 200);
});

test("a blob whose bytes differ from SHA256SUMS is refused by R2's SHA-256 check", async () => {
  fake.state.release = makeRelease(key, next, { blobTamper: true });
  assert.equal((await run({ action: "start", version: next, token: CF_TOKEN })).status, 200);
  for (const s of ["fetch_index", "fetch_blob"]) assert.equal((await step()).json.step, s);
  const r = await step();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual([r.json.status, r.json.step, r.json.error.code, r.json.error.step], ["failed", "fetch_blob", "hash_mismatch", "fetch_blob"]);
  assert.match(r.json.error.detail, /checksum/i);
  assert.ok(!Object.keys(r2Objects()).some((k) => k.endsWith("/blob")), "nothing stored");
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.failed") && l.detail.includes("error\thash_mismatch")), JSON.stringify(log));
  // A failed run is over: a new start is allowed.
  fake.state.release = makeRelease(key, next);
  assert.equal((await run({ action: "start", version: next, token: CF_TOKEN })).status, 200);
});

test("the token is in no answer, log row, Worker output or stored file; few external calls per request", async () => {
  for (const a of answers) assert.ok(!a.text.includes(CF_TOKEN), `token in answer ${a.text}`);
  assert.ok(!JSON.stringify(d1Sql(w.state, "SELECT * FROM system_log")).includes(CF_TOKEN), "token in log rows");
  assert.ok(!w.log().includes(CF_TOKEN), "token in Worker output");
  for (const f of filesUnder(w.state)) assert.ok(!readFileSync(f).toString("latin1").includes(CF_TOKEN), `token in stored file ${f}`);
  console.log(`max external subrequests per request: ${maxExternal}`);
  assert.ok(maxExternal <= 10, `${maxExternal} external calls in one request`);
});
