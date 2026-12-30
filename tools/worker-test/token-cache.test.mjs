// A bad Bearer token repeated costs no D1 read (issue #237): the Worker remembers, per isolate
// and for a minute, a hash refused for good (unknown, revoked, expired), and never one whose
// refusal can be undone (a disabled user) nor a valid one (revocation counts at once).
// Counted on the test-only log line `d1.find_token` (crates/worker/src/d1/auth.rs).
import assert from "node:assert/strict";
import { createHash, pbkdf2Sync, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSecret = () => `plb_${b64u(randomBytes(32))}`;

const OWNER = b64u(randomBytes(32));
// Current passwords (stretched, as the browser sends them): creating a token re-authenticates.
const PW = { olga: b64u(randomBytes(32)), will: b64u(randomBytes(32)) };
function serverHash(pw) {
  const salt = randomBytes(16);
  return `p1$1000$${b64u(salt)}$${b64u(pbkdf2Sync(Buffer.from(pw, "base64url"), salt, 1000, 32, "sha256"))}`;
}
// `legacy`: an unrevoked token of a disabled user, as rows from before disabling revoked tokens.
const SEEDED = { expired: newSecret(), revoked: newSecret(), legacy: newSecret() };

let w;
before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', ${sq(serverHash(PW.olga))}, NULL, ${T}, ${T}),
        (2, 'will', 'will', 'Will', 'writer', ${sq(serverHash(PW.will))}, NULL, ${T}, ${T}),
        (3, 'lena', 'lena', 'Lena', 'writer', NULL, ${T - 1000}, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        (${sq(sha256hex(OWNER))}, 1, ${T}, ${T + 29 * DAY});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 'expired', ${sq(sha256hex(SEEDED.expired))}, 'owner', ${T - 2 * DAY}, ${T - DAY}, NULL),
        (1, 'revoked', ${sq(sha256hex(SEEDED.revoked))}, 'owner', ${T - 2 * DAY}, NULL, ${T - DAY}),
        (3, 'legacy', ${sq(sha256hex(SEEDED.legacy))}, 'writer', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});

after(async () => {
  await w?.stop();
});

async function call(method, path, { bearer, cookie, body } = {}) {
  const h = { origin: w.url };
  if (bearer) h.authorization = `Bearer ${bearer}`;
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  if (body !== undefined) h["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

const count = (re) => (w.log().match(re) ?? []).length;
const LOOKUP = /d1\.find_token/g;
const REFUSED = /-> 401 /g;
const settle = () => new Promise((r) => setTimeout(r, 300));

/** One probe with `bearer`: its status and how many token lookups reached D1. */
async function probe(bearer) {
  const lookups = count(LOOKUP);
  const refused = count(REFUSED);
  const r = await call("GET", "/api/__probe/read", { bearer });
  // Wait for this request's log lines: its 401 line, or a short pause for a 200.
  for (let i = 0; i < 60 && r.status === 401 && count(REFUSED) === refused; i++) await settle();
  await settle();
  return { status: r.status, d1: count(LOOKUP) - lookups };
}

describe("token negative cache", () => {
  test("unknown, revoked, expired: the first refusal reads D1, the repeats do not", async () => {
    for (const bearer of [newSecret(), SEEDED.revoked, SEEDED.expired]) {
      assert.deepEqual(await probe(bearer), { status: 401, d1: 1 });
      assert.deepEqual(await probe(bearer), { status: 401, d1: 0 });
      assert.deepEqual(await probe(bearer), { status: 401, d1: 0 });
    }
    assert.match(w.log(), /API token unknown/);
    assert.match(w.log(), /refused from this isolate's cache, no D1 read/);
  });

  test("a disabled user's token is never cached: it works right after re-enabling", async () => {
    assert.deepEqual(await probe(SEEDED.legacy), { status: 401, d1: 1 });
    assert.deepEqual(await probe(SEEDED.legacy), { status: 401, d1: 1 });
    const r = await call("PUT", "/api/v1/users/3/disabled", { cookie: OWNER, body: { disabled: false, current_password: PW.olga } });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(await probe(SEEDED.legacy), { status: 200, d1: 1 });
  });

  test("a valid token is read every time: revoked, the very next request is refused", async () => {
    const made = await call("POST", "/api/auth/tokens", { cookie: OWNER, body: { name: "short", scope: "read", current_password: PW.olga } });
    assert.equal(made.status, 201, made.text);
    assert.deepEqual(await probe(made.json.token), { status: 200, d1: 1 });
    assert.deepEqual(await probe(made.json.token), { status: 200, d1: 1 });
    assert.equal((await call("DELETE", `/api/auth/tokens/${made.json.id}`, { cookie: OWNER })).status, 204);
    assert.deepEqual(await probe(made.json.token), { status: 401, d1: 1 });
    assert.deepEqual(await probe(made.json.token), { status: 401, d1: 0 });
  });

  test("disabling revokes: still refused after re-enabling, and a new token works at once", async () => {
    const willSecret = newSecret();
    w.exec(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at)
      VALUES (2, 'will', ${sq(sha256hex(willSecret))}, 'writer', ${T}, NULL, NULL);`);
    assert.deepEqual(await probe(willSecret), { status: 200, d1: 1 });
    let r = await call("PUT", "/api/v1/users/2/disabled", { cookie: OWNER, body: { disabled: true, current_password: PW.olga } });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(await probe(willSecret), { status: 401, d1: 1 });
    r = await call("PUT", "/api/v1/users/2/disabled", { cookie: OWNER, body: { disabled: false, current_password: PW.olga } });
    assert.equal(r.status, 200, r.text);
    assert.equal((await probe(willSecret)).status, 401);
    // Disabling ended Will's sessions; he signs in again and makes a token.
    const will = b64u(randomBytes(32));
    w.exec(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(will))}, 2, ${T}, ${T + 29 * DAY});`);
    const made = await call("POST", "/api/auth/tokens", { cookie: will, body: { name: "again", scope: "read", current_password: PW.will } });
    assert.equal(made.status, 201, made.text);
    assert.deepEqual(await probe(made.json.token), { status: 200, d1: 1 });
  });

  test("no token or hash in the Worker log", () => {
    const log = w.log();
    for (const s of Object.values(SEEDED)) {
      assert.ok(!log.includes(s.slice(4)), "token in the Worker log");
      assert.ok(!log.includes(sha256hex(s)), "token hash in the Worker log");
    }
  });
});
