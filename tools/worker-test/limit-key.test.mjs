// The limiter rows name no address (docs/ARCHITECTURE.md, Users and auth): their keys are an
// HMAC under a key outside D1, so trying every IPv4 against a copy of the table finds nothing;
// a site without LIMIT_KEY derives one from WEBHOOK_KEY, and one with neither makes its own
// in generated_keys (never a bare hash); and a rotation
// carries a count in its window to the new key, so it frees nobody.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { limitKey, startWorker } from "./harness.mjs";

const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const T = Date.now();
const WINDOW = 15 * 60 * 1000;
const WEBHOOK_KEY = randomBytes(32).toString("base64");
const IP = "203.0.113.7";
const IP2 = "203.0.113.8";
const IP3 = "203.0.113.9";
const MADE = randomBytes(32).toString("hex");
let plain, fallback, rotated, late, none, handSet;
// Every started worker, so a failed start still stops the ones before it.
const workers = [];

const epochSeed = (epoch, at) => `INSERT INTO settings (key, value_json, updated_at) VALUES ('limit_key_epoch', ${sq(JSON.stringify({ epoch, at }))}, ${T});`;
const row = (key, count, start) => `INSERT INTO login_failures (key_hash, count, window_start) VALUES (${sq(key)}, ${count}, ${start});`;

// Started one after another: five wrangler dev instances starting at once on a 2-core CI runner
// missed the 60 s ready timeout on every main run after #341.
before(async () => {
  const configs = [
    {},
    { vars: { LIMIT_KEY: null, WEBHOOK_KEY } },
    // Rotated a minute ago. IP is locked under epoch 0 (20 failures, window open); IP2's old
    // window has ended; IP3 has 2 failures under epoch 0.
    {
      seedSql: [
        epochSeed(1, T - 60_000),
        row(limitKey("ip:" + IP, { epoch: 0 }), 20, T - 1000),
        row(limitKey("ip:" + IP2, { epoch: 0 }), 20, T - WINDOW - 5000),
        row(limitKey("ip:" + IP3, { epoch: 0 }), 2, T - 2000),
      ].join("\n"),
    },
    // Rotated an hour ago: the previous key is no longer read.
    { seedSql: [epochSeed(1, T - 3_600_000), row(limitKey("ip:" + IP, { epoch: 0 }), 20, T - 1000)].join("\n") },
    // Neither secret.
    // The dev config sets a WEBHOOK_KEY; a blank one counts as none.
    { vars: { LIMIT_KEY: null, WEBHOOK_KEY: "" } },
    // A button install whose Worker made LIMIT_KEY, then got a WEBHOOK_KEY secret by hand.
    { vars: { LIMIT_KEY: null, WEBHOOK_KEY }, seedSql: `INSERT INTO generated_keys (name, value, created_at) VALUES ('LIMIT_KEY', '${MADE}', ${T});` },
  ];
  for (const c of configs) workers.push(await startWorker(c));
  [plain, fallback, rotated, late, none, handSet] = workers;
});
after(async () => {
  await Promise.all(workers.map((w) => w.stop()));
});

const login = (w, ip, name = "nobody") =>
  fetch(`${w.url}/api/auth/login`, {
    method: "POST",
    headers: { origin: w.url, "content-type": "application/json", "cf-connecting-ip": ip },
    body: JSON.stringify({ login: name, password: randomBytes(32).toString("base64url") }),
  });
const keys = (w) => w.query("SELECT key_hash, count FROM login_failures WHERE key_hash <> 'global' ORDER BY key_hash");

test("limiter keys are HMACs outside D1: no bare hash of the address or the login is stored", async () => {
  assert.equal((await login(plain, IP)).status, 401);
  const rows = keys(plain).map((r) => r.key_hash);
  assert.deepEqual(rows, [limitKey("ip:" + IP), limitKey("login:nobody")].sort());
  // What a thief with the table would try first: the SHA-256 of "ip:<every address>".
  for (const bare of [sha256hex("ip:" + IP), sha256hex("login:nobody")]) assert.ok(!rows.includes(bare), "a bare hash of the address or login is stored");
  assert.ok(rows.every((k) => /^[0-9a-f]{64}$/.test(k)));
});

test("a site without LIMIT_KEY derives its key from WEBHOOK_KEY, still never a bare hash", async () => {
  assert.equal((await login(fallback, IP)).status, 401);
  const rows = keys(fallback).map((r) => r.key_hash);
  assert.deepEqual(rows, [limitKey("ip:" + IP, { webhookKey: WEBHOOK_KEY }), limitKey("login:nobody", { webhookKey: WEBHOOK_KEY })].sort());
  assert.ok(!rows.includes(limitKey("ip:" + IP)), "not the key of a site that has LIMIT_KEY");
  const said = /LIMIT_KEY is not set: limiter keys derive from WEBHOOK_KEY/;
  for (const end = Date.now() + 5000; !said.test(fallback.log()) && Date.now() < end; ) await new Promise((r) => setTimeout(r, 50));
  assert.match(fallback.log(), said);
});

test("after a rotation a locked address stays locked, its row moves to the new key, and an ended window is not carried", async () => {
  // IP was locked before the rotation: still refused, and its row now sits under epoch 1.
  const locked = await login(rotated, IP);
  assert.equal(locked.status, 429, await locked.text());
  const rows = Object.fromEntries(keys(rotated).map((r) => [r.key_hash, r.count]));
  assert.equal(rows[limitKey("ip:" + IP, { epoch: 1 })], 20, "the count carried over");
  assert.ok(!(limitKey("ip:" + IP, { epoch: 0 }) in rows), "the old key is gone");
  // IP3 had 2 failures: the next one makes 3 on the new key, not 1.
  assert.equal((await login(rotated, IP3)).status, 401);
  assert.equal(Object.fromEntries(keys(rotated).map((r) => [r.key_hash, r.count]))[limitKey("ip:" + IP3, { epoch: 1 })], 3);
  // IP2's window had ended: it is dropped, so this is a first failure and no lock.
  assert.equal((await login(rotated, IP2)).status, 401);
  const after = Object.fromEntries(keys(rotated).map((r) => [r.key_hash, r.count]));
  assert.equal(after[limitKey("ip:" + IP2, { epoch: 1 })], 1);
  assert.ok(!(limitKey("ip:" + IP2, { epoch: 0 }) in after));
});

test("long after a rotation the previous key is no longer read", async () => {
  assert.equal((await login(late, IP)).status, 401, "not locked: the epoch 0 row is not looked at any more");
  assert.equal(Object.fromEntries(keys(late).map((r) => [r.key_hash, r.count]))[limitKey("ip:" + IP, { epoch: 1 })], 1);
});

// Changed by decision 2026-12-08-first-run-setup: a site with neither secret (a Deploy to
// Cloudflare install) used to refuse every sign-in; it now makes its own master in
// generated_keys, outside every route, export and backup.
test("with neither LIMIT_KEY nor WEBHOOK_KEY the Worker makes its own master, still never a bare hash", async () => {
  const r = await login(none, IP);
  assert.equal(r.status, 401, await r.text());
  const made = none.query("SELECT value FROM generated_keys WHERE name = 'LIMIT_KEY'");
  assert.equal(made.length, 1);
  const master = Buffer.from(made[0].value, "hex");
  assert.equal(master.length, 32);
  const rows = keys(none).map((r) => r.key_hash);
  assert.deepEqual(rows, [limitKey("ip:" + IP, { master }), limitKey("login:nobody", { master })].sort());
  for (const bare of [sha256hex("ip:" + IP), sha256hex("login:nobody")]) assert.ok(!rows.includes(bare), "a bare hash is stored");
  const said = /LIMIT_KEY is not a Worker secret: made one in D1/;
  for (const end = Date.now() + 5000; !said.test(none.log()) && Date.now() < end; ) await new Promise((r) => setTimeout(r, 50));
  assert.match(none.log(), said, "the log says where the key came from");
  assert.doesNotMatch(none.log(), new RegExp(made[0].value), "never the key itself");
});

test("a made LIMIT_KEY beats a WEBHOOK_KEY set later: the live counts keep their keys", async () => {
  assert.equal((await login(handSet, IP)).status, 401);
  assert.equal((await login(handSet, IP2)).status, 401, "a second request reads the cached key");
  const master = Buffer.from(MADE, "hex");
  const want = ["ip:" + IP, "ip:" + IP2, "login:nobody"].map((t) => limitKey(t, { master }));
  assert.deepEqual(keys(handSet).map((r) => r.key_hash), want.sort());
});
