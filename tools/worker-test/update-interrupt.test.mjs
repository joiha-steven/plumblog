// An admin update interrupted after its migrations ran, before the new version is confirmed
// (#650): the golden sample (fixtures/upgrade/site.json) is built on this tree's Worker, then the
// admin updater (guides/update.md) runs a release whose migrations add a column to `posts` and a
// table, against the fake GitHub and Cloudflare API (fake-update.mjs), and stops after `migrate`
// as a closed tab would. Checked: readers get the old site, item for item, mid-migration and
// after it; the reopened page finds the run and names its step, restore point and what it
// allows; Continue finishes it and the sample compares clean; Stop on a second such run ends it
// `stalled` with the restore point and the admin's restore command. The CLI's interrupted deploy
// is not here (crates/cli tests). Time Travel cannot run locally: the bookmark is the fake's, and
// the restore itself is `blog rollback --db`'s own test.
// The limit: the migrations here are made up and only add, and the readers are served by this
// tree's Worker. This does NOT prove that the previous release's Worker survives this tree's real
// migrations; that is #684 (an additive-only migrations check and an N-1 Worker test).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import { holdsRestorePoint, restoreCommand, showsRestorePoint } from "../../web/admin/src/update/logic.ts";
import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { diff, report, snapshot } from "./golden-check.mjs";
import { buildSite, client, turnstileStub } from "./golden-site.mjs";
import { d1Sql, r2File, startWorker, wrangler } from "./harness.mjs";

const T = Date.now();
const CODE = "golden-update-setup-code";
const sq = (s) => `'${s.replaceAll("'", "''")}'`;
const seedSql = (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
  ('origin', ${sq(JSON.stringify(url))}, ${T}),
  ('setup_code_hash', ${sq(JSON.stringify(createHash("sha256").update(CODE).digest("hex")))}, ${T}),
  ('setup_code_expires_at', '${T + 86_400_000}', ${T}),
  ('turnstile_site_key', '"1x00000000000000000000AA"', ${T}),
  ('admin_updates', 'true', ${T})
  ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`;
// A Cloudflare token as the owner pastes it (test value, accepted only by the fake).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const WINDOW_MS = 6000;
const STALL_MS = 600_000; // update-state.mjs STALL_MS
// What the test release's migrations add; every other difference fails.
const ADDED = { "post upd_note": "the first test release adds this column (NULL on every row)", "post upd_note_2": "the second one adds this",
  ...Object.fromEntries(["cloudflare_plan", "cloudflare_plan_detected"].map((k) => [`setting ${k}`, "the update records the plan its upload was answered with (#901)"])) };
const migrations = (n) => ({
  [`9${n}01_upd_interrupt_a.sql`]: `ALTER TABLE posts ADD COLUMN ${n === 1 ? "upd_note" : "upd_note_2"} TEXT;\n`,
  [`9${n}02_upd_interrupt_b.sql`]: `CREATE TABLE upd_interrupt_${n} (id INTEGER PRIMARY KEY, note TEXT);\n`,
});

const key = makeKey();
let stub, fake, w, cookie, running, beforeSnap;
const vars = () => ({ PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub, PLUMBLOG_TEST_HEALTH_WINDOW_MS: String(WINDOW_MS), TURNSTILE_SECRET: "stub-secret-value", TURNSTILE_VERIFY_URL: stub.url });
const out = {};

before(async () => {
  stub = await turnstileStub();
  fake = await startFake();
  w = await startWorker({ seedSql, vars: vars() });
  const siteId = (await (await fetch(`${w.url}/api/auth/params`)).json()).site_id;
  cookie = `__Host-plumblog_session=${(await buildSite(w, { code: CODE, siteId, packages: true })).cookie}`;
  beforeSnap = await snapshot({ state: w.state, url: w.url });
  running = ok(await call("GET", "/update")).running;
  fake.state.cf.token = CF_TOKEN;
  // wrangler dev runs one version: the probe reaches the "new" one when it is the dev Worker's own.
  fake.state.cf.newVersionId = running.version_id;
});
after(async () => {
  if (process.env.GOLDEN_DUMP) writeFileSync(process.env.GOLDEN_DUMP, JSON.stringify(out, null, 1));
  await w?.stop();
  await fake?.close();
  stub?.close();
});

/** One admin API call with the owner's session, as the Update page makes it. */
async function call(method, path, body, extra = {}) {
  const headers = { cookie, origin: w.url, ...extra };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const ok = (r) => (assert.equal(r.status, 200, r.text), r.json);
const run = (body) => call("POST", "/update/run", body);
const step = (seen) => run({ action: "next", token: CF_TOKEN, ...(seen ? { seen } : {}) });
const shown = async () => ok(await call("GET", "/update")).run;

/** Starts a run of `release` and steps it until `until` (and, for `migrate`, `files` done). */
async function runTo(release, version, until, files = null) {
  fake.state.release = release;
  let r = ok(await run({ action: "start", version, token: CF_TOKEN }));
  const there = () => r.step === until && (files === null || r.detail?.files_done === files);
  for (let i = 0; i < 30 && !there(); i++) r = ok(await step());
  assert.ok(there(), JSON.stringify(r));
  return r;
}

/** What readers get now against before the update: the golden comparison, plus each reader status. */
async function readers(when) {
  const now = await snapshot({ state: w.state, url: w.url });
  const lines = diff(beforeSnap, now, ADDED);
  const statuses = Object.values(now).filter((o) => "reader_status" in o).map((o) => o.reader_status);
  out[when] = { report: report(`readers ${when}`, beforeSnap, lines), statuses };
  console.log(`${out[when].report}\n  reader statuses: ${[...new Set(statuses)].join(", ")} over ${statuses.length} pages and feeds`);
  return { lines, statuses };
}

function storedRun() {
  const db = new DatabaseSync(r2File(w.state), { readOnly: true });
  const { blob_id: id } = db.prepare("SELECT blob_id FROM _mf_objects WHERE key = '_plumblog/update/run.json'").get();
  db.close();
  const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : [join(dir, e.name)]));
  return JSON.parse(readFileSync(files(w.state).find((p) => basename(p) === id)).toString());
}

/** The tab closed for longer than the stall limit: run.json as if no step ran since (R2 is written by wrangler only while no Worker runs). */
async function ageRun() {
  const state = w.state;
  const aged = { ...storedRun(), moved_at: Date.now() - STALL_MS - 60_000 };
  await w.stop({ keepState: true });
  const file = join(state, "aged-run.json");
  writeFileSync(file, JSON.stringify(aged));
  wrangler(["r2", "object", "put", "plumblog-dev/_plumblog/update/run.json", "--file", file, "--local", "--persist-to", state]);
  // A new local URL: the stored origin follows it, as the site's one address would stay.
  w = await startWorker({ state, vars: vars(), seedSql: (url) => `UPDATE settings SET value_json = ${sq(JSON.stringify(url))} WHERE key = 'origin';` });
}

const applied = () => d1Sql(w.state, "SELECT name FROM d1_migrations WHERE name LIKE '9%upd_interrupt%' ORDER BY name").map((r) => r.name);
const next = () => bump(running.version, 1);

test("mid-migration and after it, before the new version: readers get the old site, item for item, never a 500", async () => {
  await runTo(makeRelease(key, next(), { migrations: migrations(1) }), next(), "migrate", 1);
  assert.deepEqual(applied(), ["9101_upd_interrupt_a.sql"], "one of two files applied");
  const mid = await readers("after 1 of 2 migrations");
  assert.deepEqual(mid.lines, []);
  assert.ok(mid.statuses.every((s) => s < 500), JSON.stringify(mid.statuses));

  const r = ok(await step());
  assert.equal(r.step, "upload_version", "every migration ran; the version is next");
  assert.deepEqual(applied(), ["9101_upd_interrupt_a.sql", "9102_upd_interrupt_b.sql"]);
  // The tab closes here. Readers are served by the old code on the new schema.
  const done = await readers("after all migrations, before the version");
  assert.deepEqual(done.lines, []);
  assert.ok(done.statuses.every((s) => s < 500), JSON.stringify(done.statuses));
});

test("the reopened page finds the run: its step, restore point and what it allows", async () => {
  const r = await shown();
  out.reopened = r;
  console.log(`# reopened: ${JSON.stringify(r)}`);
  assert.deepEqual([r.status, r.step, r.migrated, r.bookmark], ["running", "upload_version", true, fake.state.cf.bookmark]);
  assert.deepEqual([r.can_cancel, r.can_abandon, r.can_roll_back], [false, false, false], "fresh: Continue only");
  assert.deepEqual(storedRun().migrations_applied, ["9101_upd_interrupt_a.sql", "9102_upd_interrupt_b.sql"]);
  assert.equal(showsRestorePoint(r), true, "the page shows the restore point");
});

test("Continue finishes the run: promoted, done, and the sample compares clean", async () => {
  let r = ok(await step());
  for (let i = 0; i < 40 && r.status === "running"; i++) {
    if (r.step === "health" && r.probe) {
      const p = r.probe;
      ok(await call("POST", "/update/probe", { nonce: p.nonce }, { [p.header]: p.value }));
      r = ok(await step({ status: 200, version: null }));
    } else r = ok(await step());
  }
  assert.deepEqual([r.status, r.step, r.error], ["done", "cleanup", null], JSON.stringify(r));
  const { lines } = await readers("after Continue");
  assert.deepEqual(lines, []);
});

test("Stop on a run left after its migrations: stalled, with the restore point and its command", async () => {
  const version = bump(next(), 1);
  await runTo(makeRelease(key, version, { migrations: migrations(2) }), version, "upload_version");
  assert.deepEqual(applied().filter((n) => n.startsWith("92")), ["9201_upd_interrupt_a.sql", "9202_upd_interrupt_b.sql"]);
  await ageRun();
  assert.equal((await shown()).can_abandon, true, "Stop this update is offered after the stall limit");
  const r = ok(await run({ action: "abandon" }));
  out.stopped = r;
  console.log(`# stopped: ${JSON.stringify(r)}`);
  assert.deepEqual([r.status, r.step, r.error?.code, r.migrated, r.bookmark], ["failed", "upload_version", "stalled", true, fake.state.cf.bookmark]);
  assert.ok(holdsRestorePoint(r) && showsRestorePoint(r), "the page keeps the restore point and Done, start over");
  const command = restoreCommand(r.bookmark);
  out.command = command;
  console.log(`# the page's command: ${command}`);
  assert.equal(command, `blog rollback --db ${fake.state.cf.bookmark} --yes`);
  // The database changes stay until the owner restores; readers still get the old site.
  const { lines, statuses } = await readers("after Stop");
  assert.deepEqual(lines, []);
  assert.ok(statuses.every((s) => s < 500));
  ok(await run({ action: "dismiss" }));
});
