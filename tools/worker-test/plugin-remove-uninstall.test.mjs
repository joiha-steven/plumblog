// Removing a switched-off plugin with a server part runs its own `uninstall` hook (decision
// 2026-12-15-plugin-remove-runs-uninstall): the plugin Worker is redeployed carrying the part,
// gets `uninstall`, and is redeployed without it. A failed deploy, a token missing or a plugin
// Worker that never answers is logged and the removal still finishes.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startWorker } from "./harness.mjs";
import { fakeJobsCloudflare } from "./jobs-cf-fake.mjs";
import { wrapperSource } from "./jobs-fake.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { NORMAL, cron } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const SESSION = randomBytes(32).toString("base64url");
const DAY = 86_400_000;
const KEY = minisignKey();
// An API token sends its own Cloudflare token with every change that redeploys (test value).
const CF = { token: `cfut_${randomBytes(24).toString("hex")}` };

/** `PushedPlugin::hash_input`, as packages-plugin.test.mjs has it. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

function serverPlugin(name) {
  const server = { entry: "server/index.mjs", api: { min: 1, max: 1 }, events: ["hourly"], permissions: [] };
  const m = { name, id: `test/${name}`, version: "1.0.0", api: { min: 1, max: 1 }, slots: [], server };
  const files = { "plugin.toml.json": JSON.stringify(m), "server/index.mjs": "export default {};\n" };
  return { kind: "plugin", id: m.id, api: 2, name, version: m.version, hash: hashOf(files), files };
}

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', ${sq(sha(OWNER))}, 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(SESSION))}, 1, ${T}, ${T + DAY});`,
  // The removal's deploys use the remembered token (cf.vars), which only an admin session may, with this switch on.
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");

let w, cf;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-jobs-"));
  const main = join(dir, "jobs-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  cf = await fakeJobsCloudflare();
  w = await startWorker({ seedSql, main, vars: { PLUMBLOG_TEST_PAUSES: "1", ...cf.vars } });
  w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY);");
});
after(async () => {
  await w?.stop();
  await cf?.close();
});

async function call(method, path, body, { session = false } = {}) {
  const headers = session ? { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } : { authorization: `Bearer ${OWNER}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/octet-stream" : "application/json";
  const res = await fetch(`${w.url}${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const configure = (c = {}) => fetch(`${w.url}/__jobs/config`, { method: "POST", body: JSON.stringify(c) }).then((r) => r.text());
const seen = () => fetch(`${w.url}/__jobs/seen`).then((r) => r.json());
const uninstalls = async () => (await seen()).events.filter((e) => e.kind === "uninstall").map((e) => e.plugin);
/** System log lines of `kind` since `from` (an id), `[error_code, detail]`. */
const logs = (kind, from) => w.query(`SELECT error_code e, detail d FROM system_log WHERE kind = ${sq(kind)} AND id > ${from} ORDER BY id`).map((r) => [r.e, r.d]);
const lastLog = () => w.query("SELECT coalesce(max(id), 0) n FROM system_log")[0].n;
const removeLine = (from, step) => logs("plugin.changed", from).filter(([, d]) => d.includes("plugin.remove") && d.includes(step));
const packages = (name) => w.query(`SELECT count(*) n FROM packages WHERE id = 'test/${name}'`)[0].n;
const results = (name) => w.query(`SELECT count(*) n FROM plugin_results WHERE plugin = ${sq(name)}`)[0].n;

/** Installs `name`, switches it on (installed in the fake), gives it results, switches it off. */
async function ready(name) {
  const doc = serverPlugin(name);
  assert.equal((await call("POST", "/api/v1/packages/zip", packageZip(Buffer.from(JSON.stringify(doc)), [], KEY))).status, 201);
  assert.equal((await call("PUT", "/api/v1/packages/plugins/active", { id: doc.id, version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", `/api/v1/plugins/${name}`, { enabled: true, ...CF })).status, 204);
  await configure({ installed: { [name]: "1.0.0" } });
  w.exec(`INSERT INTO plugin_results (plugin, key, value_json, updated_at) VALUES (${sq(name)}, 'site', '{}', 0);`);
  assert.equal((await call("PUT", `/api/v1/plugins/${name}`, { enabled: false, ...CF })).status, 204);
  assert.ok(!cf.uploads.at(-1).includes(name), "switching off uploads without the part");
  cf.uploads.length = 0;
  await seen();
}

/** Removes `name` from an admin session: a DELETE carries no token of its own. */
const remove = (name) => call("DELETE", `/api/v1/packages/plugins/test/${name}`, undefined, { session: true });

/** The data and the package are gone, and the answer is the list. */
function gone(name, r) {
  assert.equal(r.status, 200, r.text);
  assert.equal(packages(name), 0, "the package is deleted");
  assert.equal(results(name), 0, "its results are forgotten");
  assert.equal(w.query(`SELECT count(*) n FROM plugin_dispatch WHERE plugin = ${sq(name)}`)[0].n, 0);
}

test("removal uploads the off part once more, sends it uninstall, then uploads without it", async () => {
  await ready("tidy");
  // Cloudflare reaches the new upload only after a few seconds: the hook runs once `info` lists it.
  await configure({ installed: { tidy: "1.0.0" }, carried: { tidy: 3 } });
  await seen();
  const from = lastLog();
  const r = await remove("tidy");
  gone("tidy", r);
  assert.equal(cf.uploads.length, 2, `two uploads: ${JSON.stringify(cf.uploads)}`);
  assert.ok(cf.uploads[0].includes("tidy"), "the first carries the part");
  assert.ok(!cf.uploads[1].includes("tidy"), "the second drops it");
  const got = await seen();
  assert.deepEqual(got.events.filter((e) => e.kind === "uninstall").map((e) => e.plugin), ["tidy"]);
  assert.ok(got.info >= 4, `info is asked until the part is there (${got.info})`);
  assert.ok(logs("plugin.changed", from).some(([, d]) => d.includes("uninstalled")), "the hook's answer is logged");
  assert.deepEqual(removeLine(from, "carry"), [], "no failure logged");
  assert.deepEqual(logs("plugin.unavailable", from), [], "it went live in time");
});

test("the carried part never reached in time: logged at step live, uninstall still goes, 200", async () => {
  await ready("slow");
  await configure({ installed: { slow: "1.0.0" }, carried: { slow: 99 } });
  const from = lastLog();
  gone("slow", await remove("slow"));
  await configure();
  const live = logs("plugin.unavailable", from).filter(([, d]) => d.includes("plugin.remove") && d.includes("live"));
  assert.equal(live.length, 1, JSON.stringify(logs("plugin.unavailable", from)));
  assert.deepEqual(await uninstalls(), ["slow"], "the runtime still drops the tables");
  assert.equal(cf.uploads.length, 2, "carried, then dropped");
});

test("the carry deploy refused by Cloudflare: logged at step carry, the removal still finishes", async () => {
  await ready("refused");
  const from = lastLog();
  cf.failUploads(true);
  try {
    gone("refused", await remove("refused"));
  } finally {
    cf.failUploads(false);
  }
  assert.equal(removeLine(from, "carry").length, 1, JSON.stringify(logs("plugin.changed", from)));
  assert.equal(removeLine(from, "drop").length, 1, "the drop deploy failed too");
  assert.deepEqual(await uninstalls(), ["refused"], "uninstall is still sent: the runtime drops the tables");
});

test("no answer to uninstall: the data is forgotten anyway, logged, 200", async () => {
  await ready("silent");
  await configure({ mode: "hang", installed: { silent: "1.0.0" }, carried: { silent: 0 } });
  const from = lastLog();
  const r = await remove("silent");
  await configure();
  gone("silent", r);
  assert.ok(logs("plugin.changed", from).some(([, d]) => d.includes("forgotten")), JSON.stringify(logs("plugin.changed", from)));
  assert.ok(logs("plugin.unavailable", from).length >= 1, "the missing answer is logged");
  assert.ok(cf.uploads[0].includes("silent") && !cf.uploads.at(-1).includes("silent"));
});

test("the drop deploy failing: logged at step drop, 200", async () => {
  await ready("stuck");
  // The deploy after uninstall fails: the fake runs this on the blog's D1 while it answers.
  await configure({ installed: { stuck: "1.0.0" }, carried: { stuck: 0 }, onUninstall: "INSERT OR IGNORE INTO test_fail (point) VALUES ('plugin:deploy_jobs')" });
  const from = lastLog();
  const r = await remove("stuck");
  w.exec("DELETE FROM test_fail");
  await configure();
  gone("stuck", r);
  assert.deepEqual(removeLine(from, "carry"), []);
  const drop = removeLine(from, "drop");
  assert.equal(drop.length, 1, JSON.stringify(logs("plugin.changed", from)));
  assert.equal(drop[0][0], "update.cloudflare_error");
  assert.equal(cf.uploads.length, 1, "only the carry upload ran");
  // Its code stays in the plugin Worker until the next deploy, but the blog sends a part events
  // only while it is switched on: a cron run sends it nothing (at most `uninstall` again).
  await configure({ installed: { stuck: "1.0.0" } });
  await seen();
  await cron(w, NORMAL);
  const after = (await seen()).events.filter((e) => e.plugin === "stuck" && e.kind !== "uninstall");
  await configure();
  assert.deepEqual(after, [], "no event for the removed part");
});

test("two removals at once (two tabs, a double click): uninstall goes once", async () => {
  await ready("twice");
  await configure({ installed: { twice: "1.0.0" }, carried: { twice: 0 } });
  // The first is held after its `uninstall`, before its delete, while the second runs whole.
  w.exec("INSERT INTO test_pause (point) VALUES ('plugin:remove:sent')");
  const first = remove("twice");
  for (let i = 0; i < 150 && !w.query("SELECT holder FROM test_pause")[0]?.holder; i++) await new Promise((r) => setTimeout(r, 100));
  assert.ok(w.query("SELECT holder FROM test_pause")[0]?.holder, "the first removal holds");
  // A refusal's log claim three minutes into the removal runs `claim_log_minute`'s sweep (rows
  // older than the minute before): the removal's own claim must still hold.
  w.exec(`DELETE FROM log_claims WHERE minute < ${Math.floor(Date.now() / 60_000) + 3 - 1}`);
  const second = await remove("twice");
  w.exec("UPDATE test_pause SET released = 1");
  const done = await first;
  w.exec("DELETE FROM test_pause");
  await configure();
  assert.deepEqual(await uninstalls(), ["twice"], "uninstall is sent once");
  gone("twice", done);
  assert.equal(second.status, 409, second.text);
  assert.equal(second.json.error, "update.run_busy", second.text);
  assert.equal(w.query("SELECT count(*) n FROM log_claims WHERE key LIKE 'plugin.remove:test/twice#%'")[0].n, 0, "the claim is let go");
});

// version-moves: PackagePluginRemoveWithToken
test("the CLI's removal with its own Cloudflare token in the body: the hook runs", async () => {
  await ready("cli");
  await configure({ installed: { cli: "1.0.0" }, carried: { cli: 0 } });
  const from = lastLog();
  gone("cli", await call("POST", "/api/v1/packages/plugins/test/cli", CF));
  await configure();
  assert.equal(cf.uploads.length, 2, "carried, then dropped");
  assert.ok(cf.uploads[0].includes("cli") && !cf.uploads[1].includes("cli"));
  assert.deepEqual(await uninstalls(), ["cli"]);
  assert.ok(logs("plugin.changed", from).some(([, d]) => d.includes("uninstalled")), "the hook's answer is logged");
  assert.deepEqual(removeLine(from, "carry"), [], "no refusal logged");
  assert.doesNotMatch(w.query("SELECT coalesce(plugin_packages, '') p FROM site")[0].p, /test\/cli/, "gone from the active set");
});

test("an API token (no remembered token for it): carry refused and logged, removal completes", async () => {
  await ready("bare");
  const from = lastLog();
  gone("bare", await call("DELETE", "/api/v1/packages/plugins/test/bare"));
  const carry = removeLine(from, "carry");
  assert.equal(carry.length, 1, JSON.stringify(logs("plugin.changed", from)));
  assert.equal(carry[0][0], "update.token_missing");
  assert.deepEqual(removeLine(from, "drop"), [], "nothing was uploaded, so nothing to drop");
  assert.deepEqual(cf.uploads, [], "the remembered token is never used for an API token");
  assert.deepEqual(await uninstalls(), ["bare"]);
});
