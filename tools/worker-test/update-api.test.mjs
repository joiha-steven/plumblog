// The admin updater's status and token routes (#457) on the real Worker, against a fake GitHub
// and Cloudflare API (fake-update.mjs) and releases signed with a test minisign key: who may
// call them, every reason a release is not offered, the 15-minute cache, and the token
// checked, stored as a secret, forgotten, and never echoed or logged.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { d1Sql, startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER_SESSION = randomBytes(32).toString("base64url");
const WRITER_SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'owner', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', 1, ${T}, ${T + 86_400_000}), ('${sha(WRITER_SESSION)}', 2, ${T}, ${T + 86_400_000});`,
].join("\n");
// A Cloudflare token as the owner pastes it (test value, accepted only by the fake).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const STORED_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;

const key = makeKey();
const otherKey = makeKey();
let fake, w, noDeploy, remembered, running;

before(async () => {
  fake = await startFake();
  const vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub };
  [w, noDeploy, remembered] = await Promise.all([
    startWorker({ seedSql, vars }),
    // A site deployed before `blog deploy` added the account bindings.
    startWorker({ seedSql, vars: { ...vars, CF_ACCOUNT_ID: "not-an-account" } }),
    startWorker({ seedSql, vars: { ...vars, UPDATE_TOKEN: STORED_TOKEN } }),
  ]);
  fake.state.release = null;
  running = (await status()).json.running.version;
});
after(async () => {
  await Promise.all([w?.stop(), noDeploy?.stop(), remembered?.stop()]);
  await fake?.close();
});

async function call(method, path, { session = OWNER_SESSION, token, body, on = w } = {}) {
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  else if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  headers.origin = on.url;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${on.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const status = (opts = {}) => call("GET", "/update?refresh=true", opts);
const offer = async (release, opts) => {
  fake.state.release = release;
  const r = await status(opts);
  assert.equal(r.status, 200, r.text);
  return r.json;
};
const githubCalls = () => fake.calls.filter((c) => !c.path.startsWith("/client/")).length;

test("only the owner's browser session may call the updater routes", async () => {
  for (const [method, path, body] of [["GET", "/update", undefined], ["PUT", "/update/token", { remember: false }]]) {
    const anon = await call(method, path, { session: null, body });
    assert.equal(anon.status, 401, anon.text);
    const writer = await call(method, path, { session: WRITER_SESSION, body });
    assert.equal(writer.status, 403, writer.text);
    assert.equal(writer.json.error, "auth.forbidden");
    // An owner API token, even full scope: session only.
    const tok = await call(method, path, { token: OWNER_TOKEN, body });
    assert.equal(tok.status, 403, tok.text);
    assert.equal(tok.json.error, "auth.forbidden");
  }
  const ref = await call("GET", "/reference");
  const routes = ref.json.routes.filter((r) => r.path.startsWith("/api/v1/update"));
  assert.deepEqual(routes.map((r) => `${r.method} ${r.path}`).sort(), ["GET /api/v1/update", "PUT /api/v1/update/token"]);
  assert.ok(routes.every((r) => r.access === "settings.manage"), JSON.stringify(routes));
});

test("a newer signed release is offered, with sanitized notes and the free plan's batch size", async () => {
  const next = bump(running, 1);
  const s = await offer(makeRelease(key, next));
  console.log("status:", JSON.stringify(s));
  assert.equal(s.available, true);
  assert.equal(s.blocked, null);
  assert.equal(s.error, null);
  assert.equal(s.min_from, "0.1.0");
  assert.equal(s.latest.version, next);
  assert.equal(s.latest.url, `https://github.com/joiha-steven/plumblog/releases/tag/v${next}`, "never the API's own link");
  assert.equal(s.latest.published_at, Date.parse("2026-12-07T10:00:00Z"));
  assert.match(s.latest.notes_html, /<strong>pages<\/strong>/);
  assert.ok(!s.latest.notes_html.includes("<script"), s.latest.notes_html);
  assert.equal(s.running.version, running);
  assert.equal(s.batch_files, 5);
  assert.equal(s.remember_token, false);
  assert.equal(s.run, null);
});

test("older, same, min_from and pack-less releases are blocked with their reason", async () => {
  const older = await offer(makeRelease(key, bump(running, -1)));
  assert.deepEqual([older.available, older.blocked, older.error], [false, "older", null]);
  const same = await offer(makeRelease(key, running));
  assert.deepEqual([same.available, same.blocked], [false, "same"]);
  const next = bump(running, 1);
  const min = await offer(makeRelease(key, next, { minFrom: next }));
  assert.deepEqual([min.available, min.blocked, min.min_from], [false, "min_from", next]);
  const noPack = await offer(makeRelease(key, next, { pack: false }));
  assert.deepEqual([noPack.available, noPack.blocked], [false, "no_pack"]);
  // An older release without a signed list is still just older.
  const oldNoSums = await offer({ ...makeRelease(key, bump(running, -1)), files: {} });
  assert.deepEqual([oldNoSums.available, oldNoSums.blocked], [false, "older"]);
});

test("a bad signature is never offered: other key, changed list, or signed for another version", async () => {
  const next = bump(running, 1);
  for (const [why, release] of [
    ["other key", makeRelease(key, next, { signWith: otherKey })],
    ["list changed after signing", makeRelease(key, next, { tamper: true })],
    // A genuinely signed list of an older version, offered under a newer tag (a replay).
    ["signed for another version", makeRelease(key, next, { comment: `timestamp:1\tfile:SHA256SUMS\tversion:${bump(running, -1)}` })],
  ]) {
    const s = await offer(release);
    assert.equal(s.available, false, why);
    assert.equal(s.blocked, null, why);
    assert.equal(s.error, "signature_invalid", `${why}: ${JSON.stringify(s)}`);
    assert.equal(s.latest.version, next, why);
  }
});

test("GitHub down or without releases; the answer is cached for 15 minutes", async () => {
  const down = await offer("down");
  assert.deepEqual([down.available, down.blocked, down.latest], [false, "github_unreachable", null]);
  const none = await offer(null);
  assert.deepEqual([none.available, none.blocked, none.latest], [false, null, null]);

  await offer(makeRelease(key, bump(running, 1)));
  fake.state.release = "down";
  const before = githubCalls();
  const cached = await call("GET", "/update");
  assert.equal(cached.json.available, true, "served from the cache");
  assert.equal(githubCalls(), before, "no GitHub call within 15 minutes");
  const fresh = await call("GET", "/update?refresh=true");
  assert.equal(fresh.json.blocked, "github_unreachable");
});

test("a Worker without the account bindings says to run blog deploy once", async () => {
  fake.state.release = makeRelease(key, bump(running, 1));
  const s = await status({ on: noDeploy });
  assert.equal(s.status, 200, s.text);
  assert.deepEqual([s.json.available, s.json.blocked], [true, "needs_deploy"]);
  const put = await call("PUT", "/update/token", { on: noDeploy, body: { token: CF_TOKEN, remember: true } });
  assert.equal(put.status, 409, put.text);
  assert.equal(put.json.error, "update.needs_deploy");
});

test("remember checks the token against this account and script, then stores it as a secret", async () => {
  fake.state.cf.token = CF_TOKEN;
  const missing = await call("PUT", "/update/token", { body: { remember: true } });
  assert.deepEqual([missing.status, missing.json.error], [400, "update.token_missing"]);
  const malformed = await call("PUT", "/update/token", { body: { token: "a b", remember: true } });
  assert.deepEqual([malformed.status, malformed.json.error], [400, "update.token_invalid"]);
  const wrong = `cfut_${randomBytes(24).toString("hex")}`;
  const rejected = await call("PUT", "/update/token", { body: { token: wrong, remember: true } });
  assert.deepEqual([rejected.status, rejected.json.error], [400, "update.token_rejected"]);
  fake.state.cf.account = "f".repeat(32);
  const mismatch = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
  assert.deepEqual([mismatch.status, mismatch.json.error], [400, "update.account_mismatch"]);
  fake.state.cf.account = "00000000000000000000000000000000";
  assert.deepEqual(fake.state.cf.secrets, {}, "nothing stored by a refused token");

  const ok = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
  assert.equal(ok.status, 200, ok.text);
  assert.deepEqual(ok.json, { remember_token: true });
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, CF_TOKEN);
  const put = fake.calls.findLast((c) => c.method === "PUT");
  assert.equal(put.path, "/client/v4/accounts/00000000000000000000000000000000/workers/scripts/plumblog-dev/secrets");
  assert.deepEqual(JSON.parse(put.body), { name: "UPDATE_TOKEN", text: CF_TOKEN, type: "secret_text" });

  // Forget on a Worker with nothing stored: nothing to delete, no call.
  const n = fake.calls.length;
  const forget = await call("PUT", "/update/token", { body: { remember: false } });
  assert.deepEqual([forget.status, forget.json], [200, { remember_token: false }]);
  assert.equal(fake.calls.length, n);

  const log = d1Sql(w.state, "SELECT kind, detail FROM system_log WHERE detail LIKE '%update.token%'");
  assert.ok(log.some((r) => r.kind === "settings.changed" && r.detail.includes("update.token_remember")), JSON.stringify(log));
  for (const [what, text] of [["log rows", JSON.stringify(d1Sql(w.state, "SELECT * FROM system_log"))], ["Worker output", w.log()]]) {
    assert.ok(!text.includes(CF_TOKEN) && !text.includes(wrong), `token in ${what}`);
  }
  for (const r of [missing, malformed, rejected, mismatch, ok]) assert.ok(!r.text.includes(CF_TOKEN) && !r.text.includes(wrong));
});

test("a remembered token is reported, and forgetting it deletes the secret with it", async () => {
  fake.state.release = null;
  const s = await status({ on: remembered });
  assert.equal(s.json.remember_token, true);
  fake.state.cf.token = STORED_TOKEN;
  fake.state.cf.secrets = { UPDATE_TOKEN: STORED_TOKEN };
  // wrangler prints the vars it starts with (the test passes the secret as one): only what
  // the Worker printed after that counts.
  const from = remembered.log().length;
  const forget = await call("PUT", "/update/token", { on: remembered, body: { remember: false } });
  assert.deepEqual([forget.status, forget.json], [200, { remember_token: false }], forget.text);
  assert.deepEqual(fake.state.cf.secrets, {});
  const del = fake.calls.findLast((c) => c.method === "DELETE");
  assert.equal(del.path, "/client/v4/accounts/00000000000000000000000000000000/workers/scripts/plumblog-dev/secrets/UPDATE_TOKEN");
  assert.equal(del.headers.authorization, `Bearer ${STORED_TOKEN}`);
  assert.ok(!remembered.log().slice(from).includes(STORED_TOKEN), "stored token in Worker output");
});
