// POST /api/v1/plugins/jobs/deploy over HTTP: only an owner (session or owner token) gets
// through; a writer, read, media_clean or demoted owner's token is refused before any
// Cloudflare call or lease, and a pasted Cloudflare token never shows in an answer or the log.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startFake } from "./fake-update.mjs";
import { r2SizeIn, startWorker } from "./harness.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { r2Row } from "./r2.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const PATH = "/api/v1/plugins/jobs/deploy";
const LEASE = "_plumblog/update/lease.json";
// A Cloudflare token as the owner pastes it (test value; the fake accepts nothing).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const TOK = { owner: plb(), writer: plb(), read: plb(), clean: plb(), demoted: plb() };
const OWNER_SESSION = randomBytes(32).toString("base64url");

// Users: 1 owner, 2 writer, 3 an owner since demoted to writer (its owner token stays).
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T}), ` +
    `(3, 'dana', 'dana', 'Dana', 'writer', NULL, NULL, ${T}, ${T});`,
  "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES " +
    [
      [1, "owner", TOK.owner, "owner"],
      [2, "writer", TOK.writer, "writer"],
      [1, "read", TOK.read, "read"],
      [1, "clean", TOK.clean, "media_clean"],
      [3, "demoted", TOK.demoted, "owner"],
    ]
      .map(([u, n, t, s]) => `(${u}, '${n}', '${sha(t)}', '${s}', ${T}, NULL, NULL)`)
      .join(", ") +
    ";",
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  // The owner's "Allow updates from the admin" switch, on: the deploy writes to Cloudflare.
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");

let fake, w;
before(async () => {
  fake = await startFake();
  // No UPDATE_TOKEN: nothing remembered. Every Cloudflare call would reach the fake.
  // PLUMBLOG_TEST_PAUSES: the test_fail hook is live (test_hooks.rs).
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_PAUSES: "1" } });
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

/** One deploy call; `bearer` an API token, `cookie` a session, `body` the JSON body. */
async function deploy({ bearer, cookie, body = { token: CF_TOKEN } } = {}) {
  const headers = { origin: w.url, "content-type": "application/json" };
  if (bearer) headers.authorization = `Bearer ${bearer}`;
  if (cookie) headers.cookie = `__Host-plumblog_session=${cookie}`;
  const res = await fetch(w.url + PATH, { method: "POST", headers, body: JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

/** Nothing reached Cloudflare and no lease was taken. */
function nothingChanged(what) {
  assert.equal(fake.calls.length, 0, `${what}: ${JSON.stringify(fake.calls.map((c) => c.path))}`);
  assert.equal(r2SizeIn(w.state, LEASE), null, `${what}: a lease was written`);
}

test("anonymous is refused with 401", async () => {
  const r = await deploy();
  assert.equal(r.status, 401, r.text);
  assert.deepEqual(r.json, { error: "auth.unauthenticated" });
  nothingChanged("anonymous");
});

for (const [name, key] of [
  ["a writer token", "writer"],
  ["a read token", "read"],
  ["a media_clean token", "clean"],
  ["a demoted owner's owner token", "demoted"],
]) {
  test(`${name} is refused with 403 and changes nothing`, async () => {
    const r = await deploy({ bearer: TOK[key] });
    assert.equal(r.status, 403, r.text);
    assert.deepEqual(r.json, { error: "auth.forbidden" });
    assert.ok(!r.text.includes(CF_TOKEN));
    nothingChanged(name);
  });
}

test("an owner token with no Cloudflare token gets through and is told one is missing", async () => {
  for (const body of [{}, { token: "   " }]) {
    const r = await deploy({ bearer: TOK.owner, body });
    assert.equal(r.status, 400, r.text);
    assert.deepEqual(r.json, { error: "update.token_missing" });
  }
  nothingChanged("token missing");
});

test("an owner session is let through too", async () => {
  const r = await deploy({ cookie: OWNER_SESSION, body: {} });
  assert.equal(r.status, 400, r.text);
  assert.deepEqual(r.json, { error: "update.token_missing" });
});

test("a pasted token never shows in the answer or the log when the deploy fails", async () => {
  // The test-only tables the failure hook reads (test_hooks.rs), as plugin-marker.test.mjs makes them.
  w.exec(
    "CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); " +
      "CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); INSERT INTO test_fail (point) VALUES ('plugin:deploy_jobs');",
  );
  try {
    const from = w.log().length;
    const r = await deploy({ bearer: TOK.owner });
    assert.equal(r.status, 502, r.text);
    assert.deepEqual(r.json, { error: "update.cloudflare_error" });
    const log = await w.waitLog("plugin.jobs_deploy_failed", { from });
    assert.ok(!log.includes(CF_TOKEN), "the token is in the log");
  } finally {
    w.exec("DELETE FROM test_fail");
  }
  nothingChanged("injected failure");
});

// Last: it reaches the fake, so the "nothing reached Cloudflare" checks above stay true.
test("an owner's pasted token reaches Cloudflare only as the bearer, and the lease is freed", async () => {
  const from = w.log().length;
  const r = await deploy({ bearer: TOK.owner });
  // The fake knows no token, so Cloudflare refuses it.
  assert.equal(r.status, 400, r.text);
  assert.deepEqual(r.json, { error: "update.token_rejected" });
  assert.ok(fake.calls.length > 0, "no Cloudflare call");
  for (const c of fake.calls) assert.equal(c.headers.authorization, `Bearer ${CF_TOKEN}`, c.path);
  const log = await w.waitLog("plugin.jobs_deploy_failed", { from });
  assert.ok(!log.includes(CF_TOKEN), "the token is in the log");
  // A freed lease: a second deploy runs again instead of answering update.run_busy.
  const again = await deploy({ bearer: TOK.owner });
  assert.deepEqual(again.json, { error: "update.token_rejected" });
});

test("with updates from the admin switched off, the admin's deploy is refused before any lease or Cloudflare call; an owner token is not", async () => {
  const before = fake.calls.length;
  // The tests above freed a lease (`holder: null`): it must stay that very object.
  const lease = r2Row(w, LEASE);
  w.exec("UPDATE settings SET value_json = 'false' WHERE key = 'admin_updates'");
  try {
    for (const body of [{ token: CF_TOKEN }, {}]) {
      const r = await deploy({ cookie: OWNER_SESSION, body });
      assert.equal(r.status, 403, r.text);
      assert.deepEqual(r.json, { error: "update.admin_disabled" });
    }
    // Writers and narrow tokens stay refused for want of the permission, switch or no switch.
    for (const bearer of [TOK.writer, TOK.read, TOK.clean, TOK.demoted]) {
      assert.equal((await deploy({ bearer })).status, 403);
    }
    // The updater's own start is refused with the same code: one switch, one answer.
    const run = await fetch(`${w.url}/api/v1/update/run`, {
      method: "POST",
      headers: { origin: w.url, "content-type": "application/json", cookie: `__Host-plumblog_session=${OWNER_SESSION}` },
      body: JSON.stringify({ action: "start", version: "9.9.9", token: CF_TOKEN }),
    });
    assert.deepEqual(await run.json(), { error: "update.admin_disabled" });
  } finally {
    w.exec("UPDATE settings SET value_json = 'true' WHERE key = 'admin_updates'");
  }
  assert.equal(fake.calls.length, before, "a Cloudflare call while switched off");
  assert.deepEqual(r2Row(w, LEASE), lease, "a lease was written while switched off");
  // The `blog` CLI's owner token carries its own Cloudflare token: the admin's switch does not
  // hold it back, so it reaches Cloudflare (whose fake refuses the token).
  w.exec("UPDATE settings SET value_json = 'false' WHERE key = 'admin_updates'");
  try {
    assert.deepEqual((await deploy({ bearer: TOK.owner })).json, { error: "update.token_rejected" });
  } finally {
    w.exec("UPDATE settings SET value_json = 'true' WHERE key = 'admin_updates'");
  }
  // Switched back on: it runs again (the fake refuses the token).
  assert.deepEqual((await deploy({ bearer: TOK.owner })).json, { error: "update.token_rejected" });
});

/** `PushedPlugin::hash_input`, as packages-plugin.test.mjs builds it. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return createHash("sha256").update(Buffer.concat(parts)).digest("hex");
}

/** Installs plugin package `id` through the real zip route, as the owner. */
async function install(id) {
  const name = id.split("/")[1];
  const m = { name, id, version: "1.0.0", api: { min: 1, max: 1 }, slots: ["body_end"] };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": "<p>racer</p>" };
  const doc = { kind: "plugin", id, api: 2, name, version: "1.0.0", hash: hashOf(files), files };
  const zip = packageZip(Buffer.from(JSON.stringify(doc)), [], minisignKey());
  const headers = { authorization: `Bearer ${TOK.owner}`, "content-type": "application/octet-stream" };
  const res = await fetch(`${w.url}/api/v1/packages/zip`, { method: "POST", headers, body: zip });
  return { status: res.status, text: await res.text() };
}

/** Polls (bounded) until `ok()` holds. */
async function until(ok, what, ms = 8_000) {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() > end) throw new Error(`timed out: ${what}`);
    await new Promise((r) => setTimeout(r, 25));
  }
}

// The race #874 closed: a deploy that read which plugins are present before it held the lease
// could take a plugin installed meanwhile as removed, and `uninstall` drops its tables.
test("a deploy holding the lease turns a second one away, and reads the plugins only once it holds it", async () => {
  w.exec(
    "CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause; " +
      "CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail; " +
      "INSERT INTO test_pause (point) VALUES ('plugin:deploy_jobs:leased');",
  );
  const from = w.log().length;
  const held = deploy({ bearer: TOK.owner });
  try {
    await until(() => w.query("SELECT holder FROM test_pause")[0]?.holder, "the deploy holds at plugin:deploy_jobs:leased");
    assert.ok(r2SizeIn(w.state, LEASE) > 0, "the held deploy has no lease");
    const calls = fake.calls.length;
    const second = await deploy({ bearer: TOK.owner });
    assert.equal(second.status, 409, second.text);
    assert.deepEqual(second.json, { error: "update.run_busy" });
    assert.equal(fake.calls.length, calls, "the turned-away deploy called Cloudflare");
    const p = await install("test/racer");
    assert.ok(p.status >= 200 && p.status < 300, `install: ${p.status} ${p.text}`);
  } finally {
    w.exec("UPDATE test_pause SET released = 1");
  }
  const r = await held;
  w.exec("DELETE FROM test_pause");
  assert.deepEqual(r.json, { error: "update.token_rejected" });
  const line = (await w.waitLog("plugin.jobs_read", { from })).split("\n").find((l) => l.includes("plugin.jobs_read"));
  const known = /known=(\S*)/.exec(line)?.[1].split(",") ?? [];
  assert.ok(known.includes("racer"), `the plugin installed while the deploy waited is taken as gone: ${line}`);
});
