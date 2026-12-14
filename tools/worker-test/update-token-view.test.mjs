// The stored Cloudflare token's view (issue #908): POST /api/v1/update/token/view answers it
// masked (first and last 4 characters, its length), the permission groups Cloudflare lists for
// it, read with the token itself, and lights per needed group (crates/model ONE_TOKEN_GROUPS).
// It and the token's save and forget need fresh re-authentication, as adding a passkey does.
// Real Worker over HTTP against tools/worker-test/fake-update.mjs.

import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, beforeEach, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { makeKey, startFake } from "./fake-update.mjs";
import { startWorkers } from "./harness.mjs";
import { PASSWORD, PASSWORD_HASH } from "./owner-proof.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const ACCOUNT = "00000000000000000000000000000000";
// Test value, accepted only by the fake.
const ONE = `cfut_${randomBytes(24).toString("hex")}`;
const VIEW = "/update/token/view";
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");
const GROUPS = ["Workers Scripts Write", "D1 Write", "Account Analytics Read", "Account API Tokens Write"];

let fake, one, none;
const answers = [];

before(async () => {
  fake = await startFake();
  const vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: makeKey().pub };
  [one, none] = await startWorkers([{ seedSql, vars: { ...vars, CLOUDFLARE_TOKEN: ONE } }, { seedSql, vars }]);
});
after(async () => {
  await Promise.all([one?.stop(), none?.stop()]);
  await fake?.close();
});

beforeEach(() => {
  const cf = fake.state.cf;
  cf.token = ONE;
  cf.secrets = { CLOUDFLARE_TOKEN: ONE, STATS_ACCOUNT_ID: ACCOUNT };
  cf.tokens = { [ONE]: { id: "one-id", status: "active", groups: ["Workers Scripts Write", "D1 Write", "Zone Read"] } };
  cf.revoked = [];
  delete cf.tokenEditors;
  delete cf.tokenApiDown;
  fake.calls.length = 0;
});

async function call(on, path, body, method = "POST") {
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: on.url, "content-type": "application/json" };
  const res = await fetch(`${on.url}/api/v1${path}`, { method, headers, body: JSON.stringify(body) });
  const text = await res.text();
  answers.push(text);
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const view = (on = one) => call(on, VIEW, { current_password: PASSWORD });
const lights = (r) => Object.fromEntries(r.json.needed.map((g) => [g.group, [g.required, g.present]]));

test("the view: masked token, Cloudflare's own list of its groups, and a light per needed group", async () => {
  const r = await view();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token_view", r.json), []);
  assert.deepEqual([r.json.stored, r.json.token_start, r.json.token_end, r.json.token_length], [true, ONE.slice(0, 4), ONE.slice(-4), ONE.length]);
  assert.deepEqual(r.json.permissions, ["Workers Scripts Write", "D1 Write", "Zone Read"]);
  assert.equal(r.json.permissions_unread, null);
  assert.deepEqual(lights(r), {
    "Workers Scripts Write": [true, true],
    "D1 Write": [true, true],
    "Account Analytics Read": [false, false],
    "Account API Tokens Write": [false, false],
  });
  assert.deepEqual(r.json.extra, ["Zone Read"]);
  // Read with the token itself: its own id, then that one token; never a list, never a probe.
  const paths = fake.calls.map((c) => `${c.method} ${c.path}`);
  assert.deepEqual(paths, ["GET /client/v4/user/tokens/verify", "GET /client/v4/user/tokens/one-id"]);
  assert.ok(fake.calls.every((c) => c.headers.authorization === `Bearer ${ONE}`));
  assert.deepEqual(fake.state.cf.revoked, []);
});

test("a token that may not read its own policies: the list is unread, in a plain field", async () => {
  fake.state.cf.tokenEditors = [];
  const r = await view();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual([r.json.permissions, r.json.permissions_unread, r.json.extra], [null, "refused", []]);
  assert.ok(r.json.needed.every((g) => g.present === null));
  assert.deepEqual(r.json.needed.map((g) => g.group), GROUPS);
  fake.state.cf.tokenEditors = undefined;
  fake.state.cf.tokenApiDown = true;
  assert.equal((await view()).json.permissions_unread, "unreachable");
  delete fake.state.cf.tokenApiDown;
  fake.state.cf.tokens[ONE].status = "disabled";
  assert.equal((await view()).json.permissions_unread, "inactive");
});

test("no stored token: nothing masked, nothing asked of Cloudflare", async () => {
  const r = await view(none);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token_view", r.json), []);
  assert.deepEqual([r.json.stored, r.json.token_start, r.json.token_length, r.json.permissions], [false, null, null, null]);
  assert.equal(fake.calls.length, 0);
});

test("view, save and forget refuse without fresh re-authentication, before any Cloudflare call", async () => {
  const cases = [
    [VIEW, {}, "POST"],
    ["/update/token", { token: ONE, remember: true }, "PUT"],
    ["/update/token", { remember: false }, "PUT"],
  ];
  for (const [path, body, method] of cases) {
    const bare = await call(one, path, body, method);
    assert.deepEqual([bare.status, bare.json.error], [403, "auth.reauth_required"], `${method} ${path}: ${bare.text}`);
    const wrong = await call(one, path, { ...body, current_password: randomBytes(32).toString("base64url") }, method);
    assert.deepEqual([wrong.status, wrong.json.error], [401, "auth.invalid_credentials"], `${method} ${path}: ${wrong.text}`);
  }
  assert.equal(fake.calls.length, 0, "nothing reached Cloudflare");
  assert.deepEqual(fake.state.cf.secrets, { CLOUDFLARE_TOKEN: ONE, STATS_ACCOUNT_ID: ACCOUNT });
});

test("no answer ever holds more than 4 characters of either end of the token", () => {
  // Every 5-character run of the token: the first and last 4 alone never make one.
  const runs = [...Array(ONE.length - 4).keys()].map((i) => ONE.slice(i, i + 5));
  for (const text of answers) for (const run of runs) assert.ok(!text.includes(run), `an answer holds ${run.length} characters of the token`);
});
