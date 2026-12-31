// The admin updater's run from `bookmark` to `cleanup` (#457) on the real Worker (free plan)
// against the fake GitHub and Cloudflare API: migrations one D1 batch per file, the version
// upload with the running bindings, the canary at 0%, the health proof the probe route writes,
// promote after HEALTH_PASSES proofs in a row, a failing migration, a broken canary rolled back
// at once, a silent canary rolled back at the end of the window (shortened to WINDOW_MS through
// the contract-tests-only PLUMBLOG_TEST_HEALTH_WINDOW_MS), and the token in no answer, log row,
// Worker output or stored file.
//
// The canary in a test: `wrangler dev` runs one version, so the override header reaches the
// same Worker. The fake hands out the dev Worker's own CF_VERSION_METADATA id as the "new"
// version (`newVersionId`) when a test wants the probe to reach it, and any other id for a
// canary the probe never reaches. The probe route then judges its real version id against the
// run, exactly as on Cloudflare; no test-only code in the Worker.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { d1Sql, r2File, startWorker, wrangler } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");
// A Cloudflare token as the owner pastes it (test value, accepted only by the fake).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
// Long enough for the passing run's few requests after the canary, short enough to wait out once.
const WINDOW_MS = 6000;
const HEALTH_PASSES = 3;
const OVERRIDE = "Cloudflare-Workers-Version-Overrides";

const key = makeKey();
let fake, w, running, next;
const vars = () => ({ PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub, PLUMBLOG_TEST_HEALTH_WINDOW_MS: String(WINDOW_MS) });
// The Worker's stall limit (update-state.mjs STALL_MS).
const STALL_MS = 600_000;
const answers = [];
let maxExternal = 0;

before(async () => {
  fake = await startFake();
  w = await startWorker({ seedSql, vars: vars() });
  running = (await call("GET", "/update")).json.running;
  assert.ok(running.version_id, "the dev Worker reports a version id");
  next = bump(running.version, 1);
  fake.state.cf.token = CF_TOKEN;
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

/** One API call; records the answer and the external calls (fake GitHub + Cloudflare) it made. */
async function call(method, path, body, extra = {}) {
  const n = fake.calls.length;
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: w.url, ...extra };
  body = withProof(path, body);
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  const r = { status: res.status, json: text ? JSON.parse(text) : null, text, external: fake.calls.length - n, version: res.headers.get("x-plumblog-version") };
  maxExternal = Math.max(maxExternal, r.external);
  answers.push(r);
  return r;
}
const run = (body) => call("POST", "/update/run", body);
const step = (seen) => run({ action: "next", token: CF_TOKEN, ...(seen ? { seen } : {}) });
/** The admin's probe: the run's path and override header, with `nonce`. */
const probe = (p, nonce = p.nonce) => call("POST", "/update/probe", { nonce }, { [p.header]: p.value });
const refused = (r, status, code) => assert.deepEqual([r.status, r.json?.error], [status, code], r.text);
const ok = (r) => (assert.equal(r.status, 200, r.text), r.json);

function r2Keys() {
  const db = new DatabaseSync(r2File(w.state), { readOnly: true });
  const rows = db.prepare("SELECT key, blob_id FROM _mf_objects WHERE key LIKE '_plumblog/update/%'").all();
  db.close();
  return Object.fromEntries(rows.map((r) => [r.key, r.blob_id]));
}
function filesUnder(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? filesUnder(join(dir, e.name)) : [join(dir, e.name)]));
}
function storedRun() {
  const id = r2Keys()["_plumblog/update/run.json"];
  return JSON.parse(readFileSync(filesUnder(w.state).find((p) => basename(p) === id)).toString());
}
const proofRow = () => d1Sql(w.state, "SELECT value_json FROM settings WHERE key = 'update_probe'");
const applied = () => d1Sql(w.state, "SELECT name FROM d1_migrations WHERE name LIKE '%upd%' ORDER BY name").map((r) => r.name);
const planRows = () => Object.fromEntries(d1Sql(w.state, "SELECT key, value_json FROM settings WHERE key LIKE 'cloudflare_plan%'").map((r) => [r.key, r.value_json]));
const setPlan = (plan, detected) =>
  d1Sql(w.state, `INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('cloudflare_plan', '"${plan}"', ${T}), ('cloudflare_plan_detected', '"${detected}"', ${T})`);
const tableExists = (name) => d1Sql(w.state, `SELECT name FROM sqlite_master WHERE type = 'table' AND name = '${name}'`).length === 1;

/** Stores `r` as run.json (R2 is written by wrangler only while no Worker runs: stop, put, start on the same state). */
async function putRun(r) {
  const state = w.state;
  await w.stop({ keepState: true });
  const file = join(state, "put-run.json");
  writeFileSync(file, JSON.stringify(r));
  wrangler(["r2", "object", "put", "plumblog-dev/_plumblog/update/run.json", "--file", file, "--local", "--persist-to", state]);
  w = await startWorker({ state, vars: vars() });
}
/** The stored run as if no step had run for over the stall limit. */
const aged = (over = {}) => ({ ...storedRun(), moved_at: Date.now() - STALL_MS - 60_000, ...over });

/** Starts a run of `release` and steps it until `until`; the last answer. */
async function runTo(release, until) {
  fake.state.release = release;
  let r = ok(await run({ action: "start", version: next, token: CF_TOKEN }));
  for (let i = 0; i < 30 && r.step !== until; i++) r = ok(await step());
  assert.equal(r.step, until);
  return r;
}

test("free plan: bookmark, migrations, version upload, canary, health proof, promote, cleanup", async () => {
  const migrations = {
    "0035_upd_a.sql": "-- a comment first\nCREATE TABLE upd_a (id INTEGER, note TEXT DEFAULT 'a;b');\nINSERT INTO upd_a (id) VALUES (1);\n",
    "0036_upd_b.sql": "CREATE TABLE upd_b (x TEXT);\n",
  };
  const release = makeRelease(key, next, { migrations });
  const index = JSON.parse(release.files[`plumblog-update-v${next}.json`]);
  fake.state.cf.newVersionId = running.version_id;
  await runTo(release, "bookmark");
  refused(await run({ action: "rollback", token: CF_TOKEN }), 409, "update.cannot_rollback");

  let r = ok(await step());
  assert.deepEqual([r.step, r.bookmark], ["migrate", fake.state.cf.bookmark]);
  refused(await run({ action: "cancel" }), 409, "update.cannot_cancel");
  r = ok(await step());
  assert.deepEqual([r.step, r.detail], ["migrate", { migration: "0035_upd_a.sql", files_done: 1, files_total: 2 }]);
  assert.deepEqual(applied(), ["0035_upd_a.sql"]);
  assert.deepEqual(d1Sql(w.state, "SELECT id, note FROM upd_a"), [{ id: 1, note: "a;b" }]);
  r = ok(await step());
  assert.equal(r.step, "upload_version");
  assert.deepEqual(applied(), ["0035_upd_a.sql", "0036_upd_b.sql"], "each recorded once");
  assert.ok(tableExists("upd_b"));

  // The version: running bindings kept, secrets inherited, account and script set, strict.
  // Workers Free refuses the CPU limit, so it ships without it and the site is stored as free.
  setPlan("paid", "paid");
  fake.state.cf.plan = "free";
  r = ok(await step());
  fake.state.cf.plan = "paid";
  assert.equal(r.step, "deploy_canary");
  const [asked, v] = fake.state.cf.versions;
  assert.deepEqual([asked.metadata.limits, v.metadata.limits], [{ cpu_ms: 30000 }, undefined]);
  assert.deepEqual(planRows(), { cloudflare_plan: '"free"', cloudflare_plan_detected: '"free"' });
  assert.equal(v.query, "?bindings_inherit=strict");
  const byName = Object.fromEntries(v.metadata.bindings.map((b) => [b.name, b]));
  for (const b of fake.state.cf.bindings.filter((b) => b.type !== "secret_text")) assert.deepEqual(byName[b.name], b);
  assert.deepEqual(byName.WEBHOOK_KEY, { name: "WEBHOOK_KEY", type: "inherit" });
  assert.deepEqual(byName.CLOUDFLARE_TOKEN, { name: "CLOUDFLARE_TOKEN", type: "inherit" }, "the one token survives an update");
  assert.deepEqual(byName.CF_ACCOUNT_ID, { name: "CF_ACCOUNT_ID", type: "plain_text", text: fake.state.cf.account });
  assert.deepEqual(byName.CF_SCRIPT_NAME, { name: "CF_SCRIPT_NAME", type: "plain_text", text: fake.state.cf.script });
  assert.deepEqual([v.metadata.main_module, v.metadata.keep_bindings], ["entry.mjs", ["secret_text", "secret_key"]]);
  assert.match(v.metadata.assets.jwt, /^completion-/);
  assert.deepEqual(v.parts.map((p) => p.name), ["metadata", ...index.worker.modules.map((m) => m.name)]);
  assert.equal(v.parts[1].data, "export default {};\n");
  assert.equal(v.length, Buffer.byteLength(fake.calls.findLast((c) => c.path.endsWith("/versions")).body), "exact length");

  r = ok(await step());
  assert.equal(r.step, "health");
  assert.deepEqual(fake.state.cf.deployments, [{ strategy: "percentage", versions: [{ percentage: 100, version_id: running.version_id }, { percentage: 0, version_id: running.version_id }] }]);
  assert.deepEqual(Object.keys(r.probe), ["path", "header", "value", "nonce"]);
  assert.deepEqual([r.probe.path, r.probe.header, r.probe.value], ["/api/v1/update/probe", OVERRIDE, `${fake.state.cf.script}="${running.version_id}"`]);
  assert.match(r.probe.nonce, /^[0-9a-f]{32}$/);
  const p = r.probe;
  refused(await run({ action: "cancel" }), 409, "update.cannot_cancel");

  // The browser says nothing or lies: no proof, no promote.
  r = ok(await step());
  assert.deepEqual([r.step, r.detail.health_tries, r.detail.health_passes], ["health", 1, 0]);
  assert.ok(r.detail.health_ms >= 0 && r.detail.health_ms < WINDOW_MS, `elapsed ${r.detail.health_ms}`);
  assert.notEqual(r.probe.nonce, p.nonce, "every check hands out a fresh nonce");
  const wrong = await probe(r.probe, "0".repeat(32));
  refused(wrong, 409, "update.probe_refused");
  assert.equal(wrong.version, running.version_id, "a refused probe still names the version that answered");
  assert.deepEqual(proofRow(), []);
  r = ok(await step({ status: 200, version: running.version_id }));
  assert.deepEqual([r.step, r.detail.health_tries, r.detail.health_passes], ["health", 2, 0], "the browser's word promotes nothing");
  assert.equal(fake.state.cf.deployments.length, 1, "no promote without a proof");
  const anon = await fetch(`${w.url}/api/v1/update/probe`, { method: "POST", headers: { origin: w.url, "content-type": "application/json", [OVERRIDE]: p.value }, body: JSON.stringify({ nonce: p.nonce }) });
  assert.equal(anon.status, 401, "no session: no probe");

  // The probe reaches the new version (here: the dev Worker's own id): a proof per probe, each
  // with that check's nonce; promote after HEALTH_PASSES in a row.
  refused(await probe(r.probe, p.nonce), 409, "update.probe_refused"); // an earlier check's nonce
  /** One probe that reaches the new version, then the check after it. */
  const pass = async () => {
    const now = r.probe;
    const answered = await probe(now);
    assert.deepEqual([ok(answered), answered.version], [{ ok: true }, running.version_id]);
    const proof = JSON.parse(proofRow()[0].value_json);
    assert.deepEqual([proof.version_id, proof.nonce], [running.version_id, now.nonce]);
    return ok(await step({ status: 200, version: null }));
  };
  r = await pass();
  assert.deepEqual([r.step, r.detail.health_passes], ["health", 1]);
  assert.ok(!(await call("GET", "/settings")).text.includes("update_probe"), "the proof is internal");
  // A proof is good for one check: without a new one the streak starts over.
  r = ok(await step());
  assert.deepEqual([r.step, r.detail.health_passes], ["health", 0]);
  for (let i = 1; i < HEALTH_PASSES; i++) assert.deepEqual([(r = await pass()).step, r.detail.health_passes], ["health", i]);
  r = await pass();
  assert.deepEqual([r.step, r.probe], ["promote", null]);
  assert.deepEqual(proofRow(), [], "proof used once");
  r = ok(await step());
  assert.equal(r.step, "cleanup");
  assert.deepEqual(fake.state.cf.deployments[1], { strategy: "percentage", versions: [{ percentage: 100, version_id: running.version_id }] });
  r = ok(await step());
  assert.deepEqual([r.status, r.step, r.error, r.bookmark], ["done", "cleanup", null, fake.state.cf.bookmark]);
  assert.deepEqual(Object.keys(r2Keys()).filter((k) => k.includes("/staged/")), [], "staged files deleted");
  const kept = storedRun();
  for (const k of ["completion_jwt", "assets_jwt", "probe"]) assert.equal(kept[k], undefined, k);
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.done")), JSON.stringify(log));
  refused(await probe(p), 409, "update.probe_refused");
  refused(await run({ action: "rollback", token: CF_TOKEN }), 409, "update.run_missing");
});

test("the token route takes the run's lease: no secret change while a start runs", async () => {
  const writes = () => fake.calls.filter((c) => c.path.includes("/secrets") && c.method !== "GET").length;
  const before = writes();
  fake.state.release = makeRelease(key, next);
  fake.state.delay = 800;
  const started = run({ action: "start", version: next, token: CF_TOKEN });
  await new Promise((done) => setTimeout(done, 200));
  const put = await call("PUT", "/update/token", { token: CF_TOKEN, remember: true });
  fake.state.delay = 0;
  refused(put, 409, "update.run_busy");
  assert.equal(writes(), before, "nothing deployed: a canary or rollback of the run would undo it");
  assert.equal(ok(await started).step, "verify_sums");
  ok(await run({ action: "cancel" }));
});

test("a failing migration applies nothing of its file: failed migration_failed, bookmark kept", async () => {
  const migrations = {
    "0037_upd_ok.sql": "CREATE TABLE upd_ok (id INTEGER);\n",
    "0038_upd_bad.sql": "CREATE TABLE upd_half (id INTEGER);\nINSERT INTO upd_half VALUES (1);\nINSERT INTO upd_missing VALUES (1);\n",
  };
  await runTo(makeRelease(key, next, { migrations }), "migrate");
  ok(await step());
  assert.ok(tableExists("upd_ok"));
  const r = ok(await step());
  assert.deepEqual([r.status, r.step, r.error.code, r.error.step, r.bookmark, r.migrated], ["failed", "migrate", "migration_failed", "migrate", fake.state.cf.bookmark, true]); // one earlier migration of this run was applied
  assert.match(r.error.detail, /0038_upd_bad\.sql/);
  assert.equal(r.detail.migration, "0038_upd_bad.sql", "the page names the file that failed");
  assert.ok(!tableExists("upd_half"), "no partial table");
  assert.ok(!applied().includes("0038_upd_bad.sql"));
  refused(await run({ action: "rollback", token: CF_TOKEN }), 409, "update.cannot_rollback");
  assert.equal(fake.state.cf.deployments.length, 2, "nothing deployed");

  // The failed run holds the restore point: no new start, no token change, until the owner dismisses it.
  const shown = ok(await call("GET", "/update")).run;
  assert.deepEqual([shown.status, shown.bookmark, shown.can_cancel, shown.can_roll_back, shown.can_dismiss], ["failed", fake.state.cf.bookmark, false, false, true]);
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 409, "update.rollback_first");
  refused(await call("PUT", "/update/token", { remember: false }), 409, "update.rollback_first");
  assert.equal(storedRun().bookmark, fake.state.cf.bookmark, "the restore point is still stored");
  const dismissed = ok(await run({ action: "dismiss" }));
  assert.equal(dismissed.can_dismiss, false);
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.dismissed") && l.detail.includes(fake.state.cf.bookmark)), "the bookmark stays in the log");
  assert.equal(ok(await call("GET", "/update")).run, null, "a dismissed run is not shown again");
  refused(await run({ action: "dismiss" }), 409, "update.run_busy");
});

test("a spent completion JWT, then a canary that answers 5xx: health_failed and rolled back at once", async () => {
  const deployed = fake.state.cf.deployments.length;
  fake.state.cf.newVersionId = "0bad0bad-0000-4000-8000-00000000c0de";
  await runTo(makeRelease(key, next, { migrations: { "0039_upd_c.sql": "CREATE TABLE upd_c (id INTEGER);\n" } }), "upload_version");
  fake.state.cf.failUpload = true;
  refused(await step(), 502, "update.cloudflare_error");
  assert.equal(storedRun().completion_jwt, null, "a sent JWT is not used again");
  // A paid owner who chose free in Settings: the upload takes the limit, the choice stays.
  setPlan("free", "paid");
  let r = ok(await step());
  assert.equal(r.step, "deploy_canary");
  assert.deepEqual(fake.state.cf.versions.at(-1).metadata.limits, { cpu_ms: 30000 });
  assert.deepEqual(planRows(), { cloudflare_plan: '"free"', cloudflare_plan_detected: '"paid"' });
  const jwts = fake.state.cf.versions.slice(-2).map((v) => v.metadata.assets.jwt);
  assert.ok(jwts[0] !== jwts[1] && jwts[1].startsWith("session-"), `a fresh session's JWT: ${jwts}`);

  r = ok(await step());
  const p = r.probe;
  assert.equal(p.value, `${fake.state.cf.script}="${fake.state.cf.newVersionId}"`);
  // The probe reaches a version that is not the run's (an old one, or the canary never answers).
  const old = await probe(p);
  refused(old, 409, "update.probe_refused");
  // A proof for another version id, even with the right nonce, promotes nothing.
  d1Sql(w.state, `INSERT INTO settings (key, value_json, updated_at) VALUES ('update_probe', '${JSON.stringify({ version_id: running.version_id, nonce: p.nonce, at: T })}', ${T})`);
  r = ok(await step({ status: old.status, version: old.version }));
  assert.deepEqual([r.status, r.step, r.detail.health_passes], ["running", "health", 0]);
  // The old version's 5xx, or one nobody names, is not the new version failing.
  r = ok(await step({ status: 500, version: running.version_id }));
  r = ok(await step({ status: 502, version: null }));
  assert.deepEqual([r.status, r.step], ["running", "health"]);
  // The new version itself answers 5xx: rolled back at once, the bookmark kept.
  r = ok(await step({ status: 503, version: fake.state.cf.newVersionId }));
  assert.deepEqual([r.status, r.step, r.error.code, r.bookmark, r.can_roll_back, r.can_dismiss], ["rolled_back", "health", "health_failed", fake.state.cf.bookmark, false, true]);
  assert.equal(fake.state.cf.deployments.length, deployed + 2, "canary, then the rollback; never promoted");
  assert.deepEqual(fake.state.cf.deployments.at(-1), { strategy: "percentage", versions: [{ percentage: 100, version_id: running.version_id }] });
  assert.ok(tableExists("upd_c"), "D1 is never restored by the updater");
  assert.deepEqual(proofRow(), [], "proof cleared");
  assert.deepEqual(Object.keys(r2Keys()).filter((k) => k.includes("/staged/")), []);
  assert.equal(storedRun().probe, undefined, "no working fields kept");
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.rolled_back") && l.detail.includes("health_failed") && l.detail.includes(fake.state.cf.bookmark)), JSON.stringify(log));
  refused(await run({ action: "rollback", token: CF_TOKEN }), 409, "update.run_missing");
  refused(await run({ action: "cancel" }), 409, "update.run_missing");
  // Rolled back, the restore point still holds the run until it is dismissed.
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 409, "update.rollback_first");
  refused(await call("PUT", "/update/token", { remember: false }), 409, "update.rollback_first");
  ok(await run({ action: "dismiss" }));
  // Dismissed, but the rolled back canary is still Cloudflare's newest upload, so Cloudflare
  // would refuse a secret change (10215): remembering the token is refused first, in words.
  const secretWrites = () => fake.calls.filter((c) => c.path.endsWith("/secrets") && c.method === "PUT").length;
  const writes = secretWrites();
  refused(await call("PUT", "/update/token", { token: CF_TOKEN, remember: true }), 409, "update.newest_not_live");
  assert.equal(secretWrites(), writes, "no secret written over a broken newest upload");
});

test("a canary that never answers: health_timeout at the end of the window, rolled back, never promoted", async () => {
  const deployed = fake.state.cf.deployments.length;
  await runTo(makeRelease(key, next, { migrations: { "0040_upd_d.sql": "CREATE TABLE upd_d (id INTEGER);\n" } }), "health");
  let r = ok(await step({ status: null, version: null }));
  assert.deepEqual([r.status, r.step], ["running", "health"]);
  // Wait out the (test) window once; the next check gives up.
  await new Promise((done) => setTimeout(done, WINDOW_MS - r.detail.health_ms + 100));
  r = ok(await step({ status: 409, version: running.version_id }));
  assert.deepEqual([r.status, r.step, r.error.code, r.bookmark], ["rolled_back", "health", "health_timeout", fake.state.cf.bookmark]);
  assert.match(r.error.detail, /no proof from version .* in \d+ s/);
  assert.equal(fake.state.cf.deployments.length, deployed + 2, "canary, then the rollback");
  assert.deepEqual(fake.state.cf.deployments.at(-1), { strategy: "percentage", versions: [{ percentage: 100, version_id: running.version_id }] });
  assert.ok(tableExists("upd_d"), "the database changes stay");
  ok(await run({ action: "dismiss" }));
});

test("a 4xx Cloudflare repeats at upload_version (bundle too large) fails the run, bookmark kept", async () => {
  await runTo(makeRelease(key, next, { migrations: { "0041_upd_e.sql": "CREATE TABLE upd_e (id INTEGER);\n" } }), "upload_version");
  fake.state.cf.failUpload = 413;
  const r = ok(await step());
  assert.deepEqual([r.status, r.step, r.error.code, r.error.step, r.bookmark, r.migrated], ["failed", "upload_version", "cloudflare_error", "upload_version", fake.state.cf.bookmark, true]);
  assert.match(r.error.detail, /HTTP 413/);
  assert.deepEqual([r.can_cancel, r.can_roll_back, r.can_abandon, r.can_dismiss], [false, false, false, true]);
  ok(await run({ action: "dismiss" }));
});

// A Deploy to Cloudflare install keeps WEBHOOK_KEY in D1 until `blog deploy` moves it
// (docs/decisions/2026-12-08-first-run-setup.md): the running version has no such secret.
test("a site without the WEBHOOK_KEY secret: the upload inherits only the running secrets and succeeds", async () => {
  const all = fake.state.cf.bindings;
  fake.state.cf.bindings = all.filter((b) => b.type !== "secret_text");
  try {
    await runTo(makeRelease(key, next, { migrations: { "0043_upd_g.sql": "CREATE TABLE upd_g (id INTEGER);\n" } }), "upload_version");
    const r = ok(await step());
    assert.deepEqual([r.status, r.step, r.error], ["running", "deploy_canary", null]);
    const v = fake.state.cf.versions.at(-1);
    assert.equal(v.query, "?bindings_inherit=strict");
    assert.deepEqual(v.metadata.bindings.filter((b) => b.type === "inherit"), [], "nothing inherited that does not exist");
    assert.equal(ok(await run({ action: "rollback", token: CF_TOKEN })).status, "rolled_back");
    ok(await run({ action: "dismiss" }));
  } finally {
    fake.state.cf.bindings = all;
  }
});

test("a run stalled after its bookmark: abandon fails it `stalled` with the bookmark; refused while fresh or leased", async () => {
  await runTo(makeRelease(key, next, { migrations: { "0042_upd_f.sql": "CREATE TABLE upd_f (id INTEGER);\n" } }), "upload_version");
  assert.ok(Number.isInteger(storedRun().moved_at), "every step stamps moved_at");
  refused(await run({ action: "abandon" }), 409, "update.run_busy");
  assert.equal(ok(await call("GET", "/update")).run.can_abandon, false, "fresh");

  await putRun(aged());
  assert.deepEqual([ok(await call("GET", "/update")).run.can_abandon, storedRun().status], [true, "running"]);
  // A Continue still in flight holds the lease (its upload fails 5xx: no progress), so abandon waits.
  fake.state.delay = 800;
  fake.state.cf.failUpload = true;
  const going = step();
  await new Promise((done) => setTimeout(done, 200));
  refused(await run({ action: "abandon" }), 409, "update.run_busy");
  fake.state.delay = 0;
  refused(await going, 502, "update.cloudflare_error");
  assert.equal(ok(await call("GET", "/update")).run.can_abandon, true, "a refused step is no progress");

  const r = ok(await run({ action: "abandon" }));
  assert.deepEqual([r.status, r.step, r.error.code, r.bookmark, r.migrated, r.can_abandon, r.can_dismiss], ["failed", "upload_version", "stalled", fake.state.cf.bookmark, true, false, true]);
  assert.ok(tableExists("upd_f"), "the database changes stay");
  assert.equal(storedRun().completion_jwt, undefined, "working fields dropped");
  const log = d1Sql(w.state, "SELECT detail FROM system_log WHERE kind = 'system.deploy'");
  assert.ok(log.some((l) => l.detail.includes("update.abandoned") && l.detail.includes(fake.state.cf.bookmark)), JSON.stringify(log));
  refused(await run({ action: "start", version: next, token: CF_TOKEN }), 409, "update.rollback_first");
  refused(await run({ action: "abandon" }), 409, "update.run_missing");
  ok(await run({ action: "dismiss" }));
});

test("abandon is refused after the canary (roll back instead) and before the bookmark (cancel instead)", async () => {
  const base = storedRun();
  await putRun(aged({ status: "running", step: "health", error: null, dismissed: false, new_version_id: "0bad0bad-0000-4000-8000-00000000c0de" }));
  const shown = ok(await call("GET", "/update")).run;
  assert.deepEqual([shown.can_abandon, shown.can_roll_back], [false, true]);
  refused(await run({ action: "abandon" }), 409, "update.run_busy");
  await putRun({ ...base, status: "running", step: "upload_assets", error: null, dismissed: false, bookmark: null, migrations_applied: [], moved_at: Date.now() - STALL_MS - 60_000 });
  assert.deepEqual([ok(await call("GET", "/update")).run.can_abandon, storedRun().status], [false, "running"]);
  refused(await run({ action: "abandon" }), 409, "update.run_busy");
  ok(await run({ action: "cancel" }));
});

test("the token is in no answer, log row, Worker output or stored file; at most 10 external calls per request", async () => {
  for (const a of answers) assert.ok(!a.text.includes(CF_TOKEN), `token in answer ${a.text}`);
  assert.ok(!JSON.stringify(d1Sql(w.state, "SELECT * FROM system_log")).includes(CF_TOKEN), "token in log rows");
  assert.ok(!w.log().includes(CF_TOKEN), "token in Worker output");
  for (const f of filesUnder(w.state)) assert.ok(!readFileSync(f).toString("latin1").includes(CF_TOKEN), `token in stored file ${f}`);
  console.log(`max external subrequests per request: ${maxExternal}`);
  assert.ok(maxExternal <= 10, `${maxExternal} external calls in one request`);
});

test("a completion JWT Cloudflare already consumed (a request died before saving the run): a fresh session, not a failed run", async () => {
  // Last in the file: it leaves its run at the canary.
  await runTo(makeRelease(key, next), "upload_version");
  // As after that death: the stored run still holds the token Cloudflare took.
  fake.state.cf.spent.add(storedRun().completion_jwt);
  refused(await step(), 502, "update.cloudflare_error");
  assert.equal(ok(await step()).step, "deploy_canary", "the run goes on");
});
