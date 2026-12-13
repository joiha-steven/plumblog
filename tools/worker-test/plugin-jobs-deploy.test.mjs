// POST /api/v1/plugins/jobs/deploy over HTTP: only an owner (session or owner token) gets
// through; a writer, read, media_clean or demoted owner's token is refused before any
// Cloudflare call or lease, and a pasted Cloudflare token never shows in an answer or the log.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startFake } from "./fake-update.mjs";
import { r2SizeIn, startWorker } from "./harness.mjs";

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
