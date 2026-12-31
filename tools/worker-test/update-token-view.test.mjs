// The stored Cloudflare token's view (issue #908): POST /api/v1/update/token/view answers it
// masked (first and last 4 characters, its length), a light per needed group (crates/model
// ONE_TOKEN_GROUPS) from one read-only probe each, and, only when the token may read its own
// policies, Cloudflare's full list of its groups. It and the token's save and forget need fresh
// re-authentication, as adding a passkey does. Real Worker over HTTP against
// tools/worker-test/fake-update.mjs; the probe cases also call the module in-process (each with a
// token of its own, so the isolate's 60 s cache never mixes them).

import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, beforeEach, test } from "node:test";

import { tokenView } from "../../crates/worker/js/update-token-view.mjs";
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
// Test values, accepted only by the fake.
const fresh = () => `cfut_${randomBytes(24).toString("hex")}`;
const ONE = fresh();
const VIEW = "/update/token/view";
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");
const SCRIPTS = "Workers Scripts Write";
const R2 = "Workers R2 Storage Write";
const TURNSTILE = "Turnstile Sites Write";
const STATS = "Account Analytics Read";
const TOKENS = "Account API Tokens Write";
const GROUPS = [SCRIPTS, "D1 Write", R2, TURNSTILE, STATS, TOKENS];
const SECRETS = { CLOUDFLARE_TOKEN: ONE, STATS_ACCOUNT_ID: ACCOUNT };

// As the wasm hands over crates/model ONE_TOKEN_GROUPS (the HTTP test proves the real list's probes).
const needed = [
  { group: SCRIPTS, required: true, probe_method: "GET", probe_path: "/workers/scripts?per_page=1", used_when: "always" },
  { group: "D1 Write", required: true, probe_method: "GET", probe_path: "/d1/database?per_page=1", used_when: "always" },
  { group: R2, required: false, probe_method: "GET", probe_path: "/r2/buckets?per_page=1", used_when: "always" },
  { group: TURNSTILE, required: false, probe_method: "GET", probe_path: "/challenges/widgets?per_page=1", used_when: "always" },
  { group: STATS, required: false, probe_method: "POST", probe_path: "/analytics_engine/sql", probe_body: "SHOW TABLES", used_when: "stats" },
  { group: TOKENS, required: false, probe_method: "GET", probe_path: "/tokens?per_page=1", used_when: "always" },
];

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
  cf.secrets = { ...SECRETS };
  cf.tokens = { [ONE]: { id: "one-id", status: "active", groups: [SCRIPTS, "D1 Write", R2, STATS, "API Tokens Read", "Zone Read"] } };
  cf.revoked = [];
  for (const k of ["tokenEditors", "tokenApiDown", "probeRefused", "probeDown", "noAnalytics"]) delete cf[k];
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
const lights = (body) => Object.fromEntries(body.needed.map((g) => [g.group, [g.used, g.probe, g.present]]));
const paths = () => fake.calls.map((c) => `${c.method} ${c.path}${c.query}`).sort();
const A = `/client/v4/accounts/${ACCOUNT}`;

/** The view in-process, as the wasm hands it over, for a token of its own (a cold cache). Its own list unreadable, as most tokens' (403 9109). */
async function direct(token, { secrets = {}, marker = null } = {}) {
  const cf = fake.state.cf;
  cf.tokenEditors ??= [];
  cf.token = token;
  cf.secrets = { CLOUDFLARE_TOKEN: token, ...secrets };
  cf.tokens[token] ??= { id: `${token.slice(-6)}-id`, status: "active", groups: [SCRIPTS] };
  const env = { CLOUDFLARE_TOKEN: token, CF_ACCOUNT_ID: ACCOUNT, CF_SCRIPT_NAME: cf.script, MEDIA: { head: async () => marker } };
  const out = await tokenView({ env, needed, log: "[t]", bases: { cloudflare: `${fake.url}/client/v4` } });
  answers.push(JSON.stringify(out));
  return out.body;
}

test("the view: masked token, a read probe per needed group, Cloudflare's own list where it may read it", async () => {
  const r = await view();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token_view", r.json), []);
  assert.deepEqual([r.json.stored, r.json.token_start, r.json.token_end, r.json.token_length], [true, ONE.slice(0, 4), ONE.slice(-4), ONE.length]);
  assert.deepEqual(r.json.permissions, [SCRIPTS, "D1 Write", R2, STATS, "API Tokens Read", "Zone Read"]);
  assert.deepEqual([r.json.permissions_unread, r.json.list_needs_tokens_read, r.json.lights_read_only], [null, false, false]);
  // The real list decides where it is read: the tokens probe reads, the list has no Write.
  assert.deepEqual(lights(r.json), {
    [SCRIPTS]: [true, "present", true],
    "D1 Write": [true, "present", true],
    [R2]: [true, "present", true],
    [TURNSTILE]: [true, "present", false],
    [STATS]: [true, "present", true],
    [TOKENS]: [true, "present", false],
  });
  assert.deepEqual(r.json.extra, ["API Tokens Read", "Zone Read"]);
  // Reads only, in parallel: GETs of one item, the one SQL read, the token's own id and object.
  assert.deepEqual(paths(), [
    `GET ${A}/challenges/widgets?per_page=1`,
    `GET ${A}/d1/database?per_page=1`,
    `GET ${A}/r2/buckets?per_page=1`,
    `GET ${A}/tokens?per_page=1`,
    `GET ${A}/workers/scripts/plumblog-dev/secrets`,
    `GET ${A}/workers/scripts?per_page=1`,
    "GET /client/v4/user/tokens/one-id",
    "GET /client/v4/user/tokens/verify",
    `POST ${A}/analytics_engine/sql`,
  ]);
  assert.equal(fake.calls.find((c) => c.method === "POST").body, "SHOW TABLES");
  assert.ok(fake.calls.every((c) => c.headers.authorization === `Bearer ${ONE}`));
  assert.deepEqual([fake.state.cf.secrets, fake.state.cf.revoked], [SECRETS, []]);
  // Within 60 s the same token asks Cloudflare nothing again.
  fake.calls.length = 0;
  const again = await view();
  assert.equal(again.status, 200, again.text);
  assert.deepEqual(again.json.needed, r.json.needed);
  assert.equal(fake.calls.length, 0, `no new probe: ${paths()}`);
});

test("a token that may not read its own policies: lights from the probes alone, and a plain flag", async () => {
  const b = await direct(fresh(), { secrets: { STATS_ACCOUNT_ID: ACCOUNT } });
  assert.deepEqual([b.permissions, b.permissions_unread, b.list_needs_tokens_read, b.lights_read_only, b.extra], [null, "refused", true, true, []]);
  assert.deepEqual(lights(b), {
    [SCRIPTS]: [true, "present", true],
    "D1 Write": [true, "present", true],
    [R2]: [true, "present", true],
    [TURNSTILE]: [true, "present", true],
    [STATS]: [true, "present", true],
    [TOKENS]: [true, "missing", false],
  });
  assert.ok(fake.calls.every((c) => c.method === "GET" || c.path.endsWith("/analytics_engine/sql")));
});

test("a stored token shorter than 20 characters: only its length, never its ends", async () => {
  const short = `cfut_${randomBytes(7).toString("hex")}`;
  assert.equal(short.length, 19);
  const b = await direct(short);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token_view", b), []);
  assert.deepEqual([b.stored, b.token_start, b.token_end, b.token_length], [true, null, null, 19]);
  const edge = `cfut_${randomBytes(8).slice(0, 7).toString("hex")}x`;
  assert.equal(edge.length, 20);
  const e = await direct(edge);
  assert.deepEqual([e.token_start, e.token_end, e.token_length], [edge.slice(0, 4), edge.slice(-4), 20]);
});

test("a refusal is missing, any other answer unknown; stats is probed only where used, Turnstile always (#954)", async () => {
  Object.assign(fake.state.cf, { probeRefused: ["d1"], probeDown: ["r2"], noAnalytics: true });
  const b = await direct(fresh(), { secrets: { TURNSTILE_SECRET: "x" }, marker: { key: "plugins/on/stats" } });
  assert.deepEqual(lights(b), {
    [SCRIPTS]: [true, "present", true],
    "D1 Write": [true, "missing", false],
    [R2]: [true, "unknown", null],
    [TURNSTILE]: [true, "present", true],
    [STATS]: [true, "missing", false],
    [TOKENS]: [true, "missing", false],
  });
  assert.ok(paths().some((p) => p.includes("/challenges/widgets?per_page=1")));
  fake.calls.length = 0;
  const off = await direct(fresh());
  assert.deepEqual([lights(off)[TURNSTILE], lights(off)[STATS]], [[true, "present", true], [false, null, null]]);
  assert.ok(!paths().some((p) => p.includes("analytics_engine")), paths().join("\n"));
});

test("the cache: the same token within 60 s asks nothing; another token never gets its result", async () => {
  const first = fresh();
  const a = await direct(first);
  assert.ok(fake.calls.length > 0);
  fake.calls.length = 0;
  assert.deepEqual(await direct(first), a);
  assert.equal(fake.calls.length, 0, "no new probe");
  fake.state.cf.probeRefused = ["workers"];
  const other = await direct(fresh());
  assert.ok(fake.calls.length > 0, "another token probes again");
  assert.deepEqual(lights(other)[SCRIPTS], [true, "missing", false]);
  assert.notEqual(other.token_end, a.token_end);
  assert.equal(JSON.stringify(other).includes(sha(first)), false);
});

test("the token's own list unread: inactive and unreachable stay apart from refused", async () => {
  fake.state.cf.tokenApiDown = true;
  const down = await direct(fresh());
  assert.deepEqual([down.permissions_unread, down.list_needs_tokens_read], ["unreachable", false]);
  assert.equal(lights(down)[TOKENS][1], "unknown");
  delete fake.state.cf.tokenApiDown;
  const t = fresh();
  fake.state.cf.tokens[t] = { id: "off-id", status: "disabled" };
  const dead = await direct(t);
  assert.equal(dead.permissions_unread, "inactive");
  assert.ok(dead.needed.every((g) => g.probe !== "missing" && g.present !== false), JSON.stringify(dead.needed));
});

test("no stored token: nothing masked, nothing asked of Cloudflare", async () => {
  const r = await view(none);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token_view", r.json), []);
  assert.deepEqual([r.json.stored, r.json.token_start, r.json.token_length, r.json.permissions], [false, null, null, null]);
  assert.deepEqual(r.json.needed.map((g) => g.group), GROUPS);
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
  assert.deepEqual(fake.state.cf.secrets, SECRETS);
});

test("no answer ever holds more than 4 characters of either end of any token", () => {
  const tokens = [ONE, ...Object.keys(fake.state.cf.tokens)];
  for (const token of tokens) {
    // Every 5-character run of the token: the first and last 4 alone never make one.
    const runs = [...Array(token.length - 4).keys()].map((i) => token.slice(i, i + 5));
    for (const text of answers) for (const run of runs) assert.ok(!text.includes(run), `an answer holds ${run.length} characters of a token`);
  }
});
