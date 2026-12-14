// A plugin package with a server part (decision 2026-12-13-plugin-worker): it installs, the lists
// show what it would do, a Paid-only part is refused on Free, an unknown event still loads, and a
// failed jobs rebuild (injected through test_fail) undoes a switch-on or a Use; a switch-off or a
// stop stands (decision 2026-12-14-plugin-off-always-works).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { fakeJobsCloudflare } from "./jobs-cf-fake.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";

const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const TOK = `plb_${randomBytes(32).toString("base64url")}`;
const KEY = minisignKey();
const SESSION = randomBytes(32).toString("base64url");
// An API token sends its own Cloudflare token with every change that redeploys (test value).
const CF = { token: `cfut_${randomBytes(24).toString("hex")}` };
/** `PushedPlugin::hash_input`: lengths in bytes, paths in order. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

function zip(name, version, server) {
  const id = `test/${name}`;
  const m = {
    name,
    id,
    version,
    api: { min: 1, max: 1 },
    slots: ["body_end"],
    capabilities: { hosts: ["cdn.example.com"] },
    server: { entry: "server/jobs.mjs", api: { min: 1, max: 1 }, events: ["daily"], permissions: ["posts.read"], hosts: ["api.example.com"], ...server },
  };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": `<p>${version}</p>`, "server/jobs.mjs": `export default {}; // ${version}\n` };
  const doc = { kind: "plugin", id, api: 2, name, version, hash: hashOf(files), files };
  return packageZip(Buffer.from(JSON.stringify(doc)), [], KEY);
}

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(TOK)}', 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
].join("\n");

let w, cf;
before(async () => {
  cf = await fakeJobsCloudflare();
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_PAUSES: "1", ...cf.vars } });
  w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY);");
});
after(async () => {
  await w?.stop();
  await cf?.close();
});

async function call(method, path, { body, raw, session } = {}) {
  const headers = session ? { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } : { authorization: `Bearer ${TOK}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw !== undefined) headers["content-type"] = "application/octet-stream";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const install = (name, version, server) => call("POST", "/packages/zip", { raw: zip(name, version, server) });
const use = (name, version) => call("PUT", "/packages/plugins/active", { body: { id: `test/${name}`, version, ...CF } });
const off = (name) => call("PUT", "/packages/plugins/active", { body: { id: `test/${name}`, off: true, ...CF } });
const enable = (name, enabled) => call("PUT", `/plugins/${name}`, { body: { enabled, ...CF } });
const row = async (name) => (await call("GET", "/plugins")).json.plugins.find((p) => p.name === name);
const enabledInD1 = (name) => w.query(`SELECT enabled FROM plugins WHERE id = '${name}'`)[0]?.enabled ?? 0;
const active = (name) => w.query(`SELECT version FROM packages WHERE id = 'test/${name}' AND status = 'active'`)[0]?.version ?? null;
const plan = (value) => w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('cloudflare_plan', '"${value}"', ${T})`);
const failDeploy = () => w.exec("INSERT OR IGNORE INTO test_fail (point) VALUES ('plugin:deploy_jobs')");
const deployWorks = () => w.exec("DELETE FROM test_fail");

test("a server part installs, is listed before and after use, and a failed rebuild undoes each change", async () => {
  let r = await install("mailer", "1.0.0");
  assert.equal(r.status, 201, r.text);
  const facts = { events: ["daily"], hosts: ["api.example.com"], permissions: ["posts.read"], plan: "free" };
  assert.deepEqual(r.json.server, facts);
  assert.deepEqual((await call("GET", "/packages")).json.packages.find((p) => p.id === "test/mailer").server, facts);
  r = await install("mailer", "2.0.0", { events: ["hourly"] });
  assert.equal(r.status, 201, r.text);
  // In use but switched off: nothing of it runs, so nothing is rebuilt.
  failDeploy();
  assert.equal((await use("mailer", "1.0.0")).status, 200);
  assert.deepEqual((await row("mailer")).server, { ...facts, browser_hosts: ["cdn.example.com"], locked: null, problem: null, first: true });

  r = await enable("mailer", true);
  assert.equal(r.json?.error, "update.cloudflare_error", r.text);
  assert.equal(enabledInD1("mailer"), 0, "a failed enable is undone");
  deployWorks();
  // The deploy route's rules (decision 2026-12-13-admin-switch-gates-sessions): an API token never gets the remembered
  // token, and an admin session writes nothing to Cloudflare while updates from the admin are off.
  r = await call("PUT", "/plugins/mailer", { body: { enabled: true } });
  assert.equal(r.json?.error, "update.token_missing", r.text);
  assert.equal(enabledInD1("mailer"), 0, "an enable without its own token is undone");
  r = await call("PUT", "/plugins/mailer", { body: { enabled: true, ...CF }, session: true });
  assert.equal(r.status, 403, r.text);
  assert.equal(r.json?.error, "update.admin_disabled", r.text);
  assert.equal(enabledInD1("mailer"), 0, "a refused session enable is undone");
  assert.equal((await enable("mailer", true)).status, 204);

  failDeploy();
  r = await enable("mailer", false);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { redeploy: { error: "update.cloudflare_error" } }, "off, and the redeploy left to retry");
  assert.equal(enabledInD1("mailer"), 0, "a switch-off stands when its redeploy fails");
  assert.equal((await row("mailer")).enabled, false);
  deployWorks();
  assert.equal((await enable("mailer", true)).status, 204);
  failDeploy();

  r = await use("mailer", "2.0.0");
  assert.equal(r.json?.error, "update.cloudflare_error", r.text);
  assert.equal(active("mailer"), "1.0.0", "a failed Use puts the version back");
  r = await off("mailer");
  assert.equal(r.status, 200, r.text);
  assert.equal(active("mailer"), null, "a stop stands when its redeploy fails");
  deployWorks();
  assert.equal((await use("mailer", "1.0.0")).status, 200);
  failDeploy();
  const logged = w.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'plugin.changed' AND error_code = 'update.cloudflare_error'")[0].n;
  assert.ok(logged >= 4, `each failure is in the system log: ${logged}`);

  deployWorks();
  assert.equal((await use("mailer", "2.0.0")).status, 200);
  assert.equal(active("mailer"), "2.0.0");
  assert.deepEqual((await row("mailer")).server.events, ["hourly"]);
  assert.equal((await enable("mailer", false)).status, 204);
});

test("a Paid-only part is refused on Free, at install and at the switch", async () => {
  plan("free");
  let r = await install("heavy", "1.0.0", { plan: "paid" });
  assert.equal(r.json?.error, "plugin.needs_paid", r.text);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM packages WHERE id = 'test/heavy'")[0].n, 0);

  plan("paid");
  assert.equal((await install("heavy", "1.0.0", { plan: "paid" })).status, 201);
  assert.equal((await use("heavy", "1.0.0")).status, 200);
  plan("free");
  r = await enable("heavy", true);
  assert.equal(r.json?.error, "plugin.needs_paid", r.text);
  assert.equal(enabledInD1("heavy"), 0);
  assert.equal((await row("heavy")).server.locked, "plan");
});

test("an unknown event and key still load the plugin, and the problem is logged", async () => {
  const r = await install("future", "1.0.0", { events: ["daily", "post.deleted"], queue: true });
  assert.equal(r.status, 201, r.text);
  assert.equal((await use("future", "1.0.0")).status, 200);
  assert.deepEqual((await row("future")).server.events, ["daily"]);
  await w.waitLog(/plugin\.server_problem package=test\/future@1\.0\.0/);
});

test("a plugin gone from the build but stored on can always be switched off, even while redeploys fail", async () => {
  w.exec(`INSERT OR REPLACE INTO plugins (id, enabled, disabled_reason, updated_at) VALUES ('ghost', 1, NULL, ${T})`);
  assert.equal((await row("ghost")).available, false);
  failDeploy();
  try {
    const r = await enable("ghost", false);
    assert.equal(r.status, 204, r.text);
    assert.equal(enabledInD1("ghost"), 0);
    assert.equal((await enable("ghost", true)).json?.error, "store.not_found", "a gone plugin cannot be switched on");
  } finally {
    deployWorks();
  }
});

test("a switch-on racing another deploy's lease is turned away before it writes anything", async () => {
  w.exec("DELETE FROM test_fail; DELETE FROM test_pause; INSERT INTO test_pause (point) VALUES ('plugin:deploy_jobs:leased')");
  const before = w.query("SELECT enabled, updated_at FROM plugins WHERE id = 'mailer'").map((r) => ({ ...r }));
  const held = call("POST", "/plugins/jobs/deploy", { body: CF });
  try {
    for (let i = 0; i < 80 && !w.query("SELECT holder FROM test_pause")[0]?.holder; i++) await new Promise((ok) => setTimeout(ok, 100));
    assert.ok(w.query("SELECT holder FROM test_pause")[0]?.holder, "the deploy holds at plugin:deploy_jobs:leased");
    const r = await enable("mailer", true);
    assert.equal(r.status, 409, r.text);
    assert.equal(r.json?.error, "update.run_busy");
    assert.deepEqual(w.query("SELECT enabled, updated_at FROM plugins WHERE id = 'mailer'").map((x) => ({ ...x })), before, "the flag was never written");
  } finally {
    w.exec("UPDATE test_pause SET released = 1");
  }
  assert.equal((await held).status, 200);
  w.exec("DELETE FROM test_pause");
  assert.equal((await enable("mailer", true)).status, 204, "once the lease is free the switch works");
  assert.equal((await enable("mailer", false)).status, 204);
});
